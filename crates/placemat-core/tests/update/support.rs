//! Shared helpers for the updater tests. Nothing here reaches the network, the real config or
//! the environment: keys are fixtures or generated per test, and feeds are loopback servers.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use placemat_core::update::{
    Available, CheckError, Claim, Staged, Timeouts, UpdateConfig, build_config_with, check,
    download, evaluate, verify_manifest,
};
use sha2::Digest as _;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read as _, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// A well-formed minisign public key line (base64 of the key box) that signs no release.
pub const KEY_LINE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDQwNzg2RTk3RUEyNjRCQzUKUldURlN5YnFsMjU0UUNFdy9pcDlBaWEyaGQ5WFd2L0tsckE2KzhQd0RFa0ZVMTJaVTllbDhMVngK";

/// The manifest target every test config uses, whatever the host.
pub const TARGET: &str = "app-linux-x86_64";

/// sha256("abc"), a well-formed digest for manifests whose artifact is never fetched.
pub const SHA: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

/// A throwaway minisign keypair, generated per test.
pub struct TestKey(minisign::KeyPair);

impl TestKey {
    pub fn generate() -> TestKey {
        TestKey::of(minisign::KeyAlgorithm::Ed25519)
    }

    /// A key of the post-quantum kind, which no build may trust.
    pub fn post_quantum() -> TestKey {
        TestKey::of(minisign::KeyAlgorithm::SlhDsa)
    }

    fn of(kind: minisign::KeyAlgorithm) -> TestKey {
        TestKey(minisign::KeyPair::generate_unencrypted_keypair(kind).unwrap())
    }

    /// The public key as a `keys.txt` line: base64 of the minisign key box.
    pub fn key_line(&self) -> String {
        STANDARD.encode(self.0.pk.to_box().unwrap().to_string())
    }

    /// A `latest.json.sig` body as the release writes it: base64 of a prehashed signature box.
    pub fn sign(&self, data: &[u8]) -> String {
        let trusted = Some("timestamp:0\tfile:latest.json");
        let sig = minisign::sign(
            Some(&self.0.pk),
            &self.0.sk,
            std::io::Cursor::new(data),
            trusted,
            None,
        );
        STANDARD.encode(sig.unwrap().to_string())
    }
}

/// Signs `manifest` with a throwaway key and evaluates the verified bytes, as `check` does.
pub fn signed_evaluate(
    manifest: &[u8],
    cfg: &UpdateConfig,
) -> Result<Option<Available>, CheckError> {
    let k = TestKey::generate();
    let sig = k.sign(manifest);
    let verified = verify_manifest(manifest, sig.as_bytes(), &[k.key_line()]).unwrap();
    assert_eq!(
        verified.as_bytes(),
        manifest,
        "verify keeps the exact buffer"
    );
    evaluate(verified, cfg)
}

/// `sig_file` with the lines of its signature box changed by `edit`.
pub fn edit_box(sig_file: &str, edit: impl FnOnce(&mut Vec<String>)) -> String {
    let text = String::from_utf8(STANDARD.decode(sig_file.trim()).unwrap()).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    edit(&mut lines);
    STANDARD.encode(format!("{}\n", lines.join("\n")))
}

/// `sig_file` with its algorithm re-tagged from prehashed `ED` to legacy `Ed`, every other
/// byte kept, so only the algorithm check can refuse it.
pub fn retag_legacy(sig_file: &str) -> String {
    edit_box(sig_file, |lines| {
        let mut bin = STANDARD.decode(&lines[1]).unwrap();
        assert_eq!(&bin[..2], b"ED", "minisign signs prehashed");
        bin[1] = b'd';
        lines[1] = STANDARD.encode(&bin);
    })
}

/// A manifest offering `version` for TARGET, with unknown fields the rules must ignore.
pub fn manifest(version: &str, format: &str, url: &str, sha: &str) -> String {
    format!(
        r#"{{"version":"{version}","pub_date":"2026-11-01T12:00:00Z","extra":1,
          "targets":{{"{TARGET}":{{"url":"{url}","format":"{format}","size":3,"sha256":"{sha}","more":true}}}}}}"#
    )
}

/// What the loopback server answers for one path.
#[derive(Clone)]
pub enum Reply {
    Body(Vec<u8>),
    Status(u16),
    Redirect(String),
    Slow(Duration, Vec<u8>),
    /// Close the connection without answering.
    Hangup,
    /// Promise a body of the given length, send these bytes, then close.
    CutShort(usize, Vec<u8>),
}

