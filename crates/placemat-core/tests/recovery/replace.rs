//! `Keeper::replace`, and what a failed copy holds back: at no moment is the shown board's work in
//! no file.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use placemat_core::board::{Board, load, write};
use placemat_core::recovery::{Keeper, Origin, Status};

use crate::board_util::{limits_board, newer_board};
use crate::util::{board, copied, free, named, names, only_copy, until};

const LONG: Duration = Duration::from_secs(20);

/// A board that this build shows but cannot write, so every copy of it fails.
fn unwritable() -> Board {
    let newer = newer_board(&write(&board("newer")).unwrap());
    load(newer.as_bytes()).unwrap().board
}

/// A keeper whose copy of `old` was let go of and could not be removed, as a folder has taken its
/// place. Returns the copy's path and what was in it.
fn stuck(dir: &tempfile::TempDir) -> (Keeper, PathBuf, Vec<u8>) {
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("old"), named("old.board"));
    let old = only_copy(dir.path());
    let text = fs::read(&old).unwrap();
    fs::remove_file(&old).unwrap();
    fs::create_dir(&old).unwrap();
    keeper.clear();
    let ended = keeper.finish(None, LONG);
    assert_eq!(ended, Status::Idle, "the clear did not end");
    assert!(keeper.stuck().is_some(), "removed all the same");
    (keeper, old, text)
}

#[test]
fn replace_writes_over_the_current_entry() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("one"), Origin::default());
    let entry = only_copy(dir.path());
    keeper.replace(board("two"), Origin::default());
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(only_copy(dir.path()), entry, "another entry");
    let text = fs::read(&entry).unwrap();
    assert_eq!(load(&text).unwrap().board, board("two"));
    assert!(free(dir.path()).is_empty(), "let go of its lock");
}

#[test]
fn replace_withdraws_a_running_copy() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    assert!(keeper.copy(limits_board(), Origin::default()), "refused");
    until("the write starts", || !names(dir.path()).is_empty());
    keeper.replace(board("last"), Origin::default());
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    let text = fs::read(only_copy(dir.path())).unwrap();
    // Not compared with `assert_eq`, which would print the fullest board.
    let left = load(&text).unwrap().board;
    assert!(left == board("last"), "the withdrawn board is left");
}

#[test]
fn a_replace_that_fails_leaves_the_current_entry() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("one"), Origin::default());
    let before = fs::read(only_copy(dir.path())).unwrap();
    keeper.replace(unwritable(), Origin::default());
    let status = keeper.finish(None, LONG);
    assert!(matches!(status, Status::Failed(_)), "{status:?}");
    assert_eq!(fs::read(only_copy(dir.path())).unwrap(), before);
    assert!(free(dir.path()).is_empty(), "let go of its lock");
}

// The waiting entry may be the file the shown board was just read from.
#[test]
fn a_failed_copy_holds_back_removals_until_one_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let (keeper, old, text) = stuck(&dir);
    let status = copied(&keeper, unwritable(), Origin::default());
    assert!(matches!(status, Status::Failed(_)), "{status:?}");
    fs::remove_dir(&old).unwrap();
    fs::write(&old, &text).unwrap();
    keeper.retry();
    // A quit whose own copy fails removes nothing either.
    for last in [None, Some((unwritable(), Origin::default()))] {
        let status = keeper.finish(last, LONG);
        assert!(matches!(status, Status::Failed(_)), "{status:?}");
        assert!(old.is_file(), "the only trace of the work is gone");
        assert_eq!(fs::read(&old).unwrap(), text);
        assert!(free(dir.path()).is_empty(), "let go of its lock");
    }

    let new = copied(&keeper, board("new"), Origin::default());
    assert_eq!(new, Status::Idle);
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(keeper.stuck(), None);
    let left = fs::read(only_copy(dir.path())).unwrap();
    assert_eq!(load(&left).unwrap().board, board("new"));
}

#[test]
fn clear_after_a_failed_copy_removes_everything() {
    let dir = tempfile::tempdir().unwrap();
    let (keeper, old, text) = stuck(&dir);
    copied(&keeper, board("one"), Origin::default());
    let status = copied(&keeper, unwritable(), Origin::default());
    assert!(matches!(status, Status::Failed(_)), "{status:?}");
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(only_copy(dir.path()), old, "the current entry stayed");
    // The clear ended the hold for the later tries too, not only for its own.
    fs::remove_dir(&old).unwrap();
    fs::write(&old, &text).unwrap();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}
