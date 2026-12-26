//! `Keeper::clear`, `retry` and `stuck`: letting go of a copy, and never of the one still needed.

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use placemat_core::board::{load, write};
use placemat_core::recovery::{Keeper, Origin, Status};

use crate::board_util::{limits_board, newer_board};
use crate::util::{board, copied, named, names, only_copy, until};

#[test]
fn clear_removes_the_copy_and_the_next_one_is_a_new_entry() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("one"), Origin::default());
    let first = only_copy(dir.path());
    keeper.clear();
    until("the entry goes", || names(dir.path()).is_empty());
    assert_eq!((keeper.status(), keeper.stuck()), (Status::Idle, None));
    copied(&keeper, board("two"), Origin::default());
    assert_ne!(only_copy(dir.path()), first);
}

#[test]
fn clear_and_retry_without_a_copy_touch_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let keeper = Keeper::new(Some(folder.clone()));
    keeper.clear();
    keeper.retry();
    assert_eq!((keeper.status(), keeper.stuck()), (Status::Idle, None));
    assert!(!folder.exists(), "made a folder for nothing");
}

#[test]
fn clear_during_a_copy_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    for _ in 0..5 {
        assert!(keeper.copy(limits_board(), Origin::default()), "refused");
        until("the write starts", || !names(dir.path()).is_empty());
        keeper.clear();
        until("the copy ends", || keeper.status() != Status::Working);
        until("the entry goes", || names(dir.path()).is_empty());
        assert_eq!(keeper.status(), Status::Idle);
    }
}

#[test]
fn clear_forgets_a_failure() {
    let keeper = Keeper::new(None);
    let status = copied(&keeper, board("one"), Origin::default());
    assert!(matches!(status, Status::Failed(_)), "{status:?}");
    keeper.clear();
    assert_eq!(keeper.status(), Status::Idle);
}

#[test]
fn a_failed_copy_keeps_the_last_good_one_and_the_next_success_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("one"), Origin::default());
    let before = fs::read(only_copy(dir.path())).unwrap();
    let newer = newer_board(&write(&board("two")).unwrap());
    let unwritable = load(newer.as_bytes()).unwrap().board;
    let status = copied(&keeper, unwritable, Origin::default());
    assert!(matches!(status, Status::Failed(_)), "{status:?}");
    assert_eq!(fs::read(only_copy(dir.path())).unwrap(), before);
    assert_eq!(
        copied(&keeper, board("two"), Origin::default()),
        Status::Idle
    );
}

// A copy beside no lock file would be offered to another window while this one still runs.
#[cfg(unix)]
#[test]
fn a_folder_deleted_meanwhile_is_made_again_with_a_lock() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let keeper = Keeper::new(Some(folder.clone()));
    copied(&keeper, board("one"), Origin::default());
    fs::remove_dir_all(&folder).unwrap();
    assert_eq!(
        copied(&keeper, board("two"), Origin::default()),
        Status::Idle
    );
    assert!(
        only_copy(&folder).with_extension("lock").is_file(),
        "no lock"
    );
}

/// Puts a folder in the place of the current copy, so its removal fails on every system.
fn block(dir: &tempfile::TempDir) -> PathBuf {
    let copy = only_copy(dir.path());
    fs::remove_file(&copy).unwrap();
    fs::create_dir(&copy).unwrap();
    copy
}

// The rule the whole feature stands on: only what was let go is ever removed.
#[test]
fn a_failed_removal_is_retried_alone_and_never_touches_the_current_entry() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("old"), named("old.board"));
    let old = block(&dir);
    keeper.clear();
    until("the removal fails", || keeper.stuck().is_some());
    let stuck = keeper.stuck().unwrap();
    assert_eq!(
        (stuck.name.as_deref(), &stuck.file),
        (Some("old.board"), &old)
    );
    assert!(!stuck.reason.is_empty());
    assert!(old.with_extension("lock").is_file(), "let go of its lock");

    let before = names(dir.path());
    copied(&keeper, board("new"), named("new.board"));
    let mut new = names(dir.path());
    new.retain(|n| !before.contains(n));
    let current = dir.path().join(&new[0]);
    for turn in 0..3 {
        keeper.retry();
        assert_eq!(
            copied(&keeper, board("new"), named("new.board")),
            Status::Idle
        );
        let text = fs::read(&current).unwrap();
        assert_eq!(load(&text).unwrap().board, board("new"), "turn {turn}");
        assert_eq!(keeper.stuck().as_ref(), Some(&stuck), "turn {turn}");
    }

    fs::remove_dir(&old).unwrap();
    keeper.retry();
    until("the old entry goes", || keeper.stuck().is_none());
    assert_eq!(names(dir.path()), new, "only the current entry is left");
}

/// Plays another window that finds `copy` without its lock file and takes the entry: gives the
/// lock file it made and holds.
fn take_over(copy: &Path) -> File {
    // Long enough for the new lock file to get another time than the old one.
    std::thread::sleep(std::time::Duration::from_millis(50));
    let path = copy.with_extension("lock");
    fs::remove_file(&path).unwrap();
    let lock = File::create_new(&path).unwrap();
    lock.try_lock().unwrap();
    lock
}

#[test]
fn a_copy_another_window_took_is_not_written_again() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("one"), Origin::default());
    let taken = only_copy(dir.path());
    let before = fs::read_to_string(&taken).unwrap();
    let _theirs = take_over(&taken);
    assert_eq!(
        copied(&keeper, board("two"), Origin::default()),
        Status::Idle
    );
    assert_eq!(fs::read_to_string(&taken).unwrap(), before, "wrote over it");
    assert_eq!(names(dir.path()).len(), 4, "no new entry");
}

#[test]
fn clear_leaves_a_copy_another_window_took() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("one"), Origin::default());
    let taken = only_copy(dir.path());
    let before = (names(dir.path()), fs::read_to_string(&taken).unwrap());
    let _theirs = take_over(&taken);
    keeper.clear();
    // Nothing tells when a clear is done, but the next copy runs after it.
    copied(&keeper, board("two"), Origin::default());
    keeper.clear();
    until("the new entry goes", || names(dir.path()).len() <= 2);
    assert_eq!(names(dir.path()), before.0);
    assert_eq!(fs::read_to_string(&taken).unwrap(), before.1);
    assert_eq!(keeper.stuck(), None);
}
