//! The update notice in the running app, against a loopback feed signed with a throwaway key.
//! A source build under the test feed is not an install the updater owns, so the notice offers
//! the download page, never Install. Never clicks the download page or a release-page link,
//! which open a browser.

mod common;

use std::collections::VecDeque;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::dirty::{dirty, shapes, title_is};
use common::{Pilot, find_node, kept, launch_args, leaves, node, rect};
use placemat_core::board::load;
use placemat_core::update::target_id;
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

/// A plain HTTP server on a loopback port that answers each route from its reply queue, one
/// request per connection, any other path a 404, and records each path it is asked for.
/// Dropping it releases every held reply, stops the accept thread and joins it.
struct Feed {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    gates: Vec<Gate>,
    accept: Option<JoinHandle<()>>,
}

impl Feed {
    /// Binds a loopback port, then serves `routes(port)`: each path answers its queue in order,
    /// the last reply repeating; any other path is a 404. Every request's path is recorded first.
    fn serve(routes: impl FnOnce(u16) -> Vec<(&'static str, Vec<Reply>)>) -> Feed {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut routes: Vec<(&'static str, VecDeque<Reply>)> = routes(addr.port())
            .into_iter()
            .map(|(path, replies)| (path, VecDeque::from(replies)))
            .collect();
        let gates = routes
            .iter()
            .flat_map(|(_, replies)| replies)
            .filter_map(|reply| match reply {
                Reply::Held(gate, _) => Some(gate.clone()),
                _ => None,
            })
            .collect();
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let stop: Arc<AtomicBool> = Arc::default();
        let (log, halt) = (Arc::clone(&seen), Arc::clone(&stop));
        let accept = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if halt.load(Ordering::SeqCst) {
                    break;
                }
                answer(stream, &mut routes, &log);
            }
        });
        Feed {
            addr,
            seen,
            stop,
            gates,
            accept: Some(accept),
        }
    }

    fn port(&self) -> u16 {
        self.addr.port()
    }

    /// The paths requested so far, in order.
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for Feed {
    // Raise the stop flag and open every gate, so a held reply cannot keep the thread from
    // reaching the wake connection; then wake the blocked accept and join. If that wake
    // cannot connect, the join would hang, so skip it.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for gate in &self.gates {
            gate.open();
        }
        let woke = TcpStream::connect_timeout(&self.addr, Duration::from_secs(3)).is_ok();
        if let Some(accept) = self.accept.take()
            && woke
        {
            let _ = accept.join();
        }
    }
}

/// A gate that holds replies until it is opened; once open it never closes.
#[derive(Clone, Default)]
struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    /// Releases every reply held behind this gate, now and later.
    fn open(&self) {
        let (open, changed) = &*self.0;
        *open.lock().unwrap() = true;
        changed.notify_all();
    }

    /// Blocks until the gate is open, at most 60 s, so a forgotten gate cannot hang the suite.
    fn wait(&self) {
        let (open, changed) = &*self.0;
        let guard = open.lock().unwrap();
        let _ = changed
            .wait_timeout_while(guard, Duration::from_secs(60), |open| !*open)
            .unwrap();
    }
}

/// One answer a feed route gives.
#[derive(Clone)]
enum Reply {
    /// That status with an empty body.
    Status(u16),
    /// 200 with these bytes.
    Body(Vec<u8>),
    /// Waits for the gate, then answers the inner reply (not nested).
    Held(Gate, Box<Reply>),
}

/// The wire bytes for `reply`, waiting first on a held reply's gate.
fn encode(reply: Reply) -> Vec<u8> {
    match reply {
        Reply::Status(code) => {
            format!("HTTP/1.1 {code} Status\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .into_bytes()
        }
        Reply::Body(body) => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            [head.into_bytes(), body].concat()
        }
        Reply::Held(gate, inner) => {
            gate.wait();
            encode(*inner)
        }
    }
}

// Reads one request through its blank line, so the client sees a whole exchange, and answers
// it from the path's queue: the front reply while more remain, else the last one again. Read
// and write timeouts keep a stalled client from holding the accept thread.
fn answer(
    mut stream: TcpStream,
    routes: &mut [(&str, VecDeque<Reply>)],
    seen: &Mutex<Vec<String>>,
) {
    if stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .is_err()
        || stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .is_err()
    {
        return;
    }
    let Ok(read) = stream.try_clone() else { return };
    let mut reader = BufReader::new(read);
    let mut request = String::new();
    if reader.read_line(&mut request).is_err() {
        return;
    }
    loop {
        let mut header = String::new();
        if !matches!(reader.read_line(&mut header), Ok(n) if n > 0) || header == "\r\n" {
            break;
        }
    }
    let at = request.split_whitespace().nth(1).unwrap_or("");
    seen.lock().unwrap().push(at.to_owned());
    let reply = match routes.iter_mut().find(|(p, _)| *p == at) {
        Some((_, queue)) if queue.len() > 1 => queue.pop_front(),
        Some((_, queue)) => queue.back().cloned(),
        None => None,
    };
    let _ = stream.write_all(&encode(reply.unwrap_or(Reply::Status(404))));
}

