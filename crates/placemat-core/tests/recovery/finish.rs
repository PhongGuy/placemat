//! `Keeper::finish`: the last copy at quit, in order and within its time.

use std::fs;
use std::time::{Duration, Instant};

use placemat_core::board::load;
use placemat_core::recovery::{Keeper, Origin, Status};

use crate::board_util::limits_board;
use crate::util::{board, copied, names, only_copy, until};

const LONG: Duration = Duration::from_secs(20);

#[test]
fn finish_writes_the_last_board_after_a_running_copy() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    assert!(keeper.copy(limits_board(), Origin::default()), "refused");
    let last = Some((board("last"), Origin::default()));
    assert_eq!(keeper.finish(last, LONG), Status::Idle);
    let text = fs::read(only_copy(dir.path())).unwrap();
    assert_eq!(load(&text).unwrap().board, board("last"));
}

#[test]
fn finish_without_a_board_waits_for_the_removal() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("one"), Origin::default());
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

#[test]
fn finish_tries_a_failed_removal_again() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("one"), Origin::default());
    let copy = only_copy(dir.path());
    fs::remove_file(&copy).unwrap();
    fs::create_dir(&copy).unwrap();
    keeper.clear();
    until("the removal fails", || keeper.stuck().is_some());
    fs::remove_dir(&copy).unwrap();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(keeper.stuck(), None);
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

#[test]
fn finish_on_an_unused_keeper_returns_at_once_and_touches_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let start = Instant::now();
    let keeper = Keeper::new(Some(folder.clone()));
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert!(start.elapsed() < LONG / 2, "waited for nothing");
    assert!(!folder.exists(), "made a folder for nothing");
}

#[test]
fn finish_tells_why_the_last_copy_failed() {
    let last = Some((board("one"), Origin::default()));
    let status = Keeper::new(None).finish(last, LONG);
    assert!(matches!(status, Status::Failed(_)), "{status:?}");
}

// The fullest board stands in for a slow disk: it cannot be written in no time at all.
#[test]
fn finish_gives_up_after_its_wait_and_the_copy_still_lands() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    let full = limits_board();
    let last = Some((full.clone(), Origin::default()));
    assert_eq!(keeper.finish(last, Duration::ZERO), Status::Working);
    until("the copy ends", || keeper.status() != Status::Working);
    let text = fs::read(only_copy(dir.path())).unwrap();
    assert_eq!(load(&text).unwrap().board, full);
}
