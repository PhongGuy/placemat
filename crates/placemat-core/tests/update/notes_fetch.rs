//! `release_notes`: the notes fetch over the loopback server.

use std::time::Duration;

use crate::support::{
    Reply, Server, TARGET, TestKey, chain, dead_port, feed_config, notes_doc, publish, sha256_hex,
};
use placemat_core::update::{Available, NotesError, Timeouts, check, release_notes};

const NOTES_PATH: &str = "/releases/download/v99.0.0/notes.json";

// Publishes 99.0.0 whose notes_asset is the raw JSON `notes`, and returns the offer; the
// manifest and notes requests may each take `manifest`.
fn offer_raw(s: &Server, notes: &str, manifest: Duration) -> Available {
    let k = TestKey::generate();
    let m = format!(
        r#"{{"version":"99.0.0","targets":{{"{TARGET}":{{"url":"{}","format":"appimage","size":1,"sha256":"{}"}}}},"notes_asset":{notes}}}"#,
        s.url("/artifact"),
        sha256_hex(b"x"),
    );
    publish(s, &k, &m);
    let mut t = Timeouts::default();
    t.manifest = manifest;
    check(&feed_config(&s.url("/latest.json"), &k, "1.0.0").with_timeouts(t))
        .unwrap()
        .expect("offered")
}

// Lists `listed` (its size and digest) at NOTES_PATH, serves `reply` there, returns the offer.
fn offer_with(s: &Server, listed: &[u8], reply: Reply) -> Available {
    s.route(NOTES_PATH, reply);
    let notes = format!(
        r#"{{"url":"{}","size":{},"sha256":"{}"}}"#,
        s.url(NOTES_PATH),
        listed.len(),
        sha256_hex(listed)
    );
    offer_raw(s, &notes, Duration::from_secs(30))
}

fn head_doc() -> Vec<u8> {
    notes_doc(&[("99.0.0", Some("98.0.0")), ("98.0.0", None)]).into_bytes()
}

#[test]
fn release_notes_fetches_verifies_and_parses() {
    let s = Server::start();
    let body = head_doc();
    let a = offer_with(&s, &body, Reply::Body(body.clone()));
    let n = release_notes(&a).unwrap();
    let got: Vec<_> = n.releases().iter().map(|e| e.version()).collect();
    assert_eq!(got, ["99.0.0", "98.0.0"]);
}

#[test]
fn the_notes_request_sends_the_manifest_header_set() {
    let s = Server::start();
    let body = head_doc();
    let a = offer_with(&s, &body, Reply::Body(body.clone()));
    release_notes(&a).unwrap();
    let seen = s.seen();
    let names = |p: &str| seen.iter().find(|r| r.path == p).unwrap().names();
    assert_eq!(names(NOTES_PATH), names("/latest.json"));
}

#[test]
fn a_redirect_is_followed() {
    let s = Server::start();
    let body = head_doc();
    s.route("/elsewhere/notes.json", Reply::Body(body.clone()));
    let a = offer_with(&s, &body, Reply::Redirect(s.url("/elsewhere/notes.json")));
    assert!(release_notes(&a).is_ok());
}

#[test]
fn no_listing_is_not_published_and_a_bad_listing_is_invalid() {
    let s = Server::start();
    let a = offer_raw(&s, "null", Duration::from_secs(30));
    assert_eq!(release_notes(&a).unwrap_err(), NotesError::NotPublished);
    let bad = format!(
        r#"{{"url":"{}","size":1,"sha256":"{}"}}"#,
        s.url("/wrong/notes.json"),
        sha256_hex(b"x")
    );
    let a = offer_raw(&s, &bad, Duration::from_secs(30));
    assert!(matches!(release_notes(&a), Err(NotesError::Invalid(_))));
    assert!(
        s.seen().iter().all(|r| !r.path.contains("notes")),
        "a refused listing was fetched"
    );
}

