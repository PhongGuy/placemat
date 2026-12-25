//! `hold`: a staged update kept on disk with its proof, and what may already be in its place.

use crate::support::{Reply, Server, TARGET, TestKey, feed_config, leftovers, publish, sha256_hex};
use placemat_core::update::{Claim, Staged, UpdateConfig, check, download, hold};
use std::path::{Path, PathBuf};

const BODY: &[u8] = b"a setup program";

/// Stages `version` in `dir` through a real check and download, signed by `key`.
fn staged(dir: &Path, key: &TestKey, version: &str, body: &[u8]) -> (Staged, UpdateConfig) {
    staged_as("nsis", dir, key, version, body)
}

fn staged_as(
    format: &str,
    dir: &Path,
    key: &TestKey,
    version: &str,
    body: &[u8],
) -> (Staged, UpdateConfig) {
    let s = Server::start();
    s.route("/artifact", Reply::Body(body.to_vec()));
    let m = format!(
        r#"{{"version":"{version}","targets":{{"{TARGET}":{{"url":"{}","format":"{format}","size":{},"sha256":"{}"}}}}}}"#,
        s.url("/artifact"),
        body.len(),
        sha256_hex(body)
    );
    publish(&s, key, &m);
    let cfg = feed_config(&s.url("/latest.json"), key, "1.0.0");
    let offer = check(&cfg).unwrap().expect("offered");
    let claim = Claim::new(dir).unwrap();
    (download(&offer, &claim, |_, _| {}).unwrap(), cfg)
}

fn folder(dir: &Path, version: &str) -> PathBuf {
    dir.join(format!("placemat-pending-{version}"))
}

#[test]
fn a_held_update_keeps_its_file_manifest_and_signature() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
    hold(st, &cfg).unwrap();
    assert_eq!(leftovers(dir.path()), ["placemat-pending-99.0.0"]);
    let at = folder(dir.path(), "99.0.0");
    assert_eq!(
        leftovers(&at),
        ["artifact.exe", "latest.json", "latest.json.sig"]
    );
    assert_eq!(std::fs::read(at.join("artifact.exe")).unwrap(), BODY);
}

#[test]
fn a_good_copy_already_there_stays() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    for _ in 0..2 {
        let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
        hold(st, &cfg).unwrap();
    }
    assert_eq!(leftovers(dir.path()), ["placemat-pending-99.0.0"]);
}

// The good copy answers first, so what became of the second download does not matter.
#[test]
fn a_good_copy_already_there_outlives_a_damaged_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
    hold(st, &cfg).unwrap();
    let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
    std::fs::write(st.path(), b"a sEtup program").unwrap();
    hold(st, &cfg).unwrap();
    assert_eq!(leftovers(dir.path()), ["placemat-pending-99.0.0"]);
    let artifact = folder(dir.path(), "99.0.0").join("artifact.exe");
    assert_eq!(std::fs::read(artifact).unwrap(), BODY);
}

#[test]
fn a_damaged_copy_already_there_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let at = folder(dir.path(), "99.0.0");
    for damage in ["artifact.exe", "latest.json", "latest.json.sig"] {
        let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
        hold(st, &cfg).unwrap();
        std::fs::write(at.join(damage), b"x").unwrap();
        let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
        hold(st, &cfg).unwrap();
        assert_eq!(
            std::fs::read(at.join("artifact.exe")).unwrap(),
            BODY,
            "{damage}"
        );
        assert_eq!(
            leftovers(dir.path()),
            ["placemat-pending-99.0.0"],
            "{damage}"
        );
        std::fs::remove_dir_all(&at).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn a_link_in_the_folders_place_is_replaced_and_never_followed() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("artifact.exe"), b"keep").unwrap();
    let key = TestKey::generate();
    let at = folder(dir.path(), "99.0.0");
    std::os::unix::fs::symlink(outside.path(), &at).unwrap();
    let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
    hold(st, &cfg).unwrap();
    assert!(std::fs::symlink_metadata(&at).unwrap().is_dir());
    assert_eq!(
        std::fs::read(outside.path().join("artifact.exe")).unwrap(),
        b"keep"
    );
}

// The folder's name decides nothing: an older release under a newer name must not push the
// newer one out.
#[test]
fn a_good_copy_of_another_version_under_the_name_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "2.0.0", b"two");
    hold(st, &cfg).unwrap();
    std::fs::rename(folder(dir.path(), "2.0.0"), folder(dir.path(), "3.0.0")).unwrap();
    let (st, cfg) = staged(dir.path(), &key, "3.0.0", b"three");
    hold(st, &cfg).unwrap();
    let artifact = folder(dir.path(), "3.0.0").join("artifact.exe");
    assert_eq!(std::fs::read(artifact).unwrap(), b"three");
}