/// Polls the tree until `found` holds or `within` runs out; the tree that matched, or `None`.
async fn poll_tree(
    pilot: &Pilot,
    within: Duration,
    found: impl Fn(&Value) -> bool,
) -> Option<Value> {
    let deadline = Instant::now() + within;
    loop {
        let tree = pilot.ok("tree", json!({})).await;
        if found(&tree) {
            return Some(tree);
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The path the manifest's notes_asset names; the URL rule wants it under `v<version>`.
const NOTES_PATH: &str = "/releases/download/v99.0.0/notes.json";

/// Notes for the manifest to list: the bytes its size and SHA-256 describe, and what the
/// route answers, which may differ.
struct Listed<'a> {
    bytes: &'a [u8],
    replies: Vec<Reply>,
}

/// A signed 99.0.0 manifest whose target lists `listed`'s size and SHA-256 at this feed's
/// `http://127.0.0.1:<port>/artifact`, which answers `artifact`; and the key line.
fn feed(listed: &[u8], artifact: Vec<Reply>) -> (Feed, String) {
    feed_with_notes(listed, artifact, None)
}

/// [`feed`], and when `notes` is given the manifest also lists them as its signed
/// notes_asset at [`NOTES_PATH`], which answers their replies.
fn feed_with_notes(
    listed: &[u8],
    artifact: Vec<Reply>,
    notes: Option<Listed<'_>>,
) -> (Feed, String) {
    let key =
        minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519).unwrap();
    let server = Feed::serve(|port| {
        let notes_asset = notes.as_ref().map_or_else(String::new, |n| {
            format!(
                r#""notes_asset":{{"url":"http://127.0.0.1:{port}{NOTES_PATH}","size":{},"sha256":"{}"}},"#,
                n.bytes.len(),
                hex::encode(Sha256::digest(n.bytes))
            )
        });
        let manifest = format!(
            r#"{{"version":"99.0.0",{notes_asset}"targets":{{"{}":{{"url":"http://127.0.0.1:{port}/artifact","format":"appimage","size":{},"sha256":"{}"}}}}}}"#,
            target_id().expect("a release target for this host"),
            listed.len(),
            hex::encode(Sha256::digest(listed))
        );
        let sig = minisign::sign(
            Some(&key.pk),
            &key.sk,
            std::io::Cursor::new(manifest.as_bytes()),
            Some("timestamp:0\tfile:latest.json"),
            None,
        )
        .unwrap();
        let mut routes = vec![
            ("/latest.json", vec![Reply::Body(manifest.into_bytes())]),
            (
                "/latest.json.sig",
                vec![Reply::Body(STANDARD.encode(sig.to_string()).into_bytes())],
            ),
            ("/artifact", artifact),
        ];
        routes.extend(notes.map(|n| (NOTES_PATH, n.replies)));
        routes
    });
    (
        server,
        STANDARD.encode(key.pk.to_box().unwrap().to_string()),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn notice_only_for_unowned() {
    let (server, key_line) = feed(b"unused", vec![Reply::Status(404)]);
    let pilot = Pilot::start().await;
    let mut args = launch_args("headless");
    args["env"] = json!({
        "PLACEMAT_UPDATE_MANIFEST_URL": format!("http://127.0.0.1:{}/latest.json", server.port()),
        "PLACEMAT_TEST_UPDATE_KEYS": key_line,
    });
    pilot.ok("launch", args).await;
    let shown = |tree: &Value| find_node(tree, "update-notice").is_some();
    let Some(tree) = poll_tree(&pilot, Duration::from_secs(20), shown).await else {
        panic!(
            "no update notice within 20 s; the feed was asked for {:?}",
            server.seen()
        )
    };
    assert_eq!(
        node(&tree, "update-notice")["name"],
        json!(
            "Placemat 99.0.0 is available, but this copy was built from source, so download releases by hand."
        )
    );
    node(&tree, "update-download-page");
    node(&tree, "update-later");
    assert!(
        find_node(&tree, "update-whats-new").is_none(),
        "a manifest without notes offered What's new: {tree}"
    );
    assert!(
        find_node(&tree, "update-install").is_none(),
        "a source build offered to install: {tree}"
    );
    pilot
        .ok("click", json!({"target": {"id": ["update-later"]}}))
        .await;
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["update-notice"]}, "gone": true}),
        )
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(
        find_node(&tree, "update-notice").is_none(),
        "Later left the notice: {tree}"
    );
    pilot.assert_bus_untouched();
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_test_feed_a_source_build_shows_no_notice() {
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_args("headless")).await;
    pilot
        .ok("wait", json!({"target": {"id": ["open-board"]}}))
        .await;
    // Nothing marks a check that never ran, so watch a one-second window for a notice.
    let shown = |tree: &Value| find_node(tree, "update-notice").is_some();
    if let Some(tree) = poll_tree(&pilot, Duration::from_secs(1), shown).await {
        panic!("a source build without the test feed showed a notice: {tree}");
    }
}

const VERSION_AVAILABLE: &str = "Placemat 99.0.0 is available.";
const BUTTONS: [&str; 5] = [
    "update-install",
    "update-retry",
    "update-restart",
    "update-download-page",
    "update-later",
];

/// Headless launch args for a host that owns a stand-in AppImage and checks `server`.
fn owned_launch(server: &Feed, key_line: &str) -> Value {
    let mut args = launch_args("headless");
    args["env"] = json!({
        "PLACEMAT_UPDATE_MANIFEST_URL": format!("http://127.0.0.1:{}/latest.json", server.port()),
        "PLACEMAT_TEST_UPDATE_KEYS": key_line,
        "PLACEMAT_PILOT_INSTALL": "appimage",
    });
    args
}

/// Polls until the update notice reads `text`; the tree, or a panic with what the feed saw.
async fn notice_reads(pilot: &Pilot, server: &Feed, text: &str) -> Value {
    let reads =
        |tree: &Value| find_node(tree, "update-notice").is_some_and(|n| n["name"] == json!(text));
    if let Some(tree) = poll_tree(pilot, Duration::from_secs(20), reads).await {
        return tree;
    }
    let last = pilot.ok("tree", json!({})).await;
    panic!(
        "the notice never read {text:?}; the feed saw {:?}; last tree {last}",
        server.seen()
    );
}

async fn click(pilot: &Pilot, id: &str) {
    pilot.ok("click", json!({"target": {"id": [id]}})).await;
}

fn artifact_requests(server: &Feed) -> usize {
    server.seen().iter().filter(|p| *p == "/artifact").count()
}

/// The launch's data dir, from the `launch` result.
fn data_dir(launched: &Value) -> PathBuf {
    PathBuf::from(
        launched["data_dir"]
            .as_str()
            .expect("launch reports data_dir"),
    )
}

