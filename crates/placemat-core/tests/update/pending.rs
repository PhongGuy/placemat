//! Pending updates: held on disk with their proof, chosen from, and swept.

use crate::support::{Reply, Server, TARGET, TestKey, feed_config, leftovers, publish, sha256_hex};
use placemat_core::update::{
    Claim, Staged, UpdateConfig, candidates, check, discard_staged, download, has_pending, hold,
    sweep_pending,
};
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

fn versions(found: &[Staged]) -> Vec<&str> {
    found.iter().map(Staged::version).collect()
}

#[test]
fn the_newest_verified_update_comes_first() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (a, cfg) = staged(dir.path(), &key, "2.0.0", b"two");
    hold(a, &cfg).unwrap();
    let (b, _) = staged(dir.path(), &key, "10.0.0", b"ten");
    hold(b, &cfg).unwrap();
    let (own, _) = staged(dir.path(), &key, "3.0.0", b"three");
    let found = candidates(Some(own), dir.path(), &cfg);
    assert_eq!(versions(&found), ["10.0.0", "3.0.0", "2.0.0"]);
}

#[test]
fn a_windows_own_update_wins_a_tie() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (a, cfg) = staged(dir.path(), &key, "2.0.0", BODY);
    hold(a, &cfg).unwrap();
    let (own, _) = staged(dir.path(), &key, "2.0.0", BODY);
    let path = own.path().to_path_buf();
    assert_eq!(candidates(Some(own), dir.path(), &cfg)[0].path(), path);
}

#[test]
fn a_folder_that_fails_a_check_neither_wins_nor_stays() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (good, cfg) = staged(dir.path(), &key, "2.0.0", BODY);
    hold(good, &cfg).unwrap();
    // Signed by a key this build does not trust.
    let (foreign, foreign_cfg) = staged(dir.path(), &TestKey::generate(), "9.0.0", BODY);
    hold(foreign, &foreign_cfg).unwrap();
    // A name alone.
    std::fs::create_dir(folder(dir.path(), "99.0.0")).unwrap();
    // A good 2.0.0 under a newer name counts as what its manifest says.
    let from = folder(dir.path(), "2.0.0");
    let to = folder(dir.path(), "50.0.0");
    std::fs::create_dir(&to).unwrap();
    for file in ["artifact.exe", "latest.json", "latest.json.sig"] {
        std::fs::copy(from.join(file), to.join(file)).unwrap();
    }
    // Another artifact under a good manifest.
    let (swapped, _) = staged(dir.path(), &key, "8.0.0", BODY);
    hold(swapped, &cfg).unwrap();
    std::fs::write(
        folder(dir.path(), "8.0.0").join("artifact.exe"),
        b"a sEtup program",
    )
    .unwrap();

    assert!(has_pending(dir.path()));
    let found = candidates(None, dir.path(), &cfg);
    assert_eq!(versions(&found), ["2.0.0", "2.0.0"]);
    assert_eq!(
        leftovers(dir.path()),
        ["placemat-pending-2.0.0", "placemat-pending-50.0.0"]
    );
}

#[test]
fn a_release_that_is_not_newer_is_never_a_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "2.0.0", BODY);
    hold(st, &cfg).unwrap();
    let now = feed_config("http://127.0.0.1:1/latest.json", &key, "2.0.0");
    assert!(candidates(None, dir.path(), &now).is_empty());
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn a_launch_removes_what_is_installed_and_what_a_gone_process_left() {
    let dir = tempfile::tempdir().unwrap();
    let live = Claim::new(dir.path()).unwrap();
    let of_live = format!("placemat-pending-tmp-{}", live.nonce());
    for name in [
        "placemat-pending-1.0.0",
        "placemat-pending-2.0.0",
        "placemat-pending-2.0.1",
        "placemat-pending-tmp-0123456789abcdef",
        of_live.as_str(),
        "placemat-pending-notes",
        "placemat-pending-",
    ] {
        std::fs::create_dir(dir.path().join(name)).unwrap();
        std::fs::write(dir.path().join(name).join("artifact.exe"), b"x").unwrap();
    }
    sweep_pending(dir.path(), "2.0.0");
    let mut want = vec![
        "placemat-pending-",
        "placemat-pending-2.0.1",
        "placemat-pending-notes",
        of_live.as_str(),
    ];
    want.sort_unstable();
    assert_eq!(leftovers(dir.path()), want);
}

#[test]
fn another_process_half_written_folder_is_neither_a_candidate_nor_removed() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let cfg = feed_config("http://127.0.0.1:1/latest.json", &key, "1.0.0");
    let half = dir.path().join("placemat-pending-tmp-0123456789abcdef");
    std::fs::create_dir(&half).unwrap();
    assert!(!has_pending(dir.path()));
    assert!(candidates(None, dir.path(), &cfg).is_empty());
    assert!(half.exists());
}