#[cfg(unix)]
#[test]
fn a_hold_that_cannot_write_leaves_nothing_behind() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
    let mode =
        |m| std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    let got = hold(st, &cfg);
    mode(0o700);
    assert!(got.is_err(), "{got:?}");
    assert!(!folder(dir.path(), "99.0.0").exists());
}

// The bytes are checked again on the way in, so a file swapped after the download is dropped
// here and cannot push out a copy already pending.
#[test]
fn a_staged_file_changed_since_its_download_is_not_held() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
    std::fs::write(st.path(), b"a sEtup program").unwrap();
    let got = hold(st, &cfg);
    assert!(got.is_err(), "{got:?}");
    assert!(leftovers(dir.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn a_staged_file_that_became_a_link_is_not_held() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let twin = outside.path().join("twin");
    std::fs::write(&twin, BODY).unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
    std::fs::remove_file(st.path()).unwrap();
    std::os::unix::fs::symlink(&twin, st.path()).unwrap();
    let got = hold(st, &cfg);
    assert!(got.is_err(), "{got:?}");
    assert!(leftovers(dir.path()).is_empty());
    assert_eq!(std::fs::read(&twin).unwrap(), BODY);
}

#[test]
fn an_update_this_build_would_not_be_offered_is_not_held() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let url = "http://127.0.0.1:1/latest.json";
    let not_newer = feed_config(url, &key, "99.0.0");
    let other_key = feed_config(url, &TestKey::generate(), "1.0.0");
    for cfg in [not_newer, other_key] {
        let (st, _) = staged(dir.path(), &key, "99.0.0", BODY);
        let got = hold(st, &cfg);
        assert!(got.is_err(), "{got:?}");
        assert!(leftovers(dir.path()).is_empty());
    }
}

// Only the format is wrong: the signature, version and digest all hold.
#[test]
fn a_signed_update_of_another_format_is_not_held() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    for format in ["appimage", "app"] {
        let (st, cfg) = staged_as(format, dir.path(), &key, "99.0.0", BODY);
        let got = hold(st, &cfg);
        assert!(got.is_err(), "{format}: {got:?}");
        assert!(leftovers(dir.path()).is_empty(), "{format}");
    }
}

// A scanner may have the new file open; that says nothing against it, so it is kept.
#[cfg(unix)]
#[test]
fn a_new_file_that_cannot_be_read_just_now_is_still_held() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
    std::fs::set_permissions(st.path(), std::fs::Permissions::from_mode(0o000)).unwrap();
    hold(st, &cfg).unwrap();
    assert_eq!(leftovers(dir.path()), ["placemat-pending-99.0.0"]);
    assert!(folder(dir.path(), "99.0.0").join("artifact.exe").exists());
}

#[test]
fn a_copy_signed_by_an_untrusted_key_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let (st, foreign) = staged(dir.path(), &TestKey::generate(), "99.0.0", b"foreign");
    hold(st, &foreign).unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
    hold(st, &cfg).unwrap();
    let artifact = folder(dir.path(), "99.0.0").join("artifact.exe");
    assert_eq!(std::fs::read(artifact).unwrap(), BODY);
    assert_eq!(leftovers(dir.path()), ["placemat-pending-99.0.0"]);
}

#[cfg(unix)]
#[test]
fn a_copy_that_cannot_be_read_is_replaced() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
    hold(st, &cfg).unwrap();
    let manifest = folder(dir.path(), "99.0.0").join("latest.json");
    std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o000)).unwrap();
    let (st, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
    hold(st, &cfg).unwrap();
    assert!(std::fs::read(&manifest).is_ok());
    assert_eq!(leftovers(dir.path()), ["placemat-pending-99.0.0"]);
}

// Many rounds, because the windows only sometimes meet between the check and the rename.
#[test]
fn two_windows_holding_the_same_update_at_once_both_succeed() {
    let key = TestKey::generate();
    for round in 0..50 {
        let dir = tempfile::tempdir().unwrap();
        let (a, cfg) = staged(dir.path(), &key, "99.0.0", BODY);
        let (b, _) = staged(dir.path(), &key, "99.0.0", BODY);
        let start = std::sync::Barrier::new(2);
        let run = |st: Staged| {
            start.wait();
            hold(st, &cfg)
        };
        let (a, b) = std::thread::scope(|s| {
            let other = s.spawn(|| run(a));
            let mine = run(b);
            (other.join().unwrap(), mine)
        });
        assert!(a.is_ok() && b.is_ok(), "round {round}: {a:?} {b:?}");
        assert_eq!(
            leftovers(dir.path()),
            ["placemat-pending-99.0.0"],
            "round {round}"
        );
        let artifact = folder(dir.path(), "99.0.0").join("artifact.exe");
        assert_eq!(std::fs::read(artifact).unwrap(), BODY, "round {round}");
    }
}