#[test]
fn a_failed_status_is_http() {
    for code in [404, 503] {
        let s = Server::start();
        let a = offer_with(&s, &head_doc(), Reply::Status(code));
        assert_eq!(release_notes(&a).unwrap_err(), NotesError::Http(code));
    }
}

#[test]
fn a_body_of_any_other_length_is_a_size_mismatch() {
    let body = head_doc();
    let mut longer = body.clone();
    longer.push(b' ');
    for reply in [
        Reply::Body(longer),
        Reply::Body(body[..body.len() - 1].to_vec()),
        Reply::CutShort(body.len(), body[..10].to_vec()),
    ] {
        let s = Server::start();
        let a = offer_with(&s, &body, reply);
        assert!(matches!(
            release_notes(&a),
            Err(NotesError::SizeMismatch | NotesError::Offline(_))
        ));
    }
    // The over-long and short bodies are answered in full, so they must be exactly SizeMismatch.
    let s = Server::start();
    let mut longer = body.clone();
    longer.push(b' ');
    let a = offer_with(&s, &body, Reply::Body(longer));
    assert_eq!(release_notes(&a).unwrap_err(), NotesError::SizeMismatch);
    let s = Server::start();
    let a = offer_with(&s, &body, Reply::Body(body[..body.len() - 1].to_vec()));
    assert_eq!(release_notes(&a).unwrap_err(), NotesError::SizeMismatch);
}

// A body past the size + 1 read limit is cut off on the wire and is still a size mismatch.
#[test]
fn a_body_past_the_read_limit_is_a_size_mismatch() {
    let s = Server::start();
    let body = head_doc();
    let mut longer = body.clone();
    longer.extend_from_slice(&[b' '; 1024]);
    let a = offer_with(&s, &body, Reply::Body(longer));
    assert_eq!(release_notes(&a).unwrap_err(), NotesError::SizeMismatch);
}

#[test]
fn a_wrong_digest_is_a_hash_mismatch() {
    let s = Server::start();
    let body = head_doc();
    let mut other = body.clone();
    *other.last_mut().unwrap() = b' ';
    let a = offer_with(&s, &body, Reply::Body(other));
    assert_eq!(release_notes(&a).unwrap_err(), NotesError::HashMismatch);
}

#[test]
fn the_newest_entry_must_be_the_offered_version() {
    let s = Server::start();
    let body = notes_doc(&chain(3)).into_bytes();
    let a = offer_with(&s, &body, Reply::Body(body.clone()));
    assert!(matches!(release_notes(&a), Err(NotesError::Invalid(_))));
}

#[test]
fn an_unknown_schema_is_reported() {
    let s = Server::start();
    let body = br#"{"schema":2,"releases":[]}"#.to_vec();
    let a = offer_with(&s, &body, Reply::Body(body.clone()));
    assert_eq!(
        release_notes(&a).unwrap_err(),
        NotesError::UnsupportedSchema(2)
    );
}

#[test]
fn a_slow_server_is_a_timeout() {
    let s = Server::start();
    let body = head_doc();
    s.route(
        NOTES_PATH,
        Reply::Slow(Duration::from_secs(5), body.clone()),
    );
    let notes = format!(
        r#"{{"url":"{}","size":{},"sha256":"{}"}}"#,
        s.url(NOTES_PATH),
        body.len(),
        sha256_hex(&body)
    );
    let a = offer_raw(&s, &notes, Duration::from_secs(1));
    assert_eq!(release_notes(&a).unwrap_err(), NotesError::Timeout);
}

#[test]
fn an_unreachable_server_is_offline() {
    let s = Server::start();
    let url = format!("http://127.0.0.1:{}{NOTES_PATH}", dead_port());
    let a = offer_raw(
        &s,
        &format!(
            r#"{{"url":"{url}","size":1,"sha256":"{}"}}"#,
            sha256_hex(b"x")
        ),
        Duration::from_secs(30),
    );
    assert!(matches!(release_notes(&a), Err(NotesError::Offline(_))));
}
