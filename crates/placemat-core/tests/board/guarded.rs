//! Saving only while the file still matches the stamp it was read with.

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use placemat_core::board::{
    Board, DiskCheck, LIMITS, SaveError, Saved, check, load, read_file_stamped, save,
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
