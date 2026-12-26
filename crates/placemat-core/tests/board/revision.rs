//! A board file's revision, read from the stamp already taken of it.

use std::fs;
use std::time::{Duration, SystemTime};

use placemat_core::board::{Board, DiskCheck, check, read_file_stamped, save, save_bytes};

use crate::util::rect;

fn board(x: i32) -> Board {
    let mut b = Board::new();
    b.insert(rect("a", x, 0)).unwrap();
    b
}

#[test]
fn the_revision_is_the_first_sixteen_hex_digits_of_the_sha256() {
    let dir = tempfile::tempdir().unwrap();
    // The published SHA-256 digests of the empty input and of "abc".
    let empty = save_bytes(&dir.path().join("empty"), b"").unwrap();
    assert_eq!(empty.disk.revision(), "e3b0c44298fc1c14");
    let abc = save_bytes(&dir.path().join("abc"), b"abc").unwrap();
    assert_eq!(abc.disk.revision(), "ba7816bf8f01cfea");
}

#[test]
fn the_full_hash_is_all_64_digits_and_starts_with_the_revision() {
    let dir = tempfile::tempdir().unwrap();
    let abc = save_bytes(&dir.path().join("abc"), b"abc").unwrap().disk;
    let sha256 = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(abc.sha256(), sha256);
    assert!(sha256.starts_with(&abc.revision()));
}

#[test]
fn a_read_and_a_save_of_the_same_bytes_agree_and_other_bytes_differ() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let saved = save(&path, &board(0)).unwrap();
    let (_, read) = read_file_stamped(&path).unwrap();
    assert_eq!(read.revision(), saved.disk.revision());
    let next = save(&path, &board(50)).unwrap();
    assert_ne!(next.disk.revision(), saved.disk.revision());
}

#[test]
fn a_touch_keeps_the_revision() {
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
    assert_eq!(new.revision(), saved.disk.revision());
}
