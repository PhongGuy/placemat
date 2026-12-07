//! The update notice in the running app, against a loopback feed signed with a throwaway key.
//! A source build under the test feed is not an install the updater owns, so the notice offers
//! the download page, never Install. Never clicks the download page, which opens a browser.

mod common;

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::{Pilot, find_node, launch_args, node};
use placemat_core::update::target_id;
use serde_json::{Value, json};

/// A plain HTTP server on a loopback port that answers `files` (path, body), one request per
/// connection, any other path a 404, and records each path it is asked for. Dropping it stops
/// the accept thread and joins it.
struct Feed {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

impl Feed {
    fn serve(files: Vec<(&'static str, Vec<u8>)>) -> Feed {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let stop: Arc<AtomicBool> = Arc::default();
        let (log, halt) = (Arc::clone(&seen), Arc::clone(&stop));
        let accept = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if halt.load(Ordering::SeqCst) {
                    break;
                }
                answer(stream, &files, &log);
            }
        });
        Feed {
            addr,
            seen,
            stop,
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
    // Raise the stop flag, then wake the blocked accept with a connection of our own so the
    // thread sees it and ends. If that wake cannot connect, the join would hang, so skip it.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let woke = TcpStream::connect_timeout(&self.addr, Duration::from_secs(3)).is_ok();
        if let Some(accept) = self.accept.take()
            && woke
        {
            let _ = accept.join();
        }
    }
}

// Reads one request through its blank line, so the client sees a whole exchange, and answers
// it. Read and write timeouts keep a stalled client from holding the accept thread.
fn answer(mut stream: TcpStream, files: &[(&str, Vec<u8>)], seen: &Mutex<Vec<String>>) {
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
    let reply = match files.iter().find(|(p, _)| *p == at) {
        Some((_, body)) => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            [head.into_bytes(), body.clone()].concat()
        }
        None => {
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
        }
    };
    let _ = stream.write_all(&reply);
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

/// A signed 99.0.0 manifest for this host's target on loopback, and the key line that
/// verifies it.
fn feed() -> (Feed, String) {
    let key = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    let manifest = format!(
        r#"{{"version":"99.0.0","targets":{{"{}":{{"url":"http://127.0.0.1:9/artifact","format":"appimage","size":1,"sha256":"{}"}}}}}}"#,
        target_id().expect("a release target for this host"),
        "0".repeat(64)
    );
    let sig = minisign::sign(
        Some(&key.pk),
        &key.sk,
        std::io::Cursor::new(manifest.as_bytes()),
        Some("timestamp:0\tfile:latest.json"),
        None,
    )
    .unwrap();
    let server = Feed::serve(vec![
        ("/latest.json", manifest.into_bytes()),
        (
            "/latest.json.sig",
            STANDARD.encode(sig.to_string()).into_bytes(),
        ),
    ]);
    (
        server,
        STANDARD.encode(key.pk.to_box().unwrap().to_string()),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn notice_only_for_unowned() {
    let (server, key_line) = feed();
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
