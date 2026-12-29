//! The offer and the note about copies that could not be opened, in the app's own window.

use std::time::Duration;

use gpui_kit::{Role, TestAppContext};

use crate::recovery_util::{free_names, is_free, label, leave_at, shown, until, window};

const SECOND: Duration = Duration::from_secs(1);

#[gpui_kit::test]
fn without_copies_the_window_says_nothing_and_makes_no_folder(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let mut window = window(cx, &folder, None);
    crate::recovery_util::pass(&window, 5 * SECOND);
    for id in ["recovery-offer", "recovery-unread", "recovery-stuck"] {
        assert!(shown(&mut window, id).is_none(), "{id}");
    }
    assert!(!folder.exists());
}

#[gpui_kit::test]
fn the_newest_copy_is_offered_first_and_says_how_many_wait(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_at(dir.path(), 'a', "old.board", 1);
    leave_at(dir.path(), 'b', "new.board", 2);
    let mut window = window(cx, dir.path(), None);
    let text = label(&mut window, "recovery-offer");
    assert!(
        text.starts_with("Placemat closed before new.board was saved. This copy was made "),
        "{text}"
    );
    assert!(
        text.ends_with(" days ago. 1 more after this one."),
        "{text}"
    );
    let offer = shown(&mut window, "recovery-offer").unwrap();
    assert_eq!(offer.role(), Some(Role::Status));
    assert_eq!(label(&mut window, "recovery-restore"), "Restore");
    assert_eq!(label(&mut window, "recovery-discard"), "Discard");
}

// Neither closing the window nor the end of the app answers an offer.
#[gpui_kit::test]
fn an_unanswered_offer_is_kept_and_only_one_window_has_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave_at(dir.path(), 'a', "a.board", 1);
    let before = std::fs::read(&copy).unwrap();
    let mut window = window(cx, dir.path(), None);
    assert!(free_names(dir.path()).is_empty(), "offered twice");
    assert!(window.simulate_close(), "an offer does not stop a close");
    window.update(|window, _| window.remove_window());
    cx.run_until_parked();
    cx.quit();
    until("the lock is let go of", || is_free(&copy));
    assert_eq!(free_names(dir.path()), ["a.board"]);
    assert_eq!(std::fs::read(&copy).unwrap(), before);
}

#[gpui_kit::test]
fn a_copy_that_cannot_be_restored_has_only_discard(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave_at(dir.path(), 'a', "a.board", 1);
    let text = std::fs::read_to_string(&copy).unwrap();
    std::fs::write(&copy, text.replacen("placemat-board", "not a board", 1)).unwrap();
    let mut window = window(cx, dir.path(), None);
    let offer = shown(&mut window, "recovery-offer").unwrap();
    assert_eq!(offer.role(), Some(Role::Alert));
    let want = format!(
        "The recovery copy of a.board could not be read. It is kept at {}.",
        copy.display()
    );
    assert_eq!(label(&mut window, "recovery-offer"), want);
    assert!(shown(&mut window, "recovery-restore").is_none());
    assert!(shown(&mut window, "recovery-discard").is_some());
}

#[gpui_kit::test]
fn a_board_opened_at_the_start_shows_under_the_offer(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    leave_at(&folder, 'a', "lost.board", 1);
    let board = dir.path().join("mine.board");
    std::fs::write(&board, "placemat-board version=1\n").unwrap();
    let mut window = window(cx, &folder, Some(board));
    assert_eq!(
        window.window_title().as_deref(),
        Some("mine.board - Placemat")
    );
    assert!(label(&mut window, "recovery-offer").contains("lost.board"));
}

#[cfg(unix)]
mod unread {
    use super::*;
    use crate::recovery_util::{bar, click, mode, pass, second_click};

    #[gpui_kit::test]
    fn what_a_second_look_still_cannot_open_is_said_until_dismissed(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let bad = leave_at(dir.path(), 'a', "bad.board", 9);
        bar(&bad);
        leave_at(dir.path(), 'b', "good.board", 1);
        let mut window = window(cx, dir.path(), None);
        assert!(label(&mut window, "recovery-offer").contains("good.board"));
        assert!(shown(&mut window, "recovery-unread").is_none(), "too early");
        pass(&window, 3 * SECOND);
        let row = shown(&mut window, "recovery-unread").expect("(root defeats this test)");
        assert_eq!(row.role(), Some(Role::Alert));
        let text = label(&mut window, "recovery-unread");
        assert!(text.contains(&bad.display().to_string()), "{text}");
        assert!(label(&mut window, "recovery-offer").contains("good.board"));
        // The row above goes with the first half of a double click, and this one takes its place.
        click(&mut window, "recovery-later");
        second_click(&mut window, "recovery-unread-dismiss");
        assert!(shown(&mut window, "recovery-unread").is_some(), "not read");
        click(&mut window, "recovery-unread-dismiss");
        assert!(shown(&mut window, "recovery-unread").is_none());
        assert!(bad.is_file(), "Dismiss removed it");
    }

    #[gpui_kit::test]
    fn a_copy_that_opens_the_second_time_waits_behind_the_offer_shown(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let late = leave_at(dir.path(), 'a', "late.board", 9);
        let lock = bar(&late);
        leave_at(dir.path(), 'b', "first.board", 1);
        let mut window = window(cx, dir.path(), None);
        mode(&lock, 0o600);
        pass(&window, 3 * SECOND);
        let text = label(&mut window, "recovery-offer");
        assert!(text.contains("first.board"), "{text}");
        assert!(text.ends_with("1 more after this one."), "{text}");
        assert!(shown(&mut window, "recovery-unread").is_none());
    }

    #[gpui_kit::test]
    fn a_folder_that_is_none_is_said_after_the_second_look(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("recovery");
        std::fs::write(&folder, "in its place").unwrap();
        let mut window = window(cx, &folder, None);
        assert!(shown(&mut window, "recovery-unread").is_none(), "too early");
        pass(&window, 3 * SECOND);
        let text = label(&mut window, "recovery-unread");
        assert!(text.starts_with("Placemat could not look for"), "{text}");
    }
}
