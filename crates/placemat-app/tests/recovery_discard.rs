//! Discard: the one way an offered copy is removed, and only once it is confirmed.

use gpui_kit::TestAppContext;
use placemat_app::recovery::{DISCARD_ANSWERS, StuckNotes};

use crate::recovery_util::{click, copies, free_names, label, leave_at, window};

#[gpui_kit::test]
fn discard_asks_once_then_removes_that_copy_and_offers_the_next(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let old = leave_at(dir.path(), 'a', "old.board", 1);
    let new = leave_at(dir.path(), 'b', "new.board", 2);
    let mut window = window(cx, dir.path(), None);
    click(&mut window, "recovery-discard");
    let (message, detail) = cx.pending_prompt().unwrap();
    assert_eq!(message, "Discard the recovery copy of new.board?");
    assert_eq!(detail, "It cannot be brought back.");
    assert!(new.is_file(), "gone before the answer");
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    assert_eq!(copies(dir.path()), [old]);
    assert!(!new.with_extension("lock").exists());
    let text = label(&mut window, "recovery-offer");
    assert!(text.contains("old.board"), "{text}");
    assert!(!cx.has_pending_prompt());
}

#[gpui_kit::test]
fn cancel_keeps_the_copy_and_the_offer(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave_at(dir.path(), 'a', "a.board", 1);
    let mut window = window(cx, dir.path(), None);
    click(&mut window, "recovery-discard");
    // A second press while the question is up asks nothing more.
    click(&mut window, "recovery-discard");
    click(&mut window, "recovery-restore");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "asked twice");
    assert_eq!(window.window_title().as_deref(), Some("Placemat"));
    assert!(copy.is_file());
    assert!(free_names(dir.path()).is_empty(), "let go of the lock");
    click(&mut window, "recovery-discard");
    assert!(cx.has_pending_prompt(), "the offer no longer works");
}

#[gpui_kit::test]
fn a_window_that_goes_away_while_asking_removes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave_at(dir.path(), 'a', "a.board", 1);
    let mut window = window(cx, dir.path(), None);
    click(&mut window, "recovery-discard");
    window.update(|window, _| window.remove_window());
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    assert!(copy.is_file());
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_discard_that_fails_says_why_and_can_be_tried_again(cx: &mut TestAppContext) {
    use crate::recovery_util::{mode, shown};
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let copy = leave_at(&folder, 'a', "a.board", 1);
    let mut window = window(cx, &folder, None);
    mode(&folder, 0o500);
    click(&mut window, "recovery-discard");
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    let text = label(&mut window, "recovery-stuck");
    mode(&folder, 0o700);
    assert_eq!(
        text,
        "The recovery copy of a.board could not be removed: Permission denied (os error 13). It \
         may be offered again at the next start."
    );
    assert!(copy.is_file());
    click(&mut window, "recovery-stuck-dismiss");
    assert!(shown(&mut window, "recovery-stuck").is_none());

    click(&mut window, "recovery-discard");
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    assert!(shown(&mut window, "recovery-offer").is_none());
    assert!(shown(&mut window, "recovery-stuck").is_none());
    assert!(copies(&folder).is_empty());
}

#[test]
fn a_failed_discard_is_said_until_dismissed_or_done() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("x.board");
    let mut notes = StuckNotes::default();
    notes.discard_failed(&copy, "x.board", "no");
    assert!(
        notes
            .shown()
            .unwrap()
            .contains("x.board could not be removed: no.")
    );
    notes.dismiss();
    assert_eq!(notes.shown(), None);
    // Asked for again, so said again.
    notes.discard_failed(&copy, "x.board", "no");
    notes.offer_gone(&dir.path().join("other.board"));
    assert!(notes.shown().is_some());
    notes.offer_gone(&copy);
    assert_eq!(notes.shown(), None);
}

#[cfg(unix)]
mod keeper {
    use std::path::Path;
    use std::time::Duration;

    use placemat_core::recovery::{Keeper, Status, Stuck};

    use super::*;
    use crate::recovery_util::{boxes, mode, named};

    const LONG: Duration = Duration::from_secs(20);

    /// What a keeper says of a copy of `kept.board` that `folder` does not let it remove.
    fn stuck(folder: &Path) -> Stuck {
        let keeper = Keeper::new(Some(folder.to_path_buf()));
        let copied = keeper.finish(Some((boxes(1), named("kept.board"))), LONG);
        assert_eq!(copied, Status::Idle, "no copy was made");
        mode(folder, 0o500);
        keeper.clear();
        keeper.finish(None, LONG);
        mode(folder, 0o700);
        keeper.stuck().expect("(root defeats this test)")
    }

    fn says(notes: &StuckNotes, name: &str) -> bool {
        notes.shown().is_some_and(|text| text.contains(name))
    }

    #[test]
    fn a_failed_discard_shows_before_the_keepers_copy() {
        let dir = tempfile::tempdir().unwrap();
        let stuck = stuck(dir.path());
        let mut notes = StuckNotes::default();
        assert!(notes.keeper(Some(stuck.clone())));
        assert!(says(&notes, "kept.board"));
        notes.discard_failed(&dir.path().join("x.board"), "x.board", "no");
        assert!(says(&notes, "x.board"));
        assert!(!notes.keeper(Some(stuck.clone())), "took its place");
        assert!(says(&notes, "x.board"));
        notes.dismiss();
        assert!(says(&notes, "kept.board"), "went with the other note");
        notes.dismiss();
        assert!(!notes.keeper(Some(stuck)), "said again");
        assert_eq!(notes.shown(), None);
    }

    #[test]
    fn the_keepers_note_goes_once_nothing_is_stuck() {
        let dir = tempfile::tempdir().unwrap();
        let stuck = stuck(dir.path());
        let mut notes = StuckNotes::default();
        assert!(notes.keeper(Some(stuck.clone())));
        assert!(notes.keeper(None), "nothing changed");
        assert_eq!(notes.shown(), None);
        // Nobody dismissed it, so it is said if it is stuck again.
        assert!(notes.keeper(Some(stuck)));
        assert!(says(&notes, "kept.board"));
    }
}

// The other tests answer by label. Discard may never be the default choice by position.
#[test]
fn cancel_is_the_first_answer() {
    assert_eq!(DISCARD_ANSWERS, ["Cancel", "Discard"]);
}
