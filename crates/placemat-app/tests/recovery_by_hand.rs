//! A recovery copy opened like any other file: the board gets a copy of its own at once, so
//! nothing that later happens to the opened file loses the work.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::{TestAppContext, VisualTestContext};
use placemat_app::recovery::Recovery;
use placemat_core::recovery::{Origin, Status};

use crate::recovery_letting_go::{gone, restored};
use crate::recovery_untitled::save_new;
use crate::recovery_util::{
    boxes, click, copies, draw, draw_box, is_free, leave, leave_at, shapes, title, window,
};

/// Waits until the keeper has done all it was asked for and tried the waiting removals again.
pub fn settle(cx: &TestAppContext) {
    let done = |recovery: &Recovery, _: &_| recovery.keeper().finish(None, Duration::from_secs(20));
    assert_eq!(cx.read_global(done), Status::Idle, "a copy was not made");
}

/// Picks `path` in the Open dialog of a window that shows a board or none.
pub fn open(window: &mut VisualTestContext, cx: &TestAppContext, path: &Path) {
    window.simulate_keystrokes("secondary-o");
    window.run_until_parked();
    assert!(cx.did_prompt_for_paths(), "did not ask which");
    let path = path.to_path_buf();
    cx.simulate_path_prompt_response(|_| Some(vec![path]));
    window.run_until_parked();
}

/// Gives the shown board up in answer to the question that is up.
fn dont_save(window: &VisualTestContext, cx: &TestAppContext) {
    assert!(cx.has_pending_prompt(), "nothing was asked");
    cx.simulate_prompt_answer("Don't Save");
    window.run_until_parked();
}

/// The one copy in `folder` besides `others`, which must be there and locked.
fn own(folder: &Path, others: &[&PathBuf]) -> PathBuf {
    let mut own = copies(folder);
    own.retain(|copy| !others.contains(&copy));
    let [own] = own.try_into().expect("not one copy of its own");
    assert!(!is_free(&own), "the copy is not held");
    own
}

#[gpui_kit::test]
fn the_restored_copy_opened_by_hand_stays(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, _, copy) = restored(cx, dir.path());
    draw_box(&mut window);
    open(&mut window, cx, &copy);
    dont_save(&window, cx);
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    settle(cx);
    assert_eq!(own(copy.parent().unwrap(), &[]), copy);
    assert_eq!(shapes(&copy), 2, "not the board that was opened");
}

#[gpui_kit::test]
fn a_save_of_a_board_opened_by_hand_lets_go(cx: &mut TestAppContext) {
    for save in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("recovery");
        let copy = leave(&folder, boxes(2), Origin::default());
        let mut window = window(cx, &folder, Some(copy.clone()));
        settle(cx);
        let own = own(&folder, &[&copy]);
        assert_eq!(shapes(&own), 2);
        if save {
            let new = dir.path().join("new.board");
            save_new(&mut window, cx, &new);
            assert_eq!(title(&mut window), "new.board - Placemat");
            assert_eq!(shapes(&new), 2);
        } else {
            window.simulate_keystrokes("secondary-n");
            window.run_until_parked();
            dont_save(&window, cx);
            assert_eq!(title(&mut window), "Untitled - Placemat");
        }
        gone(&own);
        assert_eq!(copies(&folder), [copy], "the offered copy went too");
    }
}

#[gpui_kit::test]
fn a_copy_removed_while_the_guard_asks_is_written_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave(dir.path(), boxes(2), Origin::default());
    let mut window = window(cx, dir.path(), None);
    draw(&mut window);
    open(&mut window, cx, &copy);
    std::fs::remove_file(&copy).unwrap();
    dont_save(&window, cx);
    settle(cx);
    assert_eq!(shapes(&own(dir.path(), &[])), 2);
}

#[gpui_kit::test]
fn another_copy_opened_by_hand_replaces_the_first_ones(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    // Older than the copy that is restored, so it stays on offer.
    let other = leave_at(&dir.path().join("recovery"), 'a', "other.board", 1);
    let (mut window, _, copy) = restored(cx, dir.path());
    open(&mut window, cx, &other);
    dont_save(&window, cx);
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    settle(cx);
    let own = own(copy.parent().unwrap(), &[&other]);
    assert_eq!(shapes(&own), 1, "still holds the first board");
}

#[gpui_kit::test]
fn discarding_the_offer_of_an_opened_copy_keeps_the_work(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave(dir.path(), boxes(2), Origin::default());
    let mut window = window(cx, dir.path(), Some(copy.clone()));
    click(&mut window, "recovery-discard");
    cx.simulate_prompt_answer("Discard");
    window.run_until_parked();
    assert!(!copy.exists(), "not discarded");
    settle(cx);
    assert_eq!(shapes(&own(dir.path(), &[])), 2);
    assert_eq!(title(&mut window), "*Untitled - Placemat");
}

#[cfg(unix)]
mod refused {
    use super::*;
    use crate::recovery_letting_go::unconfirmed::saved;
    use crate::recovery_util::{mode, pass};

    #[gpui_kit::test]
    fn it_stays_after_an_unconfirmed_save_too(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (mut window, copy) = saved(cx, dir.path());
        open(&mut window, cx, &copy);
        assert!(!cx.has_pending_prompt(), "asked about a saved board");
        assert_eq!(title(&mut window), "*Untitled - Placemat");
        settle(cx);
        assert_eq!(own(copy.parent().unwrap(), &[]), copy);
        assert_eq!(shapes(&copy), 2);
    }

    #[gpui_kit::test]
    fn a_copy_waiting_for_removal_opened_by_hand_is_not_lost(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (mut window, _, copy) = restored(cx, dir.path());
        let folder = copy.parent().unwrap().to_path_buf();
        mode(&folder, 0o500);
        window.simulate_keystrokes("secondary-n");
        window.run_until_parked();
        dont_save(&window, cx);
        settle(cx);
        assert!(copy.is_file(), "(root defeats this test)");
        open(&mut window, cx, &copy);
        assert_eq!(title(&mut window), "*Untitled - Placemat");
        mode(&folder, 0o700);
        pass(&window, Duration::from_secs(2));
        settle(cx);
        let own = own(&folder, &[]);
        assert_eq!(shapes(&own), 2);
        save_new(&mut window, cx, &dir.path().join("new.board"));
        assert_eq!(title(&mut window), "new.board - Placemat");
        gone(&own);
    }
}
