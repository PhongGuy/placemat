//! `Keeper::adopt`, and the rule that only what was let go is ever removed.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use placemat_core::board::{load, write};
use placemat_core::recovery::{Keeper, Origin, Status, scan};

use crate::board_util::newer_board;
use crate::util::{
    NONCE, board, copied, copy_text, found, leave_temp, named, names, only_copy, until,
};
#[cfg(unix)]
use crate::util::{age, with_mode};

const LONG: Duration = Duration::from_secs(20);

/// Puts an entry of an earlier run in `folder` and gives the path of its copy.
fn earlier(folder: &Path) -> PathBuf {
    let copy = folder.join(format!("{NONCE}.board"));
    fs::write(
        &copy,
        copy_text(&write(&board("earlier")).unwrap(), "e.board", 1),
    )
    .unwrap();
    copy
}

fn label_of(copy: &Path, label: &str) -> bool {
    load(&fs::read(copy).unwrap()).unwrap().board == board(label)
}

#[test]
fn an_adopted_entry_is_renewed_and_the_one_before_it_goes() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("before"), Origin::default());
    let adopted = earlier(dir.path());
    keeper.adopt(found(dir.path(), 1).remove(0));
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(only_copy(dir.path()), adopted, "the entry before stayed");
    assert!(
        label_of(&adopted, "earlier"),
        "changed before the next copy"
    );
    assert!(
        scan(dir.path()).unwrap().is_empty(),
        "adopted but not locked"
    );
    copied(&keeper, board("later"), named("e.board"));
    assert_eq!(only_copy(dir.path()), adopted);
    assert!(label_of(&adopted, "later"), "not renewed");
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

#[test]
fn a_newer_entry_is_never_adopted() {
    let dir = tempfile::tempdir().unwrap();
    let text = "placemat-board version=2\n";
    let copy = dir.path().join(format!("{NONCE}.board"));
    fs::write(&copy, text).unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    keeper.adopt(found(dir.path(), 1).remove(0));
    copied(&keeper, board("one"), Origin::default());
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(fs::read_to_string(&copy).unwrap(), text);
}

#[test]
fn a_failed_removal_at_adoption_is_retried_alone() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("before"), named("b.board"));
    let old = only_copy(dir.path());
    let adopted = earlier(dir.path());
    let offer = found(dir.path(), 1).remove(0);
    fs::remove_file(&old).unwrap();
    fs::create_dir(&old).unwrap();
    keeper.adopt(offer);
    until("the removal fails", || keeper.stuck().is_some());
    for turn in ["one", "two"] {
        keeper.retry();
        assert_eq!(copied(&keeper, board(turn), named("e.board")), Status::Idle);
        assert!(label_of(&adopted, turn), "{turn}: not renewed");
        assert_eq!(keeper.stuck().unwrap().file, old, "{turn}");
    }
    fs::remove_dir(&old).unwrap();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!((keeper.stuck(), only_copy(dir.path())), (None, adopted));
}

// Only the loader knows this header, so the scan alone does not see that it is newer.
#[test]
fn an_entry_found_newer_only_when_loaded_is_not_adopted() {
    let dir = tempfile::tempdir().unwrap();
    let newer = newer_board(&write(&board("theirs")).unwrap());
    let odd = newer.replacen("placemat-board ", "placemat-board  ", 1);
    let text = copy_text(&odd, "n", 1);
    let copy = dir.path().join(format!("{NONCE}.board"));
    fs::write(&copy, &text).unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    let offer = found(dir.path(), 1).remove(0);
    assert!(!offer.is_newer(), "the scan saw it");
    keeper.adopt(offer);
    copied(&keeper, board("one"), Origin::default());
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(fs::read_to_string(&copy).unwrap(), text);
}

// Its board was never given back, so nothing the keeper does may touch it.
#[test]
fn an_entry_whose_board_cannot_be_given_back_is_only_let_go() {
    let dir = tempfile::tempdir().unwrap();
    let cut = write(&board("cut")).unwrap();
    let temp = leave_temp(dir.path(), NONCE, &cut);
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    keeper.adopt(found(dir.path(), 1).remove(0));
    copied(&keeper, board("one"), Origin::default());
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(fs::read_to_string(&temp).unwrap(), cut);
    assert_eq!(found(dir.path(), 1)[0].file(), temp, "still locked");
}

// The caller has the board by then. Free, its only copy could be discarded in another window.
#[test]
fn an_entry_that_cannot_be_read_at_its_adoption_stays_locked() {
    let dir = tempfile::tempdir().unwrap();
    let copy = earlier(dir.path());
    let offer = found(dir.path(), 1).remove(0);
    offer.restore().unwrap();
    fs::remove_file(&copy).unwrap();
    fs::create_dir(&copy).unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    keeper.adopt(offer);
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert!(scan(dir.path()).unwrap().is_empty(), "a free entry");
    assert_eq!(
        copied(&keeper, board("one"), Origin::default()),
        Status::Idle
    );
    assert!(copy.is_dir(), "replaced");
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(keeper.stuck().unwrap().file, copy);
}