/// One request as the server read it; header names are lowercased.
#[derive(Clone, Debug)]
pub struct Seen {
    pub path: String,
    pub query: Option<String>,
    pub headers: Vec<(String, String)>,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.headers.iter().map(|(n, _)| n.as_str()).collect();
        names.sort_unstable();
        names
    }
}

type Routes = Arc<Mutex<HashMap<String, Reply>>>;

/// How long a connection may sit idle in a read or a write before the server drops it.
const IO_TIMEOUT: Duration = Duration::from_secs(3);

/// The longest request or header line the server reads, terminator included.
const MAX_LINE: u64 = 8 * 1024;

/// An HTTP/1.1 server on 127.0.0.1 that answers each path with its `Reply` (404 when none is
/// set), one thread per connection, and records every request it reads. Dropping it closes the
/// listener and joins the accept thread; connection threads end with their client or timeout.
pub struct Server {
    addr: SocketAddr,
    routes: Routes,
    seen: Arc<Mutex<Vec<Seen>>>,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let routes: Routes = Arc::default();
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let stop: Arc<AtomicBool> = Arc::default();
        let (r, s, halt) = (Arc::clone(&routes), Arc::clone(&seen), Arc::clone(&stop));
        let accept = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if halt.load(Ordering::SeqCst) {
                    break;
                }
                let (r, s) = (Arc::clone(&r), Arc::clone(&s));
                std::thread::spawn(move || serve(&stream, &r, &s));
            }
        });
        Server {
            addr,
            routes,
            seen,
            stop,
            accept: Some(accept),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    pub fn route(&self, path: &str, reply: Reply) {
        self.routes.lock().unwrap().insert(path.to_owned(), reply);
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for Server {
    // Raise the stop flag, then wake the blocked accept with a connection of our own so the
    // thread sees it and drops the listener. If that wake cannot connect, the join would hang,
    // so the thread is left behind instead.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let woke = TcpStream::connect_timeout(&self.addr, IO_TIMEOUT).is_ok();
        if let Some(accept) = self.accept.take()
            && woke
        {
            let _ = accept.join();
        }
    }
}

// Reads one line of at most MAX_LINE bytes into `buf`, refusing (None) a line that hits the cap
// or the end of input before its newline, and any read error, including the idle timeout.
fn read_line(reader: &mut impl BufRead, buf: &mut Vec<u8>) -> Option<()> {
    buf.clear();
    reader.take(MAX_LINE).read_until(b'\n', buf).ok()?;
    buf.ends_with(b"\n").then_some(())
}

fn serve(stream: &TcpStream, routes: &Mutex<HashMap<String, Reply>>, seen: &Mutex<Vec<Seen>>) {
    if stream.set_read_timeout(Some(IO_TIMEOUT)).is_err()
        || stream.set_write_timeout(Some(IO_TIMEOUT)).is_err()
    {
        return;
    }
    let mut reader = BufReader::new(stream);
    let mut raw = Vec::new();
    if read_line(&mut reader, &mut raw).is_none() {
        return;
    }
    let line = String::from_utf8_lossy(&raw);
    let target = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_owned(), Some(q.to_owned())),
        None => (target, None),
    };
    let mut headers = Vec::new();
    // Read raw bytes so a non-UTF-8 line cannot end the header read, and keep a line without a
    // colon as a bare name, so every line the client sent shows in `Seen`.
    while read_line(&mut reader, &mut raw).is_some() {
        let h = String::from_utf8_lossy(&raw);
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        match h.split_once(':') {
            Some((n, v)) => headers.push((n.trim().to_ascii_lowercase(), v.trim().to_owned())),
            None => headers.push((h.to_ascii_lowercase(), String::new())),
        }
    }
    seen.lock().unwrap().push(Seen {
        path: path.clone(),
        query,
        headers,
    });
    let reply = routes
        .lock()
        .unwrap()
        .get(&path)
        .cloned()
        .unwrap_or(Reply::Status(404));
    let mut out = stream;
    // A client that hangs up early makes the write fail, which is the client's business.
    let _ = match reply {
        Reply::Body(body) => respond(&mut out, 200, None, &body),
        Reply::Status(code) => respond(&mut out, code, None, b""),
        Reply::Redirect(to) => respond(&mut out, 302, Some(&to), b""),
        Reply::Slow(delay, body) => {
            std::thread::sleep(delay);
            respond(&mut out, 200, None, &body)
        }
        Reply::Hangup => Ok(()),
        Reply::CutShort(listed, sent) => cut_short(&mut out, listed, &sent),
    };
}

