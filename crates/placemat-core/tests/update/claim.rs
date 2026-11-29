//! `Claim` and `sweep_staged`: owner-tagged names, the lock that keeps a live copy's files,
//! and the sweep of what a gone copy left.

use placemat_core::update::{Claim, sweep_staged};
use std::fs::{File, TryLockError};
use std::path::Path;
use std::time::{Duration, SystemTime};

/// Every name in `dir`, lock files included, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn lock_name(claim: &Claim) -> String {
    format!("placemat-update-{}.lock", claim.nonce())
}

fn data_names(nonce: &str) -> [String; 2] {
    let staged = format!("placemat-update-{nonce}-99.0.0.AppImage");
    [staged.clone(), format!("{staged}.part")]
}

fn write_all(dir: &Path, names: &[String]) {
    for name in names {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
}

/// Sweeps `dir` until it holds exactly `want`, failing after 10 s. A gone claim's entries go
/// once no process holds its lock; a briefly inherited lock (a child between fork and exec)
/// may delay that removal but must not prevent it.
fn sweep_until_gone(dir: &Path, want: &[String]) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while names(dir) != want && std::time::Instant::now() < deadline {
        sweep_staged(dir);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(names(dir), want, "a gone claim's entries stayed");
}

fn age(path: &Path, by: Duration) {
    let f = File::options().write(true).open(path).unwrap();
    f.set_modified(SystemTime::now() - by).unwrap();
}

#[test]
fn claim_holds_its_lock_until_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let claim = Claim::new(dir.path()).unwrap();
    assert_eq!(claim.dir(), dir.path());
    assert_eq!(claim.nonce().len(), 16, "{}", claim.nonce());
    assert!(
        claim
            .nonce()
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "{}",
        claim.nonce()
    );
    let lock = dir.path().join(lock_name(&claim));
    assert_eq!(names(dir.path()), [lock_name(&claim)]);
    let other = File::open(&lock).unwrap();
    assert!(
        matches!(other.try_lock(), Err(TryLockError::WouldBlock)),
        "a second handle took a live claim's lock"
    );
    drop(claim);
    // A concurrent test's spawned child may briefly hold an inherited copy, so allow it to exec.
    // Lock once and keep the result: Windows locks do not stack, so a second try_lock on this
    // same handle would block on the lock it already holds.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut released = other.try_lock().is_ok();
    while !released && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        released = other.try_lock().is_ok();
    }
    assert!(released, "the lock outlived its claim");
}

#[test]
fn claims_in_one_dir_get_distinct_nonces() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (
        Claim::new(dir.path()).unwrap(),
        Claim::new(dir.path()).unwrap(),
    );
    assert_ne!(a.nonce(), b.nonce());
    assert_eq!(names(dir.path()).len(), 2, "{:?}", names(dir.path()));
}

#[test]
fn claim_refuses_a_missing_dir() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Claim::new(&dir.path().join("missing")).is_err());
}

#[test]
fn sweep_keeps_a_live_claims_files() {
    let dir = tempfile::tempdir().unwrap();
    let claim = Claim::new(dir.path()).unwrap();
    let data = data_names(claim.nonce());
    write_all(dir.path(), &data);
    sweep_staged(dir.path());
    let mut want = vec![lock_name(&claim), data[0].clone(), data[1].clone()];
    want.sort();
    assert_eq!(names(dir.path()), want);
}

#[test]
fn sweep_keeps_a_live_claim_however_old() {
    let dir = tempfile::tempdir().unwrap();
    let claim = Claim::new(dir.path()).unwrap();
    let data = data_names(claim.nonce());
    write_all(dir.path(), &data);
    age(
        &dir.path().join(lock_name(&claim)),
        Duration::from_secs(3600),
    );
    sweep_staged(dir.path());
    assert_eq!(names(dir.path()).len(), 3, "{:?}", names(dir.path()));
}

#[test]
fn sweep_removes_a_gone_claims_files_but_keeps_its_fresh_lock() {
    let dir = tempfile::tempdir().unwrap();
    let claim = Claim::new(dir.path()).unwrap();
    write_all(dir.path(), &data_names(claim.nonce()));
    let lock = lock_name(&claim);
    drop(claim);
    sweep_until_gone(dir.path(), &[lock]);
}

#[test]
fn sweep_removes_a_gone_claims_files_once_a_transient_holder_lets_go() {
    let dir = tempfile::tempdir().unwrap();
    let claim = Claim::new(dir.path()).unwrap();
    write_all(dir.path(), &data_names(claim.nonce()));
    let lock = lock_name(&claim);
    drop(claim);
    // Stand in for a spawned child that inherited the lock and lets go at its exec.
    let holder = File::open(dir.path().join(&lock)).unwrap();
    holder.lock().unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(holder);
    });
    sweep_until_gone(dir.path(), &[lock]);
}

