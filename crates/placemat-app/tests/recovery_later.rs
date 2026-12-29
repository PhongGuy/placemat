//! Later: the copy is put away for this window only, unchanged and free for another one.

use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use placemat_app::recovery::{Offers, look};

use crate::recovery_util::{
    click, copies, free_names, is_free, label, leave_at, put, shown, until, window,
};

#[gpui_kit::test]
fn later_keeps_the_copy_frees_its_lock_and_shows_the_next(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let old = leave_at(dir.path(), 'a', "old.board", 1);
    let new = leave_at(dir.path(), 'b', "new.board", 2);
    let before = std::fs::read(&new).unwrap();
    let mut window = window(cx, dir.path(), None);
    click(&mut window, "recovery-later");
    assert!(!cx.has_pending_prompt());
    let text = label(&mut window, "recovery-offer");
    assert!(text.contains("old.board"), "{text}");
    assert!(!text.contains("more after this one"), "{text}");
    until("the lock is let go of", || is_free(&new));
    assert_eq!(free_names(dir.path()), ["new.board"]);
    click(&mut window, "recovery-later");
    assert!(shown(&mut window, "recovery-offer").is_none());
    assert_eq!(copies(dir.path()), [old, new.clone()]);
    assert_eq!(std::fs::read(&new).unwrap(), before);
}

// The next offer's Later comes up under the pointer, and nobody has read that offer yet.
#[gpui_kit::test]
fn a_double_click_puts_only_one_offer_away(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let old = leave_at(dir.path(), 'a', "old.board", 1);
    leave_at(dir.path(), 'b', "new.board", 2);
    let mut window = window(cx, dir.path(), None);
    window.update(|window, cx| window.double_click("recovery-later", cx));
    window.run_until_parked();
    let text = label(&mut window, "recovery-offer");
    assert!(text.contains("old.board"), "{text}");
    assert!(!is_free(&old), "let go of the lock");
    click(&mut window, "recovery-later");
    assert!(shown(&mut window, "recovery-offer").is_none());
}

#[gpui_kit::test]
fn every_kind_of_offer_has_later_at_its_end(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_at(dir.path(), 'a', "ready.board", 3);
    let newer = leave_at(dir.path(), 'b', "newer.board", 2);
    let text = std::fs::read_to_string(&newer).unwrap();
    put(&newer, &text.replacen("\"version\":1", "\"version\":2", 1));
    let damaged = leave_at(dir.path(), 'c', "damaged.board", 1);
    let text = std::fs::read_to_string(&damaged).unwrap();
    put(&damaged, &text.replacen("placemat-board", "not a board", 1));
    let mut window = window(cx, dir.path(), None);
    for (name, restore) in [("ready", true), ("newer", false), ("damaged", false)] {
        assert!(
            label(&mut window, "recovery-offer").contains(name),
            "{name}"
        );
        assert_eq!(label(&mut window, "recovery-later"), "Later");
        let mut left = |id| shown(&mut window, id).map(|button| button.bounds().left());
        let discard = left("recovery-discard");
        assert!(
            discard.is_some() && discard < left("recovery-later"),
            "{name}"
        );
        let first = left("recovery-restore");
        assert_eq!(first.is_some(), restore, "{name}");
        assert!(first < discard, "{name}");
        click(&mut window, "recovery-later");
    }
}

#[gpui_kit::test]
fn a_new_window_offers_it_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave_at(dir.path(), 'a', "a.board", 1);
    let mut first = window(cx, dir.path(), None);
    click(&mut first, "recovery-later");
    until("the lock is let go of", || is_free(&copy));
    let mut second = window(cx, dir.path(), None);
    assert!(label(&mut second, "recovery-offer").contains("a.board"));
    assert!(shown(&mut first, "recovery-offer").is_none());
}

#[test]
fn nothing_is_put_away_while_work_on_it_runs() {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave_at(dir.path(), 'a', "a.board", 1);
    let mut offers = Offers::default();
    assert!(offers.put_away().is_none(), "nothing on offer");
    offers.add(look(dir.path()).offers);
    assert!(offers.begin().is_some());
    assert!(offers.put_away().is_none(), "put away under the work");
    offers.end();
    assert_eq!(offers.put_away().unwrap().found.file(), copy);
    offers.add(look(dir.path()).offers);
    assert!(offers.first().is_none(), "offered again");
}

#[gpui_kit::test]
fn later_does_nothing_while_discard_asks(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_at(dir.path(), 'a', "a.board", 1);
    let mut window = window(cx, dir.path(), None);
    click(&mut window, "recovery-discard");
    click(&mut window, "recovery-later");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(shown(&mut window, "recovery-offer").is_some());
    assert!(free_names(dir.path()).is_empty(), "let go of the lock");
}

#[cfg(unix)]
mod unix {
    use std::time::Duration;

    use super::*;
    use crate::recovery_util::{bar, mode, pass};

    // The lock is free by then, so the second look finds the copy again.
    #[gpui_kit::test]
    fn the_second_look_leaves_it_out(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        bar(&leave_at(dir.path(), 'a', "bad.board", 1));
        let good = leave_at(dir.path(), 'b', "good.board", 2);
        let mut window = window(cx, dir.path(), None);
        click(&mut window, "recovery-later");
        until("the lock is let go of", || is_free(&good));
        pass(&window, Duration::from_secs(3));
        assert!(
            shown(&mut window, "recovery-unread").is_some(),
            "no second look"
        );
        assert!(
            shown(&mut window, "recovery-offer").is_none(),
            "offered again"
        );
        until("the second look lets go of it", || is_free(&good));
        assert_eq!(free_names(dir.path()), ["good.board"]);
    }

    #[gpui_kit::test]
    fn what_was_said_of_a_failed_discard_goes_too(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("recovery");
        leave_at(&folder, 'a', "a.board", 1);
        let mut window = window(cx, &folder, None);
        mode(&folder, 0o500);
        click(&mut window, "recovery-discard");
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        mode(&folder, 0o700);
        assert!(shown(&mut window, "recovery-stuck").is_some());
        click(&mut window, "recovery-later");
        assert!(shown(&mut window, "recovery-stuck").is_none());
    }
}