/// Updater files left in `dir` other than claim locks: staged downloads and `.part`s.
fn staged_leftovers(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("placemat-update-") && !n.ends_with(".lock"))
        .collect()
}

fn lock_files(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .filter(|e| {
            let name = e.as_ref().unwrap().file_name().into_string().unwrap();
            name.starts_with("placemat-update-") && name.ends_with(".lock")
        })
        .count()
}

/// Waits up to 20 s for `target` to hold `artifact`.
async fn installs(server: &Feed, target: &Path, artifact: &[u8]) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while std::fs::read(target).ok().as_deref() != Some(artifact) {
        assert!(
            Instant::now() < deadline,
            "Restart never installed; the feed saw {:?}",
            server.seen()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_download_then_retry_installs_at_quit() {
    let artifact = b"placemat 99.0.0 pilot artifact\n".to_vec();
    let gate = Gate::default();
    let held = Reply::Held(gate.clone(), Box::new(Reply::Body(artifact.clone())));
    let (server, key_line) = feed(&artifact, vec![Reply::Status(503), held]);
    let pilot = Pilot::start().await;
    let launched = pilot.ok("launch", owned_launch(&server, &key_line)).await;
    let data = data_dir(&launched);
    let target = data.join("Placemat.AppImage");

    let tree = notice_reads(&pilot, &server, VERSION_AVAILABLE).await;
    node(&tree, "update-install");
    node(&tree, "update-later");
    assert_eq!(std::fs::read(&target).unwrap(), placemat_pilot::STAND_IN);

    click(&pilot, "update-install").await;
    let tree = notice_reads(&pilot, &server, "Could not download Placemat 99.0.0.").await;
    node(&tree, "update-retry");
    assert_eq!(
        lock_files(&data),
        1,
        "the Install took no claim in {}",
        data.display()
    );

    click(&pilot, "update-retry").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while artifact_requests(&server) < 2 {
        assert!(
            Instant::now() < deadline,
            "Retry never reached the feed: {:?}",
            server.seen()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let tree = notice_reads(&pilot, &server, "Downloading Placemat 99.0.0\u{2026}").await;
    for id in BUTTONS {
        assert!(
            find_node(&tree, id).is_none(),
            "{id} offered while downloading: {tree}"
        );
    }

    gate.open();
    let tree = notice_reads(&pilot, &server, "Placemat 99.0.0 installs when you quit.").await;
    node(&tree, "update-restart");

    let closed = pilot.ok("close", json!({"keep_data": true})).await;
    let log = &closed["log_tail"];
    assert_eq!(
        std::fs::read(&target).unwrap(),
        artifact,
        "not installed at quit; log: {log}"
    );
    let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o644, "the install changed the stand-in's mode");
    assert_eq!(artifact_requests(&server), 2, "{:?}", server.seen());
    assert!(
        staged_leftovers(&data).is_empty(),
        "{:?}",
        staged_leftovers(&data)
    );
    assert!(
        !log.as_str()
            .unwrap_or("")
            .contains("cannot write the update"),
        "{log}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_bytes_end_in_a_final_failure() {
    let listed = b"placemat 99.0.0 pilot artifact\n".to_vec();
    let wrong: Vec<u8> = listed.iter().map(|b| b ^ 0x20).collect();
    assert_eq!(wrong.len(), listed.len());
    let (server, key_line) = feed(&listed, vec![Reply::Body(wrong)]);
    let pilot = Pilot::start().await;
    let launched = pilot.ok("launch", owned_launch(&server, &key_line)).await;
    let data = data_dir(&launched);

    notice_reads(&pilot, &server, VERSION_AVAILABLE).await;
    click(&pilot, "update-install").await;
    let tree = notice_reads(
        &pilot,
        &server,
        "The Placemat 99.0.0 download failed its check; get it from the download page.",
    )
    .await;
    node(&tree, "update-download-page");
    node(&tree, "update-later");
    assert!(
        find_node(&tree, "update-retry").is_none(),
        "a final failure offered Retry: {tree}"
    );

    pilot.ok("close", json!({"keep_data": true})).await;
    assert_eq!(
        artifact_requests(&server),
        1,
        "a final failure fetched again: {:?}",
        server.seen()
    );
    let target = data.join("Placemat.AppImage");
    assert_eq!(std::fs::read(&target).unwrap(), placemat_pilot::STAND_IN);
    assert!(
        staged_leftovers(&data).is_empty(),
        "{:?}",
        staged_leftovers(&data)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_installs_then_logs_the_refused_relaunch() {
    let artifact = b"placemat 99.0.0 pilot artifact\n".to_vec();
    let (server, key_line) = feed(&artifact, vec![Reply::Body(artifact.clone())]);
    let pilot = Pilot::start().await;
    let launched = pilot.ok("launch", owned_launch(&server, &key_line)).await;
    let data = data_dir(&launched);
    let target = data.join("Placemat.AppImage");

    notice_reads(&pilot, &server, VERSION_AVAILABLE).await;
    click(&pilot, "update-install").await;
    let tree = notice_reads(&pilot, &server, "Placemat 99.0.0 installs when you quit.").await;
    node(&tree, "update-restart");

    // Restart quits the app on its own: the quit hook installs before the process ends, so
    // the artifact landing before any close proves the click quit.
    click(&pilot, "update-restart").await;
    installs(&server, &target, &artifact).await;

    let closed = pilot.ok("close", json!({"keep_data": true})).await;
    let log = closed["log_tail"].as_str().unwrap_or("");
    let refused = format!(
        "placemat: relaunch after update failed: the pilot never relaunches {} with None",
        std::fs::canonicalize(&target).unwrap().display()
    );
    assert!(
        log.contains(&refused),
        "no refused relaunch in the log: {log}"
    );
    assert!(!log.contains("update install failed"), "{log}");
    assert_eq!(artifact_requests(&server), 1, "{:?}", server.seen());
    assert!(
        staged_leftovers(&data).is_empty(),
        "{:?}",
        staged_leftovers(&data)
    );
}

const READY: &str = "Placemat 99.0.0 installs when you quit.";
const OTHERS_OPEN: &str = "Placemat 99.0.0 is ready. Close your other Placemat windows, then \
    choose Restart now. If you see none, someone else signed in to this computer may have one \
    open, or one has stopped responding.";

/// [`owned_launch`], with another window open until `others-closed` is in the data dir.
fn launch_beside_a_window(server: &Feed, key_line: &str) -> Value {
    let mut args = owned_launch(server, key_line);
    args["env"]["PLACEMAT_PILOT_INSTALL"] = json!("appimage-beside-a-window");
    args
}

/// Asserts that the question about the unsaved `a.board` is up.
async fn asks_to_save(pilot: &Pilot) {
    let shown = pilot.ok("dialog", json!({})).await;
    assert_eq!(
        shown["dialog"]["message"],
        json!("Save changes to a.board?"),
        "{shown}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_waits_for_another_window_without_asking_about_changes() {
    let dir = tempfile::TempDir::new().unwrap();
    let board = dir.path().join("a.board");
    std::fs::write(&board, shapes(&["a", "b"])).unwrap();
    let artifact = b"placemat 99.0.0 pilot artifact\n".to_vec();
    let (server, key_line) = feed(&artifact, vec![Reply::Body(artifact.clone())]);
    let pilot = Pilot::start().await;
    let mut args = launch_beside_a_window(&server, &key_line);
    args["args"] = json!([&board]);
    let launched = pilot.ok("launch", args).await;
    let data = data_dir(&launched);
    let target = data.join("Placemat.AppImage");
    let others_closed = data.join("others-closed");

    // The banner moves the canvas, so the shape is clicked only once it shows.
    notice_reads(&pilot, &server, VERSION_AVAILABLE).await;
    dirty(&pilot).await;
    title_is(&pilot, "*a.board - Placemat").await;
    click(&pilot, "update-install").await;
    notice_reads(&pilot, &server, READY).await;

    // Refused at once: a question about changes would promise a restart that cannot follow.
    click(&pilot, "update-restart").await;
    let tree = notice_reads(&pilot, &server, OTHERS_OPEN).await;
    node(&tree, "update-restart");
    let none = pilot.ok("dialog", json!({})).await;
    assert!(none.get("dialog").is_none(), "{none}");
    assert_eq!(std::fs::read(&target).unwrap(), placemat_pilot::STAND_IN);

    std::fs::write(&others_closed, b"").unwrap();
    click(&pilot, "update-restart").await;
    asks_to_save(&pilot).await;
    notice_reads(&pilot, &server, READY).await;

    // A window opens while the question is up, so the answer must not quit the app.
    std::fs::remove_file(&others_closed).unwrap();
    pilot.ok("dialog", json!({"button": "Don't Save"})).await;
    let tree = notice_reads(&pilot, &server, OTHERS_OPEN).await;
    assert_eq!(leaves(&tree).len(), 1, "the edit is gone: {tree}");
    title_is(&pilot, "*a.board - Placemat").await;
    assert_eq!(std::fs::read(&target).unwrap(), placemat_pilot::STAND_IN);

    std::fs::write(&others_closed, b"").unwrap();
    click(&pilot, "update-restart").await;
    asks_to_save(&pilot).await;
    pilot.ok("dialog", json!({"button": "Don't Save"})).await;
    installs(&server, &target, &artifact).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plain_quit_beside_a_window_installs_nothing() {
    let artifact = b"placemat 99.0.0 pilot artifact\n".to_vec();
    let (server, key_line) = feed(&artifact, vec![Reply::Body(artifact.clone())]);
    let pilot = Pilot::start().await;
    let args = launch_beside_a_window(&server, &key_line);
    let launched = pilot.ok("launch", args).await;
    let target = data_dir(&launched).join("Placemat.AppImage");

    notice_reads(&pilot, &server, VERSION_AVAILABLE).await;
    click(&pilot, "update-install").await;
    notice_reads(&pilot, &server, READY).await;

    let closed = pilot.ok("close", json!({"keep_data": true})).await;
    let log = closed["log_tail"].as_str().unwrap_or("");
    assert!(
        log.contains(
            "placemat: could not keep the update for the other windows: the update is packaged \
             for another kind of install"
        ),
        "{log}"
    );
    assert_eq!(std::fs::read(&target).unwrap(), placemat_pilot::STAND_IN);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_restart_then_a_plain_quit_does_not_relaunch() {
    let dir = tempfile::TempDir::new().unwrap();
    let board = dir.path().join("a.board");
    std::fs::write(&board, shapes(&["a", "b"])).unwrap();
    let artifact = b"placemat 99.0.0 pilot artifact\n".to_vec();
    let (server, key_line) = feed(&artifact, vec![Reply::Body(artifact.clone())]);
    let pilot = Pilot::start().await;
    let mut args = owned_launch(&server, &key_line);
    args["args"] = json!([&board]);
    let launched = pilot.ok("launch", args).await;
    let target = data_dir(&launched).join("Placemat.AppImage");

    // The banner moves the canvas, so the shape is clicked only once it shows.
    notice_reads(&pilot, &server, VERSION_AVAILABLE).await;
    dirty(&pilot).await;
    title_is(&pilot, "*a.board - Placemat").await;
    click(&pilot, "update-install").await;
    notice_reads(&pilot, &server, READY).await;

    click(&pilot, "update-restart").await;
    asks_to_save(&pilot).await;
    pilot.ok("dialog", json!({"button": "Cancel"})).await;
    title_is(&pilot, "*a.board - Placemat").await;
    assert_eq!(std::fs::read(&target).unwrap(), placemat_pilot::STAND_IN);

    // The pilot's launcher refuses and logs every relaunch, so a silent log means none was tried.
    let closed = pilot.ok("close", json!({"keep_data": true})).await;
    let log = closed["log_tail"].as_str().expect("close reports the log");
    assert_eq!(std::fs::read(&target).unwrap(), artifact, "{log}");
    assert!(!log.contains("relaunch after update failed"), "{log}");
}

/// What is open when Restart now is pressed.
enum Shown<'a> {
    /// This file, launched on, with an unsaved edit when `edited`.
    File { board: &'a Path, edited: bool },
    /// A new board that holds one drawn shape and has no file.
    New,
}

/// Installs the update with `shown` open, presses Restart now, gives `answer` to the question
/// about changes, if one is due, and `save_to` to the save dialog, if one is due. Returns the
/// board the refused relaunch was given, as the log prints it.
async fn restart_with(shown: Shown<'_>, answer: Option<&str>, save_to: Option<&Path>) -> String {
    let artifact = b"placemat 99.0.0 pilot artifact\n".to_vec();
    let (server, key_line) = feed(&artifact, vec![Reply::Body(artifact.clone())]);
    let pilot = Pilot::start().await;
    let mut args = owned_launch(&server, &key_line);
    if let Shown::File { board, .. } = shown {
        args["args"] = json!([board]);
    }
    let launched = pilot.ok("launch", args).await;
    let target = data_dir(&launched).join("Placemat.AppImage");

    // The banner moves the canvas, so the shape is clicked only once it shows.
    notice_reads(&pilot, &server, VERSION_AVAILABLE).await;
    match shown {
        Shown::File { edited: false, .. } => title_is(&pilot, "a.board - Placemat").await,
        Shown::File { edited: true, .. } => {
            dirty(&pilot).await;
            title_is(&pilot, "*a.board - Placemat").await;
        }
        Shown::New => {
            pilot.ok("key", json!({"keys": "ctrl-n"})).await;
            title_is(&pilot, "Untitled - Placemat").await;
            pilot.ok("key", json!({"keys": "r"})).await;
            let (from, to) = (json!({"x": 640, "y": 300}), json!({"x": 840, "y": 420}));
            pilot.ok("drag", json!({"from": from, "to": to})).await;
            title_is(&pilot, "*Untitled - Placemat").await;
        }
    }
    click(&pilot, "update-install").await;
    notice_reads(&pilot, &server, READY).await;
    click(&pilot, "update-restart").await;
    if let Some(button) = answer {
        pilot.ok("dialog", json!({"button": button})).await;
    }
    if let Some(path) = save_to {
        pilot.ok("pick_file", json!({"paths": [path]})).await;
    }
    installs(&server, &target, &artifact).await;

    let closed = pilot.ok("close", json!({"keep_data": true})).await;
    let log = closed["log_tail"].as_str().expect("close reports the log");
    let before = format!(
        "the pilot never relaunches {} with ",
        std::fs::canonicalize(&target).unwrap().display()
    );
    let (_, after) = log.split_once(&before).unwrap_or_else(|| panic!("{log}"));
    after.lines().next().unwrap_or_default().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_reopens_the_board_that_was_open() {
    let dir = tempfile::TempDir::new().unwrap();
    let board = dir.path().join("a.board");
    std::fs::write(&board, shapes(&["a", "b"])).unwrap();
    let named = format!("{:?}", Some(&board));
    let clean = Shown::File {
        board: &board,
        edited: false,
    };
    assert_eq!(restart_with(clean, None, None).await, named);

    // The new app may start in another folder, so a relative path is made absolute. `..` at the
    // root stays there, so this one leads to the board from any folder.
    let climb = PathBuf::from("../".repeat(30)).join(board.strip_prefix("/").unwrap());
    let relative = Shown::File {
        board: &climb,
        edited: false,
    };
    let got = restart_with(relative, None, None).await;
    let path = got
        .strip_prefix("Some(\"")
        .and_then(|p| p.strip_suffix("\")"));
    let path = Path::new(path.unwrap_or_else(|| panic!("no board: {got}")));
    assert!(path.is_absolute(), "{got}");
    assert!(path.ends_with(board.strip_prefix("/").unwrap()), "{got}");
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_reopens_a_saved_board_whatever_becomes_of_its_changes() {
    for (answer, left) in [("Don't Save", 2), ("Save", 1)] {
        let dir = tempfile::TempDir::new().unwrap();
        let board = dir.path().join("a.board");
        std::fs::write(&board, shapes(&["a", "b"])).unwrap();
        let edited = Shown::File {
            board: &board,
            edited: true,
        };
        let got = restart_with(edited, Some(answer), None).await;
        assert_eq!(got, format!("{:?}", Some(&board)), "{answer}");
        let kept = load(&std::fs::read(&board).unwrap()).unwrap().board;
        assert_eq!(kept.len(), left, "{answer}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_reopens_a_new_board_only_from_the_file_it_was_saved_to() {
    let dir = tempfile::TempDir::new().unwrap();
    let saved = dir.path().join("plan.board");
    // The name is given without its extension, so the board's own path is what is passed on.
    let picked = dir.path().join("plan");
    let got = restart_with(Shown::New, Some("Save"), Some(&picked)).await;
    assert_eq!(got, format!("{:?}", Some(&saved)));
    assert!(saved.is_file());
    let got = restart_with(Shown::New, Some("Don't Save"), None).await;
    assert_eq!(got, "None");
}

/// The file names in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread")]
async fn the_launch_sweeps_what_a_gone_process_staged() {
    // A first launch makes the data dir the stand-in lives in; it is kept for the second.
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_args("headless")).await;
    let closed = pilot.ok("close", json!({"keep_data": true})).await;
    let data = data_dir(&closed);

    // Swept: a staged file and a `.part` with no lock, a name without a nonce, and a nonce
    // whose lock is unlocked and past the minute's grace.
    let gone = [
        "placemat-update-0123456789abcdef-99.0.0.AppImage",
        "placemat-update-0123456789abcdef-99.0.0.AppImage.part",
        "placemat-update-legacy.AppImage",
        "placemat-update-1111111111111111.lock",
        "placemat-update-1111111111111111-99.0.0.AppImage",
    ];
    for name in gone {
        std::fs::write(data.join(name), b"leftover").unwrap();
    }
    let aged = std::time::SystemTime::now() - Duration::from_secs(120);
    std::fs::File::options()
        .write(true)
        .open(data.join("placemat-update-1111111111111111.lock"))
        .unwrap()
        .set_modified(aged)
        .unwrap();
    // Kept: a fresh unlocked lock (inside the grace), a live claim whose lock this test
    // holds with its staged file, and a file the updater never names.
    let held_lock = data.join("placemat-update-3333333333333333.lock");
    let held = std::fs::File::create(&held_lock).unwrap();
    held.lock().unwrap();
    let kept = [
        "notes.txt",
        "placemat-update-2222222222222222.lock",
        "placemat-update-3333333333333333-99.0.0.AppImage",
    ];
    for name in kept {
        std::fs::write(data.join(name), b"keep").unwrap();
    }

    let mut args = launch_args("headless");
    args["keep_data"] = json!(true);
    args["env"] = json!({ "PLACEMAT_PILOT_INSTALL": "appimage" });
    pilot.ok("launch", args).await;
    let after = names(&data);
    pilot.ok("close", json!({})).await;
    drop(held);

    for name in gone {
        assert!(
            !after.contains(&name.to_owned()),
            "{name} survived: {after:?}"
        );
    }
    for name in kept
        .into_iter()
        .chain(["placemat-update-3333333333333333.lock", "Placemat.AppImage"])
    {
        assert!(
            after.contains(&name.to_owned()),
            "{name} was swept: {after:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_install_kind_fails_the_launch() {
    let pilot = Pilot::start().await;
    let mut args = launch_args("headless");
    args["env"] = json!({ "PLACEMAT_PILOT_INSTALL": "dmg" });
    let Value::Object(args) = args else {
        panic!("launch args are an object")
    };
    let params = CallToolRequestParams::new("launch".to_owned()).with_arguments(args);
    let text = match pilot.client.call_tool(params).await {
        Ok(r) => {
            assert_eq!(
                r.is_error,
                Some(true),
                "an unknown install kind launched: {r:?}"
            );
            format!("{:?} {:?}", r.structured_content, r.content)
        }
        Err(e) => e.to_string(),
    };
    assert!(
        text.contains("PLACEMAT_PILOT_INSTALL=") && text.contains("dmg"),
        "{text}"
    );
}

/// One GET for `path` on loopback `port`; the whole response.
fn get(port: u16, path: &str) -> Vec<u8> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    response
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Waits up to 10 s for the feed to record `n` requests.
fn wait_for_requests(feed: &Feed, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while feed.seen().len() < n {
        assert!(Instant::now() < deadline, "only saw {:?}", feed.seen());
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_route_answers_its_queue_in_order_then_repeats_the_last() {
    let feed = Feed::serve(|_| {
        vec![(
            "/artifact",
            vec![Reply::Status(503), Reply::Body(b"ok".to_vec())],
        )]
    });
    let replies: Vec<Vec<u8>> = (0..3).map(|_| get(feed.port(), "/artifact")).collect();
    assert!(
        replies[0].starts_with(b"HTTP/1.1 503 "),
        "{}",
        text(&replies[0])
    );
    for r in &replies[1..] {
        assert!(
            r.starts_with(b"HTTP/1.1 200 ") && r.ends_with(b"\r\n\r\nok"),
            "{}",
            text(r)
        );
    }
    let other = get(feed.port(), "/other");
    assert!(other.starts_with(b"HTTP/1.1 404 "), "{}", text(&other));
    assert_eq!(
        feed.seen(),
        ["/artifact", "/artifact", "/artifact", "/other"]
    );
}

#[test]
fn a_held_reply_waits_for_its_gate_and_then_never_again() {
    let gate = Gate::default();
    let held = Reply::Held(gate.clone(), Box::new(Reply::Body(b"late".to_vec())));
    let feed = Feed::serve(|_| vec![("/artifact", vec![Reply::Status(503), held])]);
    assert!(get(feed.port(), "/artifact").starts_with(b"HTTP/1.1 503 "));
    let port = feed.port();
    let client = std::thread::spawn(move || get(port, "/artifact"));
    wait_for_requests(&feed, 2);
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        !client.is_finished(),
        "a held reply went out before its gate opened"
    );
    gate.open();
    assert!(client.join().unwrap().ends_with(b"\r\n\r\nlate"));
    assert!(
        get(feed.port(), "/artifact").ends_with(b"\r\n\r\nlate"),
        "the open gate held again"
    );
    assert_eq!(feed.seen(), ["/artifact", "/artifact", "/artifact"]);
}

#[test]
fn dropping_the_feed_releases_a_held_reply() {
    let held = Reply::Held(Gate::default(), Box::new(Reply::Body(b"late".to_vec())));
    let feed = Feed::serve(|_| vec![("/artifact", vec![held])]);
    let port = feed.port();
    let client = std::thread::spawn(move || get(port, "/artifact"));
    wait_for_requests(&feed, 1);
    let start = Instant::now();
    drop(feed);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "drop waited on the hold"
    );
    assert!(client.join().unwrap().ends_with(b"\r\n\r\nlate"));
}

#[test]
fn a_feed_with_notes_lists_and_serves_them() {
    let notes = br#"{"schema":1}"#;
    let (served, _) = feed_with_notes(
        b"unused",
        vec![Reply::Status(404)],
        Some(Listed {
            bytes: notes,
            replies: vec![Reply::Body(notes.to_vec())],
        }),
    );
    let response = get(served.port(), "/latest.json");
    let at = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let doc: Value = serde_json::from_slice(&response[at..]).unwrap();
    let asset = &doc["notes_asset"];
    assert_eq!(
        asset["url"],
        json!(format!("http://127.0.0.1:{}{NOTES_PATH}", served.port()))
    );
    assert_eq!(asset["size"], json!(notes.len()));
    assert_eq!(asset["sha256"], json!(hex::encode(Sha256::digest(notes))));
    assert!(doc["targets"].is_object(), "{doc}");
    assert!(get(served.port(), NOTES_PATH).ends_with(notes));

    let (plain, _) = feed(b"unused", vec![Reply::Status(404)]);
    let manifest = text(&get(plain.port(), "/latest.json"));
    assert!(!manifest.contains("notes_asset"), "{manifest}");
}

/// Two releases that reach back past this build: 98.0.0's predecessor 0.0.1 is older than any
/// Placemat, so nothing is missing.
const NOTES_TWO: &str = r#"{"schema":1,"releases":[{"version":"99.0.0","previous":"98.0.0","date":"2026-12-20","groups":[{"kind":"features","title":"New features","items":[{"text":"Draw arrows","pr":123}]}]},{"version":"98.0.0","previous":"0.0.1","intro":"Boards.","groups":[{"kind":"fixes","items":[{"text":"No crash","pr":7}]}]}]}"#;

/// Headless launch args for a source build that checks `server`.
fn source_launch(server: &Feed, key_line: &str) -> Value {
    let mut args = launch_args("headless");
    args["env"] = json!({
        "PLACEMAT_UPDATE_MANIFEST_URL": format!("http://127.0.0.1:{}/latest.json", server.port()),
        "PLACEMAT_TEST_UPDATE_KEYS": key_line,
    });
    args
}

fn notes_requests(server: &Feed) -> usize {
    server.seen().iter().filter(|p| *p == NOTES_PATH).count()
}

/// Polls until `id` is in the tree; the tree, or a panic with what the feed saw.
async fn shows(pilot: &Pilot, server: &Feed, id: &str) -> Value {
    let found = |tree: &Value| find_node(tree, id).is_some();
    if let Some(tree) = poll_tree(pilot, Duration::from_secs(20), found).await {
        return tree;
    }
    let last = pilot.ok("tree", json!({})).await;
    panic!(
        "{id} never showed; the feed saw {:?}; last tree {last}",
        server.seen()
    );
}

async fn dialog_gone(pilot: &Pilot) {
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["update-notes-dialog"]}, "gone": true}),
        )
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whats_new_loads_the_listed_notes_once() {
    let gate = Gate::default();
    let held = Reply::Held(
        gate.clone(),
        Box::new(Reply::Body(NOTES_TWO.as_bytes().to_vec())),
    );
    let (server, key_line) = feed_with_notes(
        b"unused",
        vec![Reply::Status(404)],
        Some(Listed {
            bytes: NOTES_TWO.as_bytes(),
            replies: vec![held],
        }),
    );
    let pilot = Pilot::start().await;
    pilot.ok("launch", source_launch(&server, &key_line)).await;
    shows(&pilot, &server, "update-whats-new").await;
    assert_eq!(
        notes_requests(&server),
        0,
        "notes fetched before anyone asked"
    );

    click(&pilot, "update-whats-new").await;
    let tree = shows(&pilot, &server, "update-notes-loading").await;
    node(&tree, "update-notes-dialog");
    node(&tree, "update-notes-scroll");
    // Focus must land inside the dialog (the kit's focus trap), not stay behind it. The
    // headless tree reports no focus, so prove it by use: Space presses only a focused button,
    // and Close is the dialog's one tab stop.
    pilot.ok("key", json!({"keys": "tab"})).await;
    pilot.ok("key", json!({"keys": "space"})).await;
    dialog_gone(&pilot).await;
    click(&pilot, "update-whats-new").await;
    shows(&pilot, &server, "update-notes-loading").await;
    gate.open();
    let tree = shows(&pilot, &server, "update-notes-release:1").await;
    assert_eq!(
        node(&tree, "update-notes-release:0")["name"],
        json!("Placemat 99.0.0 (2026-12-20)")
    );
    assert_eq!(
        node(&tree, "update-notes-release:1")["name"],
        json!("Placemat 98.0.0")
    );
    assert!(find_node(&tree, "update-notes-loading").is_none(), "{tree}");
    let shot = Path::new(env!("CARGO_TARGET_TMPDIR")).join("update-notes.png");
    pilot.ok("screenshot", json!({"save_to": shot})).await;
    assert!(std::fs::metadata(&shot).unwrap().len() > 0);

    pilot.ok("key", json!({"keys": "escape"})).await;
    dialog_gone(&pilot).await;

    click(&pilot, "update-whats-new").await;
    shows(&pilot, &server, "update-notes-release:0").await;
    click(&pilot, "update-notes-close").await;
    dialog_gone(&pilot).await;
    assert_eq!(notes_requests(&server), 1, "{:?}", server.seen());
    node(&pilot.ok("tree", json!({})).await, "update-notice");
}

/// A release whose second group holds a change with three issues: a short name, a long sentence
/// and a long name with no space to break at.
const NOTES_ISSUES: &str = r#"{"schema":1,"releases":[{"version":"99.0.0","previous":"0.0.1","groups":[{"kind":"features","items":[{"text":"Draw arrows","pr":123}]},{"kind":"fixes","items":[{"text":"Safer updates","pr":473,"issues":[{"text":"Updating works","issue":454},{"text":"An older download no longer replaces a newer install, even when the older one finished last, the machine went to sleep in between and a second window was still open","issue":455},{"text":"crates/placemat-app/src/updates/a_module_name_that_goes_on_for_much_longer_than_the_dialog_is_wide_and_never_has_a_space.rs","issue":463}]}]}]}]}"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_change_lists_its_issues_wrapped_inside_the_dialog() {
    let (server, key_line) = feed_with_notes(
        b"unused",
        vec![Reply::Status(404)],
        Some(Listed {
            bytes: NOTES_ISSUES.as_bytes(),
            replies: vec![Reply::Body(NOTES_ISSUES.as_bytes().to_vec())],
        }),
    );
    let pilot = Pilot::start().await;
    pilot.ok("launch", source_launch(&server, &key_line)).await;
    shows(&pilot, &server, "update-whats-new").await;
    click(&pilot, "update-whats-new").await;
    let tree = shows(&pilot, &server, "update-notes-issue:0:1:2").await;
    let shot = Path::new(env!("CARGO_TARGET_TMPDIR")).join("update-notes-issues.png");
    pilot.ok("screenshot", json!({"save_to": shot})).await;

    // The change's id counts across groups, so the second group's first change is 1.
    for (id, name) in [
        ("update-notes-item:0:0", "\u{2022} Draw arrows (#123)"),
        ("update-notes-item:0:1", "\u{2022} Safer updates (#473)"),
        ("update-notes-issue:0:1:0", "\u{2022} Updating works (#454)"),
    ] {
        assert_eq!(node(&tree, id)["name"], json!(name), "{id}");
    }
    assert!(
        find_node(&tree, "update-notes-issue:0:0:0").is_none(),
        "{tree}"
    );

    let (dialog_x, _, dialog_w, _) = rect(node(&tree, "update-notes-dialog"));
    let one_line = rect(node(&tree, "update-notes-issue:0:1:0")).3;
    let mut above = rect(node(&tree, "update-notes-item:0:1"));
    for n in 0..3 {
        let id = format!("update-notes-issue:0:1:{n}");
        let at = rect(node(&tree, &id));
        assert!(at.1 >= above.1 + above.3, "{id} {at:?} overlaps {above:?}");
        assert!(
            at.0 + at.2 <= dialog_x + dialog_w + 0.5,
            "{id} {at:?} leaves the dialog"
        );
        if n > 0 {
            assert!(
                at.3 >= 2.0 * one_line - 0.5,
                "{id} {at:?} is one line of {one_line}"
            );
        }
        above = at;
    }
}

/// One release whose predecessor 98.0.0 is newer than this build, so releases are missing.
const NOTES_GAP: &str = r#"{"schema":1,"releases":[{"version":"99.0.0","previous":"98.0.0","groups":[{"kind":"features","items":[{"text":"Draw arrows"}]}]}]}"#;

#[tokio::test(flavor = "multi_thread")]
async fn tampered_notes_fail_and_install_still_works() {
    let artifact = b"placemat 99.0.0 pilot artifact\n".to_vec();
    let tampered = NOTES_TWO.replace("Draw", "Drew").into_bytes();
    assert_eq!(tampered.len(), NOTES_TWO.len());
    let (server, key_line) = feed_with_notes(
        &artifact,
        vec![Reply::Body(artifact.clone())],
        Some(Listed {
            bytes: NOTES_TWO.as_bytes(),
            replies: vec![Reply::Body(tampered)],
        }),
    );
    let pilot = Pilot::start().await;
    pilot.ok("launch", owned_launch(&server, &key_line)).await;
    notice_reads(&pilot, &server, VERSION_AVAILABLE).await;

    click(&pilot, "update-whats-new").await;
    let tree = shows(&pilot, &server, "update-notes-failed").await;
    assert!(
        find_node(&tree, "update-notes-release:0").is_none(),
        "tampered notes were shown: {tree}"
    );
    click(&pilot, "update-notes-close").await;
    dialog_gone(&pilot).await;

    let tree = pilot.ok("tree", json!({})).await;
    assert_ne!(
        node(&tree, "update-install")["disabled"].as_bool(),
        Some(true),
        "{tree}"
    );
    click(&pilot, "update-install").await;
    notice_reads(&pilot, &server, "Placemat 99.0.0 installs when you quit.").await;
    assert_eq!(notes_requests(&server), 1, "{:?}", server.seen());
    pilot.ok("close", json!({})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gap_before_the_listed_notes_offers_the_release_page() {
    let (server, key_line) = feed_with_notes(
        b"unused",
        vec![Reply::Status(404)],
        Some(Listed {
            bytes: NOTES_GAP.as_bytes(),
            replies: vec![Reply::Body(NOTES_GAP.as_bytes().to_vec())],
        }),
    );
    let pilot = Pilot::start().await;
    pilot.ok("launch", source_launch(&server, &key_line)).await;
    shows(&pilot, &server, "update-whats-new").await;
    click(&pilot, "update-whats-new").await;
    let tree = shows(&pilot, &server, "update-notes-older").await;
    node(&tree, "update-notes-release:0");
    assert!(
        find_node(&tree, "update-notes-release:1").is_none(),
        "{tree}"
    );
    assert!(find_node(&tree, "update-notes-failed").is_none(), "{tree}");
}

// All three rows that can wait at a start, in the smallest window the app allows.
#[tokio::test(flavor = "multi_thread")]
async fn an_update_a_recovered_board_and_a_crash_report_fit_the_smallest_window() {
    let (width, height) = (480.0, 320.0);
    let (server, key_line) = feed(b"unused", vec![Reply::Status(404)]);
    for appearance in ["light", "dark"] {
        let pilot = Pilot::start().await;
        let data = kept::data_dir(&pilot).await;
        kept::leave_report(&data.join("crashes"));
        kept::put(&data, 'a', "mine.board", 12, &shapes(&["a", "b"]));
        let mut args = source_launch(&server, &key_line);
        args["width"] = json!(width);
        args["height"] = json!(height);
        args["keep_data"] = json!(true);
        args["appearance"] = json!(appearance);
        pilot.ok("launch", args).await;
        shows(&pilot, &server, "recovery-offer").await;
        shows(&pilot, &server, "crash-offer").await;
        let tree = shows(&pilot, &server, "update-notice").await;
        let rows =
            ["update-notice", "recovery-offer", "crash-offer"].map(|id| rect(node(&tree, id)));
        for pair in rows.windows(2) {
            assert!(pair[0].1 + pair[0].3 <= pair[1].1, "{rows:?}");
        }
        assert!(rows[2].1 + rows[2].3 <= height, "{rows:?}");
        let buttons = ["crash-report", "crash-copy", "crash-dismiss", "crash-never"];
        let shot = format!("crash-three-rows-{appearance}");
        kept::look_wide(&pilot, width, "crash-offer", &buttons, &shot).await;
        pilot.ok("close", json!({})).await;
        pilot.assert_bus_untouched();
    }
}