#[test]
fn sweep_removes_an_aged_unlocked_lock() {
    let dir = tempfile::tempdir().unwrap();
    let claim = Claim::new(dir.path()).unwrap();
    let lock = dir.path().join(lock_name(&claim));
    drop(claim);
    age(&lock, Duration::from_secs(120));
    sweep_until_gone(dir.path(), &[]);
}

#[test]
fn sweep_removes_owned_names_with_no_lock_file_and_unparseable_names() {
    let dir = tempfile::tempdir().unwrap();
    let mut all = data_names("0123456789abcdef").to_vec();
    all.extend([
        "placemat-update-0123456789ABCDEF-99.0.0.AppImage".to_owned(),
        "placemat-update-0123-99.0.0.AppImage".to_owned(),
        "placemat-update-99.0.0-setup.exe".to_owned(),
    ]);
    write_all(dir.path(), &all);
    sweep_staged(dir.path());
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

#[cfg(unix)]
#[test]
fn sweep_removes_only_staged_files_and_links() {
    let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let kept = outside.path().join("kept");
    std::fs::write(&kept, b"keep").unwrap();
    for name in [
        "placemat-update-98.0.0.AppImage",
        "placemat-update-98.0.0.AppImage.part",
        "Placemat.AppImage",
        "notes.txt",
    ] {
        std::fs::write(dir.path().join(name), b"x").unwrap();
    }
    std::os::unix::fs::symlink(&kept, dir.path().join("placemat-update-link")).unwrap();
    std::fs::create_dir(dir.path().join("placemat-update-dir")).unwrap();
    sweep_staged(dir.path());
    assert_eq!(
        names(dir.path()),
        ["Placemat.AppImage", "notes.txt", "placemat-update-dir"]
    );
    assert_eq!(std::fs::read(&kept).unwrap(), b"keep");
}

/// A data file under a nonce with no claim, for planting odd things at its lock path.
fn orphan(dir: &Path) -> (String, std::path::PathBuf) {
    let nonce = "0123456789abcdef";
    write_all(dir, &data_names(nonce)[..1]);
    (
        data_names(nonce)[0].clone(),
        dir.join(format!("placemat-update-{nonce}.lock")),
    )
}

#[test]
fn sweep_keeps_data_whose_lock_path_is_a_directory() {
    let dir = tempfile::tempdir().unwrap();
    let (data, lock) = orphan(dir.path());
    std::fs::create_dir(&lock).unwrap();
    sweep_staged(dir.path());
    assert!(dir.path().join(data).exists(), "{:?}", names(dir.path()));
}

#[cfg(unix)]
#[test]
fn sweep_returns_and_keeps_data_whose_lock_path_is_a_fifo() {
    let dir = tempfile::tempdir().unwrap();
    let (data, lock) = orphan(dir.path());
    let made = std::process::Command::new("mkfifo")
        .arg(&lock)
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo failed");
    let (tx, rx) = std::sync::mpsc::channel();
    let swept = dir.path().to_path_buf();
    std::thread::spawn(move || {
        sweep_staged(&swept);
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("sweep blocked on a FIFO lock path"));
    assert!(dir.path().join(data).exists(), "{:?}", names(dir.path()));
}

#[cfg(unix)]
#[test]
fn sweep_keeps_data_whose_lock_path_is_a_symlink() {
    let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (data, lock) = orphan(dir.path());
    let target = outside.path().join("unlocked");
    std::fs::write(&target, b"keep").unwrap();
    std::os::unix::fs::symlink(&target, &lock).unwrap();
    sweep_staged(dir.path());
    assert!(dir.path().join(data).exists(), "{:?}", names(dir.path()));
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
}

#[cfg(unix)]
#[test]
fn sweep_keeps_an_aged_lock_named_symlink() {
    let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let target = outside.path().join("unlocked");
    std::fs::write(&target, b"keep").unwrap();
    let link = dir.path().join("placemat-update-0123456789abcdef.lock");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    // The sweep ages a link by its own mtime, which std cannot set; touch -h can.
    let touched = std::process::Command::new("touch")
        .args(["-h", "-t", "202001010000"])
        .arg(&link)
        .status()
        .unwrap();
    assert!(touched.success(), "touch -h failed");
    let link_age = std::fs::symlink_metadata(&link)
        .unwrap()
        .modified()
        .unwrap();
    assert!(SystemTime::now().duration_since(link_age).unwrap() > Duration::from_secs(3600));
    sweep_staged(dir.path());
    assert!(link.symlink_metadata().is_ok(), "{:?}", names(dir.path()));
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
}

/// A macOS copy's work directory under `nonce`, with nested content, as `bundle` stages it.
fn work_dir(dir: &Path, nonce: &str) -> std::path::PathBuf {
    let work = dir.join(format!(".placemat-update-{nonce}-99.0.0"));
    let inner = work.join("Placemat.app/Contents/MacOS");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(inner.join("placemat"), b"x").unwrap();
    work
}

#[test]
fn sweep_removes_a_gone_claims_work_dir() {
    let dir = tempfile::tempdir().unwrap();
    let claim = Claim::new(dir.path()).unwrap();
    let work = work_dir(dir.path(), claim.nonce());
    // A read-only directory inside must not stop the removal. Only Unix can seal one here, so
    // elsewhere the plain removal is the whole test.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let sealed = work.join("Placemat.app/Contents");
        std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o555)).unwrap();
    }
    #[cfg(not(unix))]
    drop(work);
    let lock = lock_name(&claim);
    drop(claim);
    sweep_until_gone(dir.path(), &[lock]);
}

