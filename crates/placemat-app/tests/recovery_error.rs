//! What the window says when it cannot keep a copy, and that it goes on trying.

use std::path::Path;
use std::time::Duration;

use gpui_kit::{Role, TestAppContext, VisualTestContext};
use placemat_app::recovery::{Recovery, cannot_keep_text};

use crate::recovery_timer::{only, turn};
use crate::recovery_util::{
    click, draw, draw_box, label, pass, shapes, shown, title, window, window_in,
};

/// Lets one turn pass and waits for the copy it asks for, which may fail.
fn failing_turn(window: &VisualTestContext, cx: &TestAppContext) {
    pass(window, Duration::from_secs(2));
    cx.read_global(|recovery: &Recovery, _| {
        recovery.keeper().finish(None, Duration::from_secs(20));
    });
}

/// Puts a file in the place of the recovery folder, so that every copy fails.
fn block(folder: &Path) {
    std::fs::write(folder, "in its place").unwrap();
}

#[test]
fn the_reason_is_cleaned_and_ends_once() {
    assert_eq!(
        cannot_keep_text("No space left\non \u{202e}device."),
        "Placemat cannot keep recovery copies: No space left on <U+202E>device. Save often until \
         this is fixed."
    );
}

#[gpui_kit::test]
fn a_copy_that_fails_is_said_until_dismissed_and_tried_on(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    block(&folder);
    let mut window = window(cx, &folder, None);
    failing_turn(&window, cx);
    assert!(shown(&mut window, "recovery-error").is_none(), "too early");
    draw(&mut window);
    for _ in 0..2 {
        failing_turn(&window, cx);
    }
    let row = shown(&mut window, "recovery-error").expect("nothing was said");
    assert_eq!(row.role(), Some(Role::Alert));
    assert_eq!(
        label(&mut window, "recovery-error"),
        "Placemat cannot keep recovery copies: the recovery folder's place is taken by a file or \
         a link. Save often until this is fixed."
    );
    click(&mut window, "recovery-error-dismiss");
    draw_box(&mut window);
    for _ in 0..3 {
        failing_turn(&window, cx);
        assert!(shown(&mut window, "recovery-error").is_none(), "said again");
    }

    std::fs::remove_file(&folder).unwrap();
    turn(&window, cx);
    assert_eq!(shapes(&only(&folder)), 2);
}

// A clean board needs no copy, which says nothing about whether one could be kept.
#[gpui_kit::test]
fn the_row_goes_when_a_copy_succeeds(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    block(&folder);
    let mut window = window(cx, &folder, None);
    draw(&mut window);
    for _ in 0..2 {
        failing_turn(&window, cx);
    }
    assert!(shown(&mut window, "recovery-error").is_some(), "not said");
    window.simulate_keystrokes("secondary-z");
    assert_eq!(title(&mut window), "Untitled - Placemat");
    for _ in 0..2 {
        failing_turn(&window, cx);
        assert!(shown(&mut window, "recovery-error").is_some(), "no copy");
    }

    std::fs::remove_file(&folder).unwrap();
    window.simulate_keystrokes("secondary-shift-z");
    for _ in 0..2 {
        turn(&window, cx);
    }
    assert_eq!(shapes(&only(&folder)), 1);
    assert!(shown(&mut window, "recovery-error").is_none(), "stayed");
}

#[gpui_kit::test]
fn a_dismissed_row_returns_only_after_a_success(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    block(&folder);
    let mut window = window(cx, &folder, None);
    draw(&mut window);
    for _ in 0..2 {
        failing_turn(&window, cx);
    }
    click(&mut window, "recovery-error-dismiss");
    window.simulate_keystrokes("secondary-n");
    window.run_until_parked();
    cx.simulate_prompt_answer("Don't Save");
    window.run_until_parked();
    draw_box(&mut window);
    for _ in 0..3 {
        failing_turn(&window, cx);
        assert!(shown(&mut window, "recovery-error").is_none(), "no success");
    }

    std::fs::remove_file(&folder).unwrap();
    for _ in 0..2 {
        turn(&window, cx);
    }
    // A folder in the copy's place cannot be written over, on every system.
    let copy = only(&folder);
    std::fs::remove_file(&copy).unwrap();
    std::fs::create_dir(&copy).unwrap();
    draw_box(&mut window);
    for _ in 0..2 {
        failing_turn(&window, cx);
    }
    assert!(shown(&mut window, "recovery-error").is_some(), "not said");
}

#[gpui_kit::test]
fn a_system_that_names_no_folder_is_said_too(cx: &mut TestAppContext) {
    let mut window = window_in(cx, None, None);
    draw(&mut window);
    for _ in 0..2 {
        failing_turn(&window, cx);
    }
    assert_eq!(
        label(&mut window, "recovery-error"),
        "Placemat cannot keep recovery copies: this system names no folder for them. Save often \
         until this is fixed."
    );
}

#[gpui_kit::test]
fn a_failure_that_a_save_settled_is_not_said(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    block(&folder);
    let mut window = window(cx, &folder, None);
    draw(&mut window);
    failing_turn(&window, cx);
    crate::recovery_untitled::save_new(&mut window, cx, &dir.path().join("new.board"));
    for _ in 0..2 {
        failing_turn(&window, cx);
    }
    assert!(shown(&mut window, "recovery-error").is_none());
}
