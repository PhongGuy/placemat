//! A board given up by a chosen Quit, Close or Restart is not copied again, unless the app stays.

use std::path::PathBuf;

use gpui_kit::{TestAppContext, VisualTestContext};

use crate::recovery_letting_go::restart;
#[cfg(unix)]
use crate::recovery_letting_go::{SeesCopies, updater};
use crate::recovery_timer::{only, turn};
#[cfg(unix)]
use crate::recovery_util::click;
use crate::recovery_util::{copies, draw, shapes, shown, window};

const NONE: [PathBuf; 0] = [];

/// Asks to quit and, while the question is up, types into the selected box.
pub fn ask_and_type(window: &mut VisualTestContext, cx: &TestAppContext) {
    window.simulate_keystrokes("secondary-q");
    window.run_until_parked();
    assert!(cx.has_pending_prompt(), "nothing was asked");
    window.simulate_keystrokes("enter");
    window.simulate_input("late words");
    assert!(shown(window, "text-editor").is_some(), "no text is open");
}

// The test's app stays after it was asked to quit, so the timer goes on.
#[gpui_kit::test]
fn a_board_given_up_is_not_copied_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let mut window = window(cx, &folder, None);
    draw(&mut window);
    turn(&window, cx);
    assert_eq!(copies(&folder).len(), 1);
    window.simulate_keystrokes("secondary-q");
    window.run_until_parked();
    cx.simulate_prompt_answer("Don't Save");
    for _ in 0..2 {
        turn(&window, cx);
        assert_eq!(copies(&folder), NONE);
    }
}

// Escape would commit text that is still open, which makes a board that nobody gave up.
#[gpui_kit::test]
fn text_typed_behind_the_question_is_given_up_too(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let mut window = window(cx, &folder, None);
    draw(&mut window);
    turn(&window, cx);
    assert_eq!(copies(&folder).len(), 1);
    ask_and_type(&mut window, cx);
    cx.simulate_prompt_answer("Don't Save");
    window.run_until_parked();
    window.simulate_keystrokes("escape");
    turn(&window, cx);
    assert_eq!(copies(&folder), NONE);
}

#[gpui_kit::test]
fn a_turn_copies_again_after_a_refused_restart(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (window, copy) = restart(cx, dir.path(), 1);
    std::fs::remove_file(&copy).unwrap();
    turn(&window, cx);
    assert_eq!(shapes(&only(copy.parent().unwrap())), 2);
}

/// Ends the app with `end` after a save that was not confirmed, and expects no copy a turn later.
#[cfg(unix)]
fn ended_by(cx: &mut TestAppContext, end: impl FnOnce(&mut VisualTestContext)) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, copy) = crate::recovery_letting_go::unconfirmed::saved(cx, dir.path());
    end(&mut window);
    window.run_until_parked();
    assert!(!cx.has_pending_prompt(), "asked about a saved board");
    turn(&window, cx);
    assert_eq!(copies(copy.parent().unwrap()), NONE, "copied again");
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_chosen_quit_after_an_unconfirmed_save_gives_the_copy_up(cx: &mut TestAppContext) {
    ended_by(cx, |window| window.simulate_keystrokes("secondary-q"));
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_chosen_close_after_an_unconfirmed_save_gives_the_copy_up(cx: &mut TestAppContext) {
    ended_by(cx, |window| assert!(window.simulate_close(), "refused"));
}

// Nothing is unsaved, so there is no question before the restart that is refused. The copy is
// deleted by hand first, so only one made anew can be there.
#[cfg(unix)]
#[gpui_kit::test]
fn a_refused_restart_after_an_unconfirmed_save_keeps_the_copy(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let launcher = SeesCopies::of(&dir.path().join("recovery"));
    let _claim = updater(cx, dir.path(), 1, std::sync::Arc::new(launcher));
    let (mut window, copy) = crate::recovery_letting_go::unconfirmed::saved(cx, dir.path());
    click(&mut window, "update-restart");
    window.run_until_parked();
    assert!(!cx.has_pending_prompt(), "asked about a saved board");
    assert!(copy.exists(), "removed although the app stays");
    std::fs::remove_file(&copy).unwrap();
    turn(&window, cx);
    assert_eq!(shapes(&only(copy.parent().unwrap())), 2);
}
