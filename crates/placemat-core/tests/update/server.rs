//! The loopback harness itself, driven by a raw socket so it is checked without the client it
//! will test.

use crate::support::{Reply, Server, TestKey, dead_port, publish};
use placemat_core::update::verify_manifest;
use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::sync::mpsc;
use std::time::{Duration, Instant};

// One HTTP/1.1 GET with `headers`, returning everything the server wrote before closing.
fn raw_get(s: &Server, target: &str, headers: &[&str]) -> String {
    let base = s.url("");
    let addr = base.trim_start_matches("http://");
    let mut stream = TcpStream::connect(addr).unwrap();
    let mut request = format!("GET {target} HTTP/1.1\r\nHost: {addr}\r\n");
    for h in headers {
        request.push_str(h);
        request.push_str("\r\n");
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).unwrap();
    out
}

// The server's loopback address, as `host:port`.
fn addr(s: &Server) -> String {
    s.url("").trim_start_matches("http://").to_owned()
}

fn body(response: &str) -> &str {
    response.split_once("\r\n\r\n").unwrap().1
}

#[test]
fn server_answers_routes_and_404s_the_rest() {
    let s = Server::start();
    s.route("/latest.json", Reply::Body(b"{}".to_vec()));
    let ok = raw_get(&s, "/latest.json", &[]);
    assert!(ok.starts_with("HTTP/1.1 200 "), "{ok}");
    assert!(ok.contains("content-length: 2\r\n"), "{ok}");
    assert_eq!(body(&ok), "{}");
    let missing = raw_get(&s, "/missing", &[]);
    assert!(missing.starts_with("HTTP/1.1 404 "), "{missing}");
    s.route("/gone", Reply::Status(503));
    let gone = raw_get(&s, "/gone", &[]);
    assert!(gone.starts_with("HTTP/1.1 503 "), "{gone}");
}

#[test]
fn server_redirects_and_hangs_up() {
    let s = Server::start();
    s.route("/a", Reply::Redirect(s.url("/b")));
    let hop = raw_get(&s, "/a", &[]);
    assert!(hop.starts_with("HTTP/1.1 302 "), "{hop}");
    assert!(
        hop.contains(&format!("location: {}\r\n", s.url("/b"))),
        "{hop}"
    );
    s.route("/h", Reply::Hangup);
    assert_eq!(raw_get(&s, "/h", &[]), "");
}

#[test]
fn server_records_path_query_and_lowercased_headers() {
    let s = Server::start();
    raw_get(
        &s,
        "/latest.json?x=1",
        &["User-Agent: probe", "Accept: */*"],
    );
    let seen = s.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    let r = &seen[0];
    assert_eq!(
        (r.path.as_str(), r.query.as_deref()),
        ("/latest.json", Some("x=1"))
    );
    assert_eq!(r.names(), ["accept", "host", "user-agent"]);
    assert_eq!(r.header("user-agent"), Some("probe"));
    assert_eq!(r.header("referer"), None);
}

#[test]
fn server_records_headers_without_a_colon_or_valid_utf8() {
    let s = Server::start();
    let addr = s.url("").trim_start_matches("http://").to_owned();
    let mut stream = TcpStream::connect(&addr).unwrap();
    let mut request = b"GET /h HTTP/1.1\r\nhost: h\r\nnocolon\r\nx-bin: ".to_vec();
    request.extend_from_slice(b"\xff\xfe\r\nx-after: 1\r\n\r\n");
    stream.write_all(&request).unwrap();
    stream.read_to_end(&mut Vec::new()).unwrap();
    let seen = s.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].names(), ["host", "nocolon", "x-after", "x-bin"]);
    assert_eq!(seen[0].header("x-after"), Some("1"));
}

#[test]
fn server_slow_reply_waits_before_answering() {
    let s = Server::start();
    s.route(
        "/slow",
        Reply::Slow(Duration::from_millis(300), b"x".to_vec()),
    );
    let start = Instant::now();
    let out = raw_get(&s, "/slow", &[]);
    assert!(
        start.elapsed() >= Duration::from_millis(300),
        "answered early"
    );
    assert_eq!(body(&out), "x");
}

#[test]
fn publish_serves_a_verifiable_signature() {
    let (s, k) = (Server::start(), TestKey::generate());
    publish(&s, &k, "{}");
    assert_eq!(body(&raw_get(&s, "/latest.json", &[])), "{}");
    let sig = raw_get(&s, "/latest.json.sig", &[]);
    assert_eq!(
        verify_manifest(b"{}", body(&sig).as_bytes(), &[k.key_line()])
            .map(|v| v.as_bytes().to_vec()),
        Ok(b"{}".to_vec())
    );
}

#[test]
fn dead_port_refuses_connections() {
    let got = TcpStream::connect(("127.0.0.1", dead_port()));
    assert!(got.is_err(), "something listens on the dead port: {got:?}");
}

#[test]
fn server_stops_listening_when_dropped() {
    let s = Server::start();
    let addr = addr(&s);
    // Drop off-thread so a server that never joins its accept thread fails here, not hangs.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        drop(s);
        tx.send(()).unwrap();
    });
    rx.recv_timeout(Duration::from_secs(10))
        .expect("dropping the server did not return in time");
    let got = TcpStream::connect(&addr);
    assert!(got.is_err(), "the dropped server still listens: {got:?}");
}

#[test]
fn server_cuts_off_a_silent_client() {
    let s = Server::start();
    let mut stream = TcpStream::connect(addr(&s)).unwrap();
    let bound = Duration::from_secs(10);
    stream.set_read_timeout(Some(bound)).unwrap();
    let start = Instant::now();
    let got = stream.read_to_end(&mut Vec::new());
    assert!(got.is_ok(), "the server kept a silent client open: {got:?}");
    assert!(start.elapsed() < bound, "cut off too late");
    assert!(s.seen().is_empty(), "{:?}", s.seen());
}

#[test]
fn server_refuses_an_over_long_request_line() {
    let s = Server::start();
    let mut stream = TcpStream::connect(addr(&s)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let request = format!("GET /{} HTTP/1.1\r\nhost: h\r\n\r\n", "a".repeat(16 * 1024));
    stream.write_all(request.as_bytes()).unwrap();
    // A refused line may close with unread bytes, which resets the socket; either end is fine.
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    assert!(!out.starts_with(b"HTTP/1.1 404"), "the line was served");
    assert!(s.seen().is_empty(), "the line was recorded");
}