#[test]
fn sweep_removes_a_work_dir_with_no_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    work_dir(dir.path(), "0123456789abcdef");
    sweep_staged(dir.path());
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

#[test]
fn sweep_keeps_a_live_claims_work_dir() {
    let dir = tempfile::tempdir().unwrap();
    let claim = Claim::new(dir.path()).unwrap();
    let work = work_dir(dir.path(), claim.nonce());
    sweep_staged(dir.path());
    assert!(work.join("Placemat.app/Contents/MacOS/placemat").exists());
}

#[test]
fn sweep_keeps_an_aside_copy_of_a_gone_claim() {
    let dir = tempfile::tempdir().unwrap();
    let claim = Claim::new(dir.path()).unwrap();
    let aside = dir
        .path()
        .join(format!(".placemat-old-{}-99.0.0.app", claim.nonce()));
    std::fs::create_dir_all(aside.join("Contents")).unwrap();
    std::fs::write(aside.join("Contents/Info.plist"), b"keep").unwrap();
    // A data file that does go proves the sweep acted on this claim rather than kept it all.
    write_all(dir.path(), &data_names(claim.nonce())[..1]);
    let mut left = vec![
        lock_name(&claim),
        aside.file_name().unwrap().to_str().unwrap().to_owned(),
    ];
    left.sort();
    drop(claim);
    sweep_until_gone(dir.path(), &left);
    sweep_staged(dir.path());
    assert_eq!(
        std::fs::read(aside.join("Contents/Info.plist")).unwrap(),
        b"keep"
    );
}

#[cfg(unix)]
#[test]
fn sweep_keeps_a_work_dir_named_symlink_and_its_target() {
    let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(outside.path().join("kept"), b"keep").unwrap();
    let link = dir.path().join(".placemat-update-0123456789abcdef-99.0.0");
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    sweep_staged(dir.path());
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(std::fs::read(outside.path().join("kept")).unwrap(), b"keep");
}

#[test]
fn sweep_keeps_dot_names_that_are_not_work_dirs() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        ".placemat-update-notanonce-1.0",
        ".placemat-updates",
        ".other",
        ".placemat-update-0123456789abcdef.lock",
    ] {
        std::fs::create_dir(dir.path().join(name)).unwrap();
    }
    std::fs::write(
        dir.path()
            .join(".placemat-update-0123456789abcdef-99.0.0.zip"),
        b"x",
    )
    .unwrap();
    sweep_staged(dir.path());
    assert_eq!(
        names(dir.path()),
        [
            ".other",
            ".placemat-update-0123456789abcdef-99.0.0.zip",
            ".placemat-update-0123456789abcdef.lock",
            ".placemat-update-notanonce-1.0",
            ".placemat-updates",
        ]
    );
}

#[cfg(unix)]
#[test]
fn sweep_keeps_a_work_dir_whose_lock_path_is_a_fifo() {
    let dir = tempfile::tempdir().unwrap();
    let work = work_dir(dir.path(), "0123456789abcdef");
    let lock = dir.path().join("placemat-update-0123456789abcdef.lock");
    let made = std::process::Command::new("mkfifo")
        .arg(&lock)
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo failed");
    let (tx, rx) = std::sync::mpsc::channel();
    let swept = dir.path().to_path_buf();
    std::thread::spawn(move || {
        sweep_staged(&swept);
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("sweep blocked on a FIFO lock path"));
    assert!(work.exists(), "{:?}", names(dir.path()));
}

#[cfg(unix)]
#[test]
fn sweep_keeps_a_work_dir_whose_lock_path_is_a_symlink() {
    let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let work = work_dir(dir.path(), "0123456789abcdef");
    let target = outside.path().join("unlocked");
    std::fs::write(&target, b"keep").unwrap();
    let lock = dir.path().join("placemat-update-0123456789abcdef.lock");
    std::os::unix::fs::symlink(&target, &lock).unwrap();
    sweep_staged(dir.path());
    assert!(work.exists(), "{:?}", names(dir.path()));
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
}
