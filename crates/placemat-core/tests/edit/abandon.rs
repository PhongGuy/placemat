//! Abandoning a gesture on focus loss, and releases far outside the canvas.

use placemat_core::board::write;
use placemat_core::edit::{Button, Document, Edit, Effect, Pointer, ToolKind};

use crate::create::{apply, empty, feed, left, middle, mv, tools, up};
use crate::util::{board_of, doc, filled, sel};

fn two_filled() -> Document {
    doc(&board_of(vec![
        filled("a", "a1", 0, 0),
        filled("b", "a2", 300, 0),
    ]))
}

#[test]
fn abandon_when_idle_changes_nothing() {
    let (mut d, mut t) = (two_filled(), tools());
    feed(&mut t, &mut d, left(100.0, 50.0), 1.0);
    feed(&mut t, &mut d, up(100.0, 50.0), 1.0);
    assert_eq!(d.selection(), &sel(&["a"]));
    assert_eq!(t.abandon(&d), Effect::None);
    assert_eq!(
        d.selection(),
        &sel(&["a"]),
        "abandon is not escape: the selection stays"
    );
    assert_eq!(t.active(), ToolKind::Select);

    let picked = t.set(ToolKind::Rect, &d);
    apply(&mut d, &picked);
    assert_eq!(t.abandon(&d), Effect::None);
    assert_eq!(
        t.active(),
        ToolKind::Rect,
        "an idle creation tool stays picked"
    );
}

#[test]
fn abandon_mid_move_commits_nothing_and_drops_the_preview() {
    let (mut d, mut t) = (two_filled(), tools());
    let before = write(d.board()).unwrap();
    feed(&mut t, &mut d, left(100.0, 50.0), 1.0);
    feed(&mut t, &mut d, mv(160.0, 50.0, false), 1.0);
    assert!(t.preview().is_some());
    assert_eq!(t.abandon(&d), Effect::Redraw);
    assert!(t.is_idle());
    assert_eq!(t.preview(), None);
    assert_eq!(d.selection(), &sel(&["a"]));
    assert_eq!(write(d.board()).unwrap(), before, "nothing moved");
    assert_eq!(feed(&mut t, &mut d, up(160.0, 50.0), 1.0), Effect::None);
}

#[test]
fn abandon_mid_draw_keeps_the_tool_and_adds_nothing() {
    let (mut d, mut t) = (empty(), tools());
    let picked = t.set(ToolKind::Rect, &d);
    apply(&mut d, &picked);
    feed(&mut t, &mut d, left(10.0, 10.0), 1.0);
    feed(&mut t, &mut d, mv(200.0, 150.0, false), 1.0);
    assert!(t.draft().is_some());
    assert_eq!(t.abandon(&d), Effect::Redraw);
    assert!(t.is_idle());
    assert!(t.draft().is_none());
    assert_eq!(t.active(), ToolKind::Rect);
    assert_eq!(d.board().elements().count(), 0);
}

#[test]
fn abandon_mid_pan_ends_it() {
    let (mut d, mut t) = (two_filled(), tools());
    feed(&mut t, &mut d, middle(50.0, 50.0), 1.0);
    feed(&mut t, &mut d, mv(80.0, 80.0, false), 1.0);
    assert!(!t.is_idle());
    assert_eq!(t.abandon(&d), Effect::None, "a pan has no preview to drop");
    assert!(t.is_idle());
    let release = Pointer::Up {
        at: (80.0, 80.0),
        button: Button::Middle,
    };
    assert_eq!(feed(&mut t, &mut d, release, 1.0), Effect::None);
}

#[test]
fn a_move_released_far_outside_the_canvas_commits_there() {
    let (mut d, mut t) = (two_filled(), tools());
    feed(&mut t, &mut d, left(100.0, 50.0), 1.0);
    feed(&mut t, &mut d, mv(-900.0, -700.0, false), 1.0);
    let done = feed(&mut t, &mut d, up(-900.0, -700.0), 1.0);
    let Effect::Commit(Edit::Translate { dx, dy, .. }) = done else {
        panic!("expected a translate commit, got {done:?}");
    };
    assert_eq!((dx, dy), (-1000, -750), "unclamped");
}

#[test]
fn a_drawing_released_far_outside_the_canvas_commits_there() {
    let (mut d, mut t) = (empty(), tools());
    let picked = t.set(ToolKind::Rect, &d);
    apply(&mut d, &picked);
    feed(&mut t, &mut d, left(10.0, 10.0), 1.0);
    feed(&mut t, &mut d, mv(-500.0, 5000.0, false), 1.0);
    let done = feed(&mut t, &mut d, up(-500.0, 5000.0), 1.0);
    assert!(
        matches!(done, Effect::Commit(Edit::Insert { .. })),
        "{done:?}"
    );
    assert_eq!(t.active(), ToolKind::Select);
}

#[test]
fn a_release_of_the_other_button_does_not_end_a_drag() {
    let (mut d, mut t) = (two_filled(), tools());
    feed(&mut t, &mut d, left(100.0, 50.0), 1.0);
    feed(&mut t, &mut d, mv(160.0, 50.0, false), 1.0);
    let other = Pointer::Up {
        at: (160.0, 50.0),
        button: Button::Middle,
    };
    assert_eq!(feed(&mut t, &mut d, other, 1.0), Effect::None);
    assert!(!t.is_idle(), "still dragging");
}
