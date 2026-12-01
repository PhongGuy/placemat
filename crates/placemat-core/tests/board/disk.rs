//! Telling an outside change from the app's own save.

use std::fs;
use std::time::{Duration, SystemTime};

use placemat_core::board::{Board, DiskCheck, check, save};

use crate::util::rect;

fn board(x: i32) -> Board {
    let mut b = Board::new();
    b.insert(rect("a", x, 0)).unwrap();
    b
}

#[test]
fn the_apps_own_save_reads_as_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let saved = save(&path, &board(0)).unwrap();
    let got = check(&path, &saved.disk).unwrap();
    if cfg!(windows) {
        assert!(
            matches!(got, DiskCheck::Same | DiskCheck::Touched(_)),
            "{got:?}"
        );
    } else {
        assert_eq!(got, DiskCheck::Same);
    }
}

#[test]
fn a_touch_with_the_same_bytes_is_touched_and_adopting_it_reads_same() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let saved = save(&path, &board(0)).unwrap();
    let f = fs::File::options().write(true).open(&path).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
        .unwrap();
    drop(f);
    let DiskCheck::Touched(new) = check(&path, &saved.disk).unwrap() else {
        panic!("not touched");
    };
    assert_eq!(check(&path, &new).unwrap(), DiskCheck::Same);
}

#[test]
fn another_writers_rename_is_changed_and_carries_the_new_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let saved = save(&path, &board(0)).unwrap();
    let other = dir.path().join("other");
    fs::write(&other, placemat_core::board::write(&board(50)).unwrap()).unwrap();
    fs::rename(&other, &path).unwrap();
    let DiskCheck::Changed(new) = check(&path, &saved.disk).unwrap() else {
        panic!("not changed");
    };
    assert_ne!(new, saved.disk);
    assert_eq!(check(&path, &new).unwrap(), DiskCheck::Same);
}

#[test]
fn a_deleted_file_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let saved = save(&path, &board(0)).unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!(check(&path, &saved.disk).unwrap(), DiskCheck::Missing);
}

#[cfg(unix)]
#[test]
fn a_retargeted_link_is_changed_with_the_new_target() {
    let dir = tempfile::tempdir().unwrap();
    let (one, two, link) = (
        dir.path().join("one.board"),
        dir.path().join("two.board"),
        dir.path().join("link.board"),
    );
    let saved = save(&one, &board(0)).unwrap();
    save(&two, &board(50)).unwrap();
    std::os::unix::fs::symlink(&one, &link).unwrap();
    assert_eq!(check(&link, &saved.disk).unwrap(), DiskCheck::Same);
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&two, &link).unwrap();
    let DiskCheck::Changed(new) = check(&link, &saved.disk).unwrap() else {
        panic!("not changed");
    };
    assert_eq!(new.target(), fs::canonicalize(&two).unwrap());
}