fn respond(
    out: &mut impl Write,
    code: u16,
    location: Option<&str>,
    body: &[u8],
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {code} Test\r\ncontent-length: {}\r\nconnection: close\r\n",
        body.len()
    );
    if let Some(to) = location {
        head.push_str(&format!("location: {to}\r\n"));
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    out.write_all(body)?;
    out.flush()
}

fn cut_short(out: &mut impl Write, listed: usize, sent: &[u8]) -> std::io::Result<()> {
    let head =
        format!("HTTP/1.1 200 Test\r\ncontent-length: {listed}\r\nconnection: close\r\n\r\n");
    out.write_all(head.as_bytes())?;
    out.write_all(sent)?;
    out.flush()
}

/// Serves `manifest` and its signature by `key` at `/latest.json` and `/latest.json.sig`.
pub fn publish(s: &Server, key: &TestKey, manifest: &str) {
    s.route("/latest.json", Reply::Body(manifest.as_bytes().to_vec()));
    s.route(
        "/latest.json.sig",
        Reply::Body(key.sign(manifest.as_bytes()).into_bytes()),
    );
}

/// A loopback port nothing listens on: bound, read, then closed.
pub fn dead_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// A non-release config under the test feed override at `url`, trusting `key`.
pub fn feed_config(url: &str, key: &TestKey, current: &str) -> UpdateConfig {
    let keys = key.key_line();
    build_config_with(
        false,
        None,
        Some(url),
        Some(&keys),
        "",
        current,
        Some(TARGET),
    )
    .unwrap()
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(sha2::Sha256::digest(data))
}

/// Publishes 99.0.0 with a `format` entry at `<server>/artifact` listing `listed`'s size and
/// digest, and returns the offer, whose artifact download may take `total`.
pub fn offer_within(s: &Server, format: &str, listed: &[u8], total: Duration) -> Available {
    let k = TestKey::generate();
    let m = format!(
        r#"{{"version":"99.0.0","targets":{{"{TARGET}":{{"url":"{}","format":"{format}","size":{},"sha256":"{}"}}}}}}"#,
        s.url("/artifact"),
        listed.len(),
        sha256_hex(listed)
    );
    publish(s, &k, &m);
    let mut t = Timeouts::default();
    t.artifact = total;
    let cfg = feed_config(&s.url("/latest.json"), &k, "1.0.0").with_timeouts(t);
    check(&cfg).unwrap().expect("offered")
}

pub fn offer(s: &Server, format: &str, listed: &[u8]) -> Available {
    offer_within(s, format, listed, Duration::from_secs(15 * 60))
}

/// The sorted file names in `dir`, lock files left out.
pub fn leftovers(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| !n.ends_with(".lock"))
        .collect();
    names.sort();
    names
}

/// Stages `body` in `dir` as the 99.0.0 `format` release, through a real check and download.
pub fn stage(dir: &Path, format: &str, body: &[u8]) -> Staged {
    let s = Server::start();
    s.route("/artifact", Reply::Body(body.to_vec()));
    let claim = Claim::new(dir).unwrap();
    download(&offer(&s, format, body), &claim, |_, _| {}).unwrap()
}

/// A schema-1 notes.json listing `releases` as (version, previous) pairs in the given order,
/// each with one features group holding the item "change in <version>" (PR 1).
pub fn notes_doc<S: AsRef<str>>(releases: &[(S, Option<S>)]) -> String {
    let entries: Vec<serde_json::Value> = releases
        .iter()
        .map(|(v, p)| {
            let v = v.as_ref();
            serde_json::json!({
                "version": v,
                "previous": p.as_ref().map(AsRef::<str>::as_ref),
                "groups": [{"kind": "features", "title": "New features",
                            "items": [{"text": format!("change in {v}"), "pr": 1}]}]
            })
        })
        .collect();
    serde_json::json!({"schema": 1, "releases": entries}).to_string()
}

/// `n` releases 1.(n-1).0 down to 1.0.0, each naming the one below; 1.0.0 names none.
pub fn chain(n: u64) -> Vec<(String, Option<String>)> {
    (0..n)
        .rev()
        .map(|i| {
            (
                format!("1.{i}.0"),
                i.checked_sub(1).map(|p| format!("1.{p}.0")),
            )
        })
        .collect()
}
