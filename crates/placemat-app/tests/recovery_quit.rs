//! The last copy, made in the quit hook. `cx.quit()` runs the hook as the end of a session does,
//! which asks nobody.

use std::path::PathBuf;

use gpui_kit::{TestAppContext, VisualTestContext};
use placemat_app::updates;

use crate::recovery_by_hand::settle;
use crate::recovery_given_up::ask_and_type;
use crate::recovery_letting_go::{SeesCopies, restart, restored, updater};
use crate::recovery_timer::{only, opened, turn};
use crate::recovery_util::{copies, draw, draw_box, put, shapes, title, window};

const NONE: [PathBuf; 0] = [];

/// A new board with one box in a window that keeps its copies in `dir`.
fn drawn(cx: &mut TestAppContext, dir: &tempfile::TempDir) -> (VisualTestContext, PathBuf) {
    let folder = dir.path().join("recovery");
    let mut window = window(cx, &folder, None);
    draw(&mut window);
    (window, folder)
}

#[gpui_kit::test]
fn an_edit_no_turn_has_copied_is_copied_at_the_quit(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, folder) = drawn(cx, &dir);
    turn(&window, cx);
    let copy = only(&folder);
    draw_box(&mut window);
    cx.quit();
    assert_eq!(shapes(&copy), 2);
    assert_eq!(copies(&folder), [copy]);
}

#[gpui_kit::test]
fn text_still_open_at_the_quit_is_in_the_copy(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, folder) = drawn(cx, &dir);
    window.simulate_keystrokes("enter");
    window.simulate_input("half a word");
    cx.quit();
    let text = std::fs::read_to_string(only(&folder)).unwrap();
    assert!(text.contains("half a word"), "{text}");
}

// One character more than a line may have.
#[gpui_kit::test]
fn text_that_is_refused_leaves_the_board_without_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, folder) = drawn(cx, &dir);
    window.simulate_keystrokes("enter");
    window.simulate_input(&"x".repeat(257));
    cx.quit();
    let copy = only(&folder);
    assert_eq!(shapes(&copy), 1);
    assert!(!std::fs::read_to_string(&copy).unwrap().contains("xxx"));
}

#[gpui_kit::test]
fn a_board_undone_since_the_last_turn_leaves_no_copy(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, folder) = drawn(cx, &dir);
    turn(&window, cx);
    assert_eq!(copies(&folder).len(), 1);
    window.simulate_keystrokes("secondary-z");
    assert_eq!(title(&mut window), "Untitled - Placemat");
    cx.quit();
    assert_eq!(copies(&folder), NONE);
}

#[gpui_kit::test]
fn a_board_given_up_leaves_no_copy(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (window, folder) = drawn(cx, &dir);
    turn(&window, cx);
    assert_eq!(copies(&folder).len(), 1);
    let mut window = window;
    window.simulate_keystrokes("secondary-q");
    cx.simulate_prompt_answer("Don't Save");
    window.run_until_parked();
    cx.quit();
    assert_eq!(copies(&folder), NONE);
}

// The window and its view are gone by then, so the hook has no board to ask about.
#[gpui_kit::test]
fn a_window_closed_with_dont_save_leaves_no_copy(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, folder) = drawn(cx, &dir);
    turn(&window, cx);
    assert_eq!(copies(&folder).len(), 1);
    assert!(!window.simulate_close());
    window.run_until_parked();
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    cx.quit();
    assert_eq!(copies(&folder), NONE);
}

#[gpui_kit::test]
fn a_question_nobody_answered_does_not_give_the_board_up(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, folder) = drawn(cx, &dir);
    window.simulate_keystrokes("secondary-q");
    window.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.quit();
    assert_eq!(shapes(&only(&folder)), 1);
}

