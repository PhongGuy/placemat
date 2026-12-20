//! Saving only while the file still matches the stamp it was read with.

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use placemat_core::board::{
    Board, DiskCheck, LIMITS, SaveError, Saved, check, load, read_file_stamped, save, save_bytes,
    save_if_unchanged, write,
};
use sha2::{Digest as _, Sha256};

use crate::util::{newer_board, rect};

/// One box at `x`. 0, 50 and 700 each write a different number of bytes; 0 and 1 the same.
fn board(x: i32) -> Board {
    let mut b = Board::new();
    b.insert(rect("a", x, 0)).unwrap();
    b
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into())
        .collect();
    v.sort();
    v
}

/// What the guard found, for a save it refused.
fn refused(r: Result<Saved, SaveError>) -> DiskCheck {
    match r {
        Err(SaveError::Changed(found)) => *found,
        other => panic!("not refused as changed: {other:?}"),
    }
}

#[test]
fn an_untouched_file_is_replaced_and_the_new_stamp_reads_same() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    save(&path, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    let saved = save_if_unchanged(&path, &board(50), &stamp).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(50)).unwrap()
    );
    let got = check(&path, &saved.disk).unwrap();
    assert!(
        matches!(got, DiskCheck::Same | DiskCheck::Touched(_)),
        "{got:?}"
    );
    assert_eq!(names(dir.path()), ["x.board"]);
}

#[test]
fn an_outside_write_is_refused_and_its_bytes_stay() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    save(&path, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    let outside = write(&board(700)).unwrap();
    fs::write(&path, &outside).unwrap();
    let found = refused(save_if_unchanged(&path, &board(50), &stamp));
    let DiskCheck::Changed(now) = found else {
        panic!("not changed");
    };
    assert_eq!(check(&path, &now).unwrap(), DiskCheck::Same);
    assert_eq!(fs::read_to_string(&path).unwrap(), outside);
    assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
}

#[test]
fn a_same_size_rewrite_with_its_mtime_restored_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    save(&path, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    let mtime = fs::metadata(&path).unwrap().modified().unwrap();
    let outside = write(&board(1)).unwrap();
    assert_eq!(outside.len(), write(&board(0)).unwrap().len());
    // Overwritten in place: the same inode and size, and then the same mtime.
    let mut f = fs::File::options().write(true).open(&path).unwrap();
    f.write_all(outside.as_bytes()).unwrap();
    f.set_modified(mtime).unwrap();
    drop(f);
    if cfg!(unix) {
        assert_eq!(
            check(&path, &stamp).unwrap(),
            DiskCheck::Same,
            "the metadata shortcut cannot see this change"
        );
    }
    let found = refused(save_if_unchanged(&path, &board(50), &stamp));
    assert!(matches!(found, DiskCheck::Changed(_)), "{found:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), outside);
    assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
}

#[test]
#[ignore = "measurement, run by hand: CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true heavy cargo test --release -p placemat-core --test board guarded::the_cost -- --ignored --nocapture"]
fn the_cost_of_rereading_a_board_at_the_size_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("limit.board");
    fs::write(&path, vec![b'a'; LIMITS.hard_bytes]).unwrap();
    let mut runs = Vec::new();
    for _ in 0..10 {
        let start = Instant::now();
        let bytes = fs::read(&path).unwrap();
        let read = start.elapsed();
        let digest = Sha256::digest(&bytes);
        runs.push((start.elapsed(), read, digest[0]));
    }
    runs.sort();
    let (total, read, _) = runs[runs.len() / 2];
    println!(
        "median of 10 at {} bytes: read {read:?}, read + SHA-256 {total:?}",
        LIMITS.hard_bytes
    );
}

#[test]
fn a_stale_stamp_is_refused_after_the_callers_own_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    save(&path, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    save_if_unchanged(&path, &board(50), &stamp).unwrap();
    let found = refused(save_if_unchanged(&path, &board(700), &stamp));
    assert!(matches!(found, DiskCheck::Changed(_)), "{found:?}");
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(50)).unwrap()
    );
}

#[test]
fn a_deleted_file_is_refused_and_not_recreated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    save(&path, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let found = refused(save_if_unchanged(&path, &board(50), &stamp));
    assert_eq!(found, DiskCheck::Missing);
    assert!(names(dir.path()).is_empty(), "nothing was created");
}

#[test]
fn a_touch_with_the_same_bytes_still_saves() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    save(&path, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    let f = fs::File::options().write(true).open(&path).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
        .unwrap();
    drop(f);
    save_if_unchanged(&path, &board(50), &stamp).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(50)).unwrap()
    );
}

#[test]
fn a_stamp_of_another_file_with_equal_bytes_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (one, two) = (dir.path().join("one.board"), dir.path().join("two.board"));
    save(&one, &board(0)).unwrap();
    save(&two, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&one).unwrap();
    let found = refused(save_if_unchanged(&two, &board(50), &stamp));
    assert!(matches!(found, DiskCheck::Changed(_)), "{found:?}");
    assert_eq!(fs::read_to_string(&two).unwrap(), write(&board(0)).unwrap());
}

#[test]
fn a_read_only_board_is_refused_before_any_file_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let newer = newer_board(&write(&board(0)).unwrap());
    fs::write(&path, &newer).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    let loaded = load(newer.as_bytes()).unwrap();
    let got = save_if_unchanged(&path, &loaded.board, &stamp);
    assert!(matches!(got, Err(SaveError::Write(_))), "{got:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), newer);
    assert_eq!(names(dir.path()), ["x.board"]);
}