// Written into such an entry, the next copy would replace the unread file, or have a later scan
// remove it as out of date.
#[cfg(unix)]
#[test]
fn the_first_copy_after_an_adoption_leaves_a_file_that_was_not_read() {
    for copy_is_unread in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let copy = earlier(dir.path());
        age(&copy, LONG);
        let text = copy_text(&write(&board("temp")).unwrap(), "t.board", 2);
        let temp = leave_temp(dir.path(), NONCE, &text);
        let before = [&copy, &temp].map(|file| fs::read_to_string(file).unwrap());
        let (unread, read) = if copy_is_unread {
            (&copy, &temp)
        } else {
            (&temp, &copy)
        };
        let offer = with_mode(unread, 0o000, || found(dir.path(), 1).remove(0));
        assert_eq!(offer.file(), read, "(running as root defeats this test)");

        let keeper = Keeper::new(Some(dir.path().to_path_buf()));
        keeper.adopt(offer);
        for label in ["one", "two"] {
            copied(&keeper, board(label), Origin::default());
            keeper.retry();
            assert_eq!(keeper.finish(None, LONG), Status::Idle);
            let after = [&copy, &temp].map(|file| fs::read_to_string(file).unwrap());
            assert_eq!(after, before, "{label}, copy unread {copy_is_unread}");
            assert!(holding(dir.path(), label).is_some(), "{label}: no copy");
            assert_eq!(names(dir.path()).len(), 5, "{:?}", names(dir.path()));
            assert!(scan(dir.path()).unwrap().is_empty(), "a free entry");
        }
        keeper.clear();
        assert_eq!(keeper.finish(None, LONG), Status::Idle);
        assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
    }
}

// Random runs of everything the app can ask for. While a board is unsaved its copy exists,
// holds the last board copied, and belongs to nobody else.
#[test]
fn no_order_of_calls_removes_the_current_copy() {
    for seed in 0..40 {
        let mut rng = fastrand::Rng::with_seed(seed);
        let dir = tempfile::tempdir().unwrap();
        let keeper = Keeper::new(Some(dir.path().to_path_buf()));
        let mut unsaved: Option<String> = None;
        let mut blocked = Vec::new();
        for step in 0..30 {
            let what = rng.u8(..5);
            match what {
                0 | 1 => {
                    let label = format!("{seed}.{step}");
                    assert_eq!(copied(&keeper, board(&label), named(&label)), Status::Idle);
                    unsaved = Some(label);
                }
                2 => keeper.retry(),
                3 => {
                    // Now and then the removal fails and waits.
                    if let Some(label) = unsaved.take().filter(|_| rng.bool()) {
                        let copy = holding(dir.path(), &label).unwrap();
                        fs::remove_file(&copy).unwrap();
                        fs::create_dir(&copy).unwrap();
                        blocked.push(copy);
                    }
                    keeper.clear();
                }
                _ => {
                    let label = format!("{seed}.{step}");
                    let text = copy_text(&write(&board(&label)).unwrap(), &label, 1);
                    leave_temp(dir.path(), &format!("{:016x}", rng.u64(..)), &text);
                    keeper.adopt(found(dir.path(), 1).remove(0));
                    unsaved = Some(label);
                }
            }
            if rng.bool() {
                keeper.finish(None, LONG);
            }
            if let Some(label) = &unsaved {
                let copy = holding(dir.path(), label);
                assert!(copy.is_some(), "seed {seed} step {step} ({what}): no copy");
            }
            assert!(
                scan(dir.path()).unwrap().is_empty(),
                "seed {seed} step {step}: a free entry"
            );
        }
        keeper.clear();
        for copy in blocked {
            fs::remove_dir(copy).unwrap();
        }
        keeper.finish(None, LONG);
        assert!(
            names(dir.path()).is_empty(),
            "seed {seed}: {:?}",
            names(dir.path())
        );
    }
}

/// The copy in `folder` that holds the board labelled `label`. One let go may vanish meanwhile.
fn holding(folder: &Path, label: &str) -> Option<PathBuf> {
    let holds = |copy: &PathBuf| {
        let text = fs::read(copy).ok();
        text.is_some_and(|t| load(&t).unwrap().board == board(label))
    };
    names(folder)
        .into_iter()
        .filter(|n| n.ends_with(".board") && !n.starts_with('.'))
        .map(|n| folder.join(n))
        .find(holds)
}