/// Asks with `ask`, cancels the question, and expects the session's end to leave a copy.
fn cancelled(cx: &mut TestAppContext, ask: impl FnOnce(&mut VisualTestContext)) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, folder) = drawn(cx, &dir);
    ask(&mut window);
    window.run_until_parked();
    cx.simulate_prompt_answer("Cancel");
    window.run_until_parked();
    cx.quit();
    assert_eq!(shapes(&only(&folder)), 1, "not the drawn board");
}

#[gpui_kit::test]
fn a_cancelled_quit_does_not_give_the_board_up(cx: &mut TestAppContext) {
    cancelled(cx, |window| window.simulate_keystrokes("secondary-q"));
}

#[gpui_kit::test]
fn a_cancelled_close_does_not_give_the_board_up(cx: &mut TestAppContext) {
    cancelled(cx, |window| assert!(!window.simulate_close()));
}

// Save was chosen, but nothing was written, so the quit it was for does not go on.
#[gpui_kit::test]
fn a_quit_cancelled_at_the_changed_file_does_not_give_the_board_up(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, file, folder) = opened(cx, dir.path());
    draw_box(&mut window);
    put(&file, "changed outside");
    window.simulate_keystrokes("secondary-q");
    window.run_until_parked();
    cx.simulate_prompt_answer("Save");
    window.run_until_parked();
    assert!(cx.has_pending_prompt(), "not asked about the changed file");
    cx.simulate_prompt_answer("Cancel");
    window.run_until_parked();
    cx.quit();
    assert_eq!(shapes(&only(&folder)), 2);
}

// The copy is deleted by hand first, so only one made anew can be there.
#[gpui_kit::test]
fn a_refused_restart_takes_dont_save_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    // The first look, before the question, finds no other window; the one after it does.
    let (mut window, copy) = restart(cx, dir.path(), 1);
    assert_eq!(title(&mut window), "*mine.board - Placemat");
    std::fs::remove_file(&copy).unwrap();
    cx.quit();
    assert_eq!(shapes(&only(copy.parent().unwrap())), 2);
}

// An install can be slow or cut short, so the work must be on disk before it starts. A quit marked
// as the app's own, though nobody was asked, is the one that starts the setup.
#[gpui_kit::test]
fn the_copy_is_made_before_the_update_installs(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let launcher = std::sync::Arc::new(SeesCopies::of(&dir.path().join("recovery")));
    let setup = std::sync::Arc::<SeesCopies>::clone(&launcher);
    let _claim = updater(cx, dir.path(), usize::MAX, setup);
    let (mut window, _, copy) = restored(cx, dir.path());
    // Deleted before the keeper has taken it over, the next copy would be another entry.
    settle(cx);
    std::fs::remove_file(&copy).unwrap();
    draw_box(&mut window);
    cx.update(updates::quit_app);
    cx.quit();
    assert_eq!(*launcher.seen.lock().unwrap(), [vec![copy.clone()]]);
    assert_eq!(shapes(&copy), 3);
}

// Text typed while the question is up is no part of what it asked about, but the answer is about
// the whole board.
#[gpui_kit::test]
fn text_typed_behind_the_question_is_not_copied_at_the_quit(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, folder) = drawn(cx, &dir);
    turn(&window, cx);
    assert_eq!(copies(&folder).len(), 1);
    ask_and_type(&mut window, cx);
    cx.simulate_prompt_answer("Don't Save");
    window.run_until_parked();
    cx.quit();
    assert_eq!(copies(&folder), NONE);
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_save_that_was_not_confirmed_is_copied_at_the_quit(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, _, folder) = opened(cx, dir.path());
    draw_box(&mut window);
    crate::recovery_letting_go::unconfirmed::save(&mut window, dir.path());
    cx.quit();
    assert_eq!(shapes(&only(&folder)), 2);
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_chosen_quit_after_an_unconfirmed_save_leaves_no_copy(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, copy) = crate::recovery_letting_go::unconfirmed::saved(cx, dir.path());
    window.simulate_keystrokes("secondary-q");
    window.run_until_parked();
    cx.quit();
    assert_eq!(copies(copy.parent().unwrap()), NONE);
}