#[cfg(unix)]
#[test]
fn a_retargeted_link_is_refused_and_neither_file_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let (one, two, link) = (
        dir.path().join("one.board"),
        dir.path().join("two.board"),
        dir.path().join("link.board"),
    );
    save(&one, &board(0)).unwrap();
    save(&two, &board(700)).unwrap();
    std::os::unix::fs::symlink(&one, &link).unwrap();
    let (_, stamp) = read_file_stamped(&link).unwrap();
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&two, &link).unwrap();
    let found = refused(save_if_unchanged(&link, &board(50), &stamp));
    assert!(matches!(found, DiskCheck::Changed(_)), "{found:?}");
    assert_eq!(fs::read_to_string(&one).unwrap(), write(&board(0)).unwrap());
    assert_eq!(
        fs::read_to_string(&two).unwrap(),
        write(&board(700)).unwrap()
    );
}

/// A stamp of a real board saved as `real.board` in `dir`, for a path that never held one.
fn stamp_of_another(dir: &Path) -> placemat_core::board::DiskStamp {
    save(&dir.join("real.board"), &board(0)).unwrap().disk
}

#[test]
fn a_directory_at_the_path_is_not_a_file_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let stamp = stamp_of_another(dir.path());
    let path = dir.path().join("x.board");
    fs::create_dir(&path).unwrap();
    let got = save_if_unchanged(&path, &board(50), &stamp);
    assert!(matches!(got, Err(SaveError::NotAFile)), "{got:?}");
    assert!(names(&path).is_empty(), "nothing went into the directory");
    assert_eq!(names(dir.path()), ["real.board", "x.board"]);
}

#[test]
fn a_missing_parent_folder_is_an_io_error_and_nothing_is_created() {
    let dir = tempfile::tempdir().unwrap();
    let stamp = stamp_of_another(dir.path());
    let got = save_if_unchanged(&dir.path().join("gone/x.board"), &board(50), &stamp);
    let Err(SaveError::Io(e)) = &got else {
        panic!("not an I/O error: {got:?}");
    };
    assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(names(dir.path()), ["real.board"]);
}

#[cfg(unix)]
#[test]
fn a_dangling_link_is_not_a_file_and_its_target_is_not_created() {
    let dir = tempfile::tempdir().unwrap();
    let stamp = stamp_of_another(dir.path());
    let link = dir.path().join("link.board");
    std::os::unix::fs::symlink(dir.path().join("nowhere.board"), &link).unwrap();
    let got = save_if_unchanged(&link, &board(50), &stamp);
    assert!(matches!(got, Err(SaveError::NotAFile)), "{got:?}");
    assert_eq!(names(dir.path()), ["link.board", "real.board"]);
}

#[cfg(unix)]
#[test]
fn a_fifo_at_the_path_is_not_a_file_and_the_save_does_not_block() {
    let dir = tempfile::tempdir().unwrap();
    let stamp = stamp_of_another(dir.path());
    let fifo = dir.path().join("pipe.board");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo failed");
    let got = save_if_unchanged(&fifo, &board(50), &stamp);
    assert!(matches!(got, Err(SaveError::NotAFile)), "{got:?}");
    assert_eq!(names(dir.path()), ["pipe.board", "real.board"]);
}

#[cfg(unix)]
#[test]
fn an_unreadable_file_is_an_io_error_and_its_bytes_stay() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    save(&path, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let got = save_if_unchanged(&path, &board(50), &stamp);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let Err(SaveError::Io(e)) = &got else {
        panic!("not an I/O error: {got:?}");
    };
    assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(0)).unwrap()
    );
    assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
}

#[cfg(unix)]
#[test]
fn a_save_through_a_link_replaces_its_target_and_keeps_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let (real, link) = (dir.path().join("real.board"), dir.path().join("link.board"));
    save(&real, &board(0)).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let (_, stamp) = read_file_stamped(&link).unwrap();
    save_if_unchanged(&link, &board(50), &stamp).unwrap();
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(fs::symlink_metadata(&real).unwrap().file_type().is_file());
    assert_eq!(
        fs::read_to_string(&real).unwrap(),
        write(&board(50)).unwrap()
    );
    assert_eq!(names(dir.path()), ["link.board", "real.board"]);
}

#[test]
fn a_file_grown_past_the_size_cap_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    // One byte past the cap is as far as the check reads, so one more byte leaves the bytes it
    // hashes the same and only the length tells the two files apart.
    let stamp = save_bytes(&path, &vec![b'a'; LIMITS.hard_bytes + 1])
        .unwrap()
        .disk;
    let mut f = fs::File::options().append(true).open(&path).unwrap();
    f.write_all(b"a").unwrap();
    drop(f);
    let found = refused(save_if_unchanged(&path, &board(50), &stamp));
    assert!(matches!(found, DiskCheck::Changed(_)), "{found:?}");
    let len = fs::metadata(&path).unwrap().len();
    assert_eq!(len, u64::try_from(LIMITS.hard_bytes).unwrap() + 2);
    assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
}

#[test]
fn a_file_exactly_at_the_size_cap_saves() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let stamp = save_bytes(&path, &vec![b'a'; LIMITS.hard_bytes])
        .unwrap()
        .disk;
    save_if_unchanged(&path, &board(50), &stamp).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(50)).unwrap()
    );
    assert_eq!(names(dir.path()), ["x.board"]);
}