#[test]
fn a_discarded_update_leaves_no_folder() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "2.0.0", BODY);
    hold(st, &cfg).unwrap();
    let (own, _) = staged(dir.path(), &key, "3.0.0", BODY);
    for one in candidates(Some(own), dir.path(), &cfg) {
        discard_staged(one);
    }
    assert!(leftovers(dir.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn a_pending_file_that_is_a_link_is_refused() {
    for name in ["artifact.exe", "latest.json", "latest.json.sig"] {
        let dir = tempfile::tempdir().unwrap();
        let key = TestKey::generate();
        let (st, cfg) = staged(dir.path(), &key, "2.0.0", BODY);
        hold(st, &cfg).unwrap();
        let file = folder(dir.path(), "2.0.0").join(name);
        let elsewhere = dir.path().join("elsewhere");
        std::fs::rename(&file, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        assert!(candidates(None, dir.path(), &cfg).is_empty(), "{name}");
        assert!(elsewhere.exists(), "{name}");
    }
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_now_is_skipped_and_kept() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "2.0.0", BODY);
    hold(st, &cfg).unwrap();
    let file = folder(dir.path(), "2.0.0").join("latest.json");
    let mode = |m| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    assert!(candidates(None, dir.path(), &cfg).is_empty());
    mode(0o600);
    assert_eq!(versions(&candidates(None, dir.path(), &cfg)), ["2.0.0"]);
}

#[cfg(unix)]
#[test]
fn neither_choosing_nor_sweeping_follows_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(outside.path(), &key, "2.0.0", BODY);
    hold(st, &cfg).unwrap();
    let real = folder(outside.path(), "2.0.0");
    std::os::unix::fs::symlink(&real, folder(dir.path(), "2.0.0")).unwrap();
    std::os::unix::fs::symlink(&real, folder(dir.path(), "1.0.0")).unwrap();
    sweep_pending(dir.path(), "1.0.0");
    assert!(candidates(None, dir.path(), &cfg).is_empty());
    assert!(real.join("artifact.exe").exists());
}

// A crash can leave a temporary name behind as a folder, a file or a link.
#[cfg(unix)]
#[test]
fn a_launch_removes_a_temporary_file_or_link_but_not_what_the_link_names() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("artifact.exe"), b"keep").unwrap();
    let file = dir.path().join("placemat-pending-tmp-0123456789abcdef");
    let link = dir.path().join("placemat-pending-tmp-fedcba9876543210");
    std::fs::write(&file, b"x").unwrap();
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    sweep_pending(dir.path(), "2.0.0");
    assert!(leftovers(dir.path()).is_empty());
    let kept = std::fs::read(outside.path().join("artifact.exe")).unwrap();
    assert_eq!(kept, b"keep");
}

#[test]
fn a_launch_leaves_names_that_only_look_temporary_and_versions_it_cannot_compare() {
    let dir = tempfile::tempdir().unwrap();
    let names = [
        "placemat-pending-1.0.0",
        "placemat-pending-tmp-0123456789ABCDEF",
        "placemat-pending-tmp-0123456789abcde",
        "placemat-pending-tmp-0123456789abcdef0",
    ];
    for name in names {
        std::fs::create_dir(dir.path().join(name)).unwrap();
    }
    sweep_pending(dir.path(), "not a version");
    assert_eq!(leftovers(dir.path()), names);
}

// Build metadata carries no precedence, so these two are the same release.
#[test]
fn a_windows_own_update_wins_over_another_build_of_the_same_release() {
    let dir = tempfile::tempdir().unwrap();
    let key = TestKey::generate();
    let (st, cfg) = staged(dir.path(), &key, "2.0.0+b", BODY);
    hold(st, &cfg).unwrap();
    let (own, _) = staged(dir.path(), &key, "2.0.0", BODY);
    let found = candidates(Some(own), dir.path(), &cfg);
    assert_eq!(versions(&found), ["2.0.0", "2.0.0+b"]);
}

// A crash leaves the lock file behind, but nothing holds its lock.
#[test]
fn a_launch_removes_a_temporary_folder_beside_an_unlocked_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    let claim = Claim::new(dir.path()).unwrap();
    let nonce = claim.nonce().to_owned();
    drop(claim);
    let lock = dir.path().join(format!("placemat-update-{nonce}.lock"));
    assert!(lock.exists());
    std::fs::create_dir(dir.path().join(format!("placemat-pending-tmp-{nonce}"))).unwrap();
    sweep_pending(dir.path(), "2.0.0");
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn a_discarded_file_of_another_name_goes_alone_whatever_its_folder_is_called() {
    let dir = tempfile::tempdir().unwrap();
    let staging = folder(dir.path(), "2.0.0");
    std::fs::create_dir(&staging).unwrap();
    std::fs::write(staging.join("other"), b"keep").unwrap();
    let (st, _) = staged(&staging, &TestKey::generate(), "3.0.0", BODY);
    discard_staged(st);
    assert_eq!(leftovers(&staging), ["other"]);
}
