//! The tools dispatcher and drawing boxes: one gesture owner, a draft, one Insert, back to Select.

use placemat_core::board::{Board, Boxed, Fill, Kind, Limit, Point, Rng, Size, Stroke, write};
use placemat_core::edit::{
    Button, Document, Edit, EditError, Effect, Pointer, Selection, ToolKind, Tools,
};

use crate::util::{STUB, board_of, doc, doc_from_text, filled, rect, sel};

pub fn left(x: f64, y: f64) -> Pointer {
    Pointer::Down {
        at: (x, y),
        button: Button::Left,
        shift: false,
        no_bind: false,
    }
}
pub fn middle(x: f64, y: f64) -> Pointer {
    Pointer::Down {
        at: (x, y),
        button: Button::Middle,
        shift: false,
        no_bind: false,
    }
}
pub fn mv(x: f64, y: f64, shift: bool) -> Pointer {
    Pointer::Move {
        at: (x, y),
        held: true,
        shift,
        no_bind: false,
    }
}
/// A left press with the no-bind key held.
pub fn left_unbound(x: f64, y: f64) -> Pointer {
    Pointer::Down {
        at: (x, y),
        button: Button::Left,
        shift: false,
        no_bind: true,
    }
}
/// A held move with the no-bind key held.
pub fn mv_unbound(x: f64, y: f64) -> Pointer {
    Pointer::Move {
        at: (x, y),
        held: true,
        shift: false,
        no_bind: true,
    }
}
pub fn up(x: f64, y: f64) -> Pointer {
    Pointer::Up {
        at: (x, y),
        button: Button::Left,
    }
}
pub fn tools() -> Tools {
    Tools::new(Rng::seeded(7))
}
pub fn empty() -> Document {
    doc(&Board::new())
}

/// Feeds one event at `zoom` and applies Select and Commit effects, as the app does.
pub fn feed(t: &mut Tools, d: &mut Document, ev: Pointer, zoom: f64) -> Effect {
    let effect = t.pointer(d, ev, zoom, &STUB);
    apply(d, &effect);
    effect
}

pub fn apply(d: &mut Document, effect: &Effect) {
    if let Effect::Select(s) = effect {
        d.select(s.clone());
    }
    if let Effect::Commit(e) = effect {
        d.apply(e.clone(), &STUB).unwrap();
    }
}

/// Picks `kind`, then presses at `from`, moves to `to` (with `shift`) and releases there.
pub fn draw(
    t: &mut Tools,
    d: &mut Document,
    kind: ToolKind,
    from: (f64, f64),
    to: (f64, f64),
    shift: bool,
) -> Effect {
    let picked = t.set(kind, d);
    apply(d, &picked);
    feed(t, d, left(from.0, from.1), 1.0);
    feed(t, d, mv(to.0, to.1, shift), 1.0);
    feed(t, d, up(to.0, to.1), 1.0)
}

pub fn only(d: &Document) -> placemat_core::board::Element {
    let all: Vec<_> = d.board().elements().cloned().collect();
    assert_eq!(all.len(), 1, "expected exactly one element");
    all[0].clone()
}

pub fn boxed(d: &Document) -> Boxed {
    let kind = only(d).kind;
    if let Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) = &kind {
        return b.clone();
    }
    panic!("not a box: {kind:?}")
}

#[test]
fn a_rectangle_drag_commits_one_insert_and_returns_to_select() {
    let (mut t, mut d) = (tools(), empty());
    let effect = draw(
        &mut t,
        &mut d,
        ToolKind::Rect,
        (10.0, 20.0),
        (110.0, 70.0),
        false,
    );
    assert!(matches!(effect, Effect::Commit(Edit::Insert { ref elements }) if elements.len() == 1));
    let e = only(&d);
    assert!(matches!(e.kind, Kind::Rect(_)));
    let b = boxed(&d);
    assert_eq!((b.at, b.size), (Point::new(10, 20), Size::new(100, 50)));
    assert_eq!(b.fill, Fill::None);
    assert_eq!(e.stroke, Stroke::default());
    assert_eq!(e.z.as_str(), "a1");
    assert_eq!(d.selection(), &sel(&[e.id.as_str()]));
    assert_eq!(t.active(), ToolKind::Select);
    assert!(t.is_idle());
    assert!(t.draft().is_none());
    assert_eq!(d.history_len(), 1);
}

#[test]
fn each_box_tool_makes_its_own_kind() {
    for (kind, check) in [
        (
            ToolKind::Rect,
            (|k: &Kind| matches!(k, Kind::Rect(_))) as fn(&Kind) -> bool,
        ),
        (ToolKind::Ellipse, |k: &Kind| matches!(k, Kind::Ellipse(_))),
        (ToolKind::Diamond, |k: &Kind| matches!(k, Kind::Diamond(_))),
    ] {
        let (mut t, mut d) = (tools(), empty());
        draw(&mut t, &mut d, kind, (0.0, 0.0), (50.0, 40.0), false);
        assert!(check(&only(&d).kind), "{kind:?}");
    }
}

#[test]
fn a_second_shape_gets_a_new_id_seed_and_the_next_key() {
    let (mut t, mut d) = (tools(), empty());
    draw(
        &mut t,
        &mut d,
        ToolKind::Rect,
        (0.0, 0.0),
        (50.0, 50.0),
        false,
    );
    let first = only(&d);
    draw(
        &mut t,
        &mut d,
        ToolKind::Ellipse,
        (100.0, 0.0),
        (150.0, 50.0),
        false,
    );
    let second = d
        .board()
        .elements()
        .find(|e| e.id != first.id)
        .unwrap()
        .clone();
    assert_ne!(second.id, first.id);
    assert_ne!(second.seed, first.seed);
    assert_eq!(second.z.as_str(), "a2");
    assert_eq!(d.selection(), &sel(&[second.id.as_str()]));
}

#[test]
fn the_draft_carries_the_id_and_seed_that_commit() {
    let (mut t, mut d) = (tools(), empty());
    let picked = t.set(ToolKind::Rect, &d);
    apply(&mut d, &picked);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    assert_eq!(
        feed(&mut t, &mut d, mv(60.0, 30.0, false), 1.0),
        Effect::Redraw
    );
    let draft = t.draft().unwrap().clone();
    feed(&mut t, &mut d, up(60.0, 30.0), 1.0);
    assert_eq!(
        only(&d),
        draft,
        "the committed shape is the draft shown at release"
    );
}

#[test]
fn a_press_shows_no_draft_until_the_drag_passes_the_threshold() {
    for zoom in [1.0, 4.0] {
        let (mut t, mut d) = (tools(), empty());
        let picked = t.set(ToolKind::Rect, &d);
        apply(&mut d, &picked);
        feed(&mut t, &mut d, left(0.0, 0.0), zoom);
        assert!(
            t.draft().is_none(),
            "no draft after the press at zoom {zoom}"
        );
        // 3.9 screen pixels: under the 4 px threshold at either zoom.
        let under = 3.9 / zoom;
        feed(&mut t, &mut d, mv(under, 0.0, false), zoom);
        assert!(
            t.draft().is_none(),
            "no draft under the threshold at zoom {zoom}"
        );
        let past = 4.5 / zoom;
        feed(&mut t, &mut d, mv(past, 0.0, false), zoom);
        assert!(
            t.draft().is_some(),
            "a draft past the threshold at zoom {zoom}"
        );
    }
}

#[test]
fn a_click_with_the_rect_tool_still_commits_the_default_box() {
    let (mut t, mut d) = (tools(), empty());
    let picked = t.set(ToolKind::Rect, &d);
    apply(&mut d, &picked);
    feed(&mut t, &mut d, left(10.0, 10.0), 1.0);
    let effect = feed(&mut t, &mut d, up(10.0, 10.0), 1.0);
    // `feed` has applied the commit.
    assert!(matches!(effect, Effect::Commit(_)), "{effect:?}");
    assert!(matches!(only(&d).kind, Kind::Rect(_)));
}

#[test]
fn a_hover_move_with_no_gesture_does_nothing() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Rect, &d);
    let hover = Pointer::Move {
        at: (5.0, 5.0),
        held: false,
        shift: false,
        no_bind: false,
    };
    assert_eq!(feed(&mut t, &mut d, hover, 1.0), Effect::None);
}

#[test]
fn a_lost_release_drops_the_draft_and_commits_nothing() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Rect, &d);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    feed(&mut t, &mut d, mv(80.0, 80.0, false), 1.0);
    let lost = Pointer::Move {
        at: (90.0, 90.0),
        held: false,
        shift: false,
        no_bind: false,
    };
    assert_eq!(feed(&mut t, &mut d, lost, 1.0), Effect::Redraw);
    assert!(t.draft().is_none());
    assert!(t.is_idle());
    assert_eq!(d.board().elements().count(), 0);
    assert_eq!(t.active(), ToolKind::Rect);
}

#[test]
fn escape_drops_a_drawing_then_returns_an_idle_tool_to_select() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Ellipse, &d);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    feed(&mut t, &mut d, mv(80.0, 80.0, false), 1.0);
    assert_eq!(t.escape(&d), Effect::Redraw);
    assert!(t.draft().is_none());
    assert_eq!(t.active(), ToolKind::Ellipse);
    assert_eq!(t.escape(&d), Effect::Redraw);
    assert_eq!(t.active(), ToolKind::Select);
    assert_eq!(d.board().elements().count(), 0);
}

#[test]
fn escape_under_select_clears_the_selection() {
    let mut d = doc(&board_of(vec![filled("a", "a1", 0, 0)]));
    d.select(sel(&["a"]));
    let mut t = tools();
    assert_eq!(t.escape(&d), Effect::Select(Selection::default()));
}

#[test]
fn a_middle_drag_pans_under_a_creation_tool() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Rect, &d);
    feed(&mut t, &mut d, middle(0.0, 0.0), 1.0);
    assert!(matches!(
        feed(&mut t, &mut d, mv(10.0, 0.0, false), 1.0),
        Effect::Pan { .. }
    ));
    feed(
        &mut t,
        &mut d,
        Pointer::Up {
            at: (10.0, 0.0),
            button: Button::Middle,
        },
        1.0,
    );
    assert!(t.is_idle());
    assert_eq!(t.active(), ToolKind::Rect);
    assert_eq!(d.board().elements().count(), 0);
}

#[test]
fn a_second_press_during_a_drawing_is_ignored() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Rect, &d);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    feed(&mut t, &mut d, mv(40.0, 40.0, false), 1.0);
    assert_eq!(feed(&mut t, &mut d, middle(40.0, 40.0), 1.0), Effect::None);
    feed(&mut t, &mut d, mv(50.0, 60.0, false), 1.0);
    feed(&mut t, &mut d, up(50.0, 60.0), 1.0);
    assert_eq!(boxed(&d).size, Size::new(50, 60));
}

#[test]
fn switching_tools_mid_gesture_is_ignored() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Rect, &d);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    assert_eq!(t.set(ToolKind::Ellipse, &d), Effect::None);
    assert_eq!(t.active(), ToolKind::Rect);
}

#[test]
fn picking_a_creation_tool_clears_the_selection_and_select_redraws() {
    let mut d = doc(&board_of(vec![filled("a", "a1", 0, 0)]));
    d.select(sel(&["a"]));
    let mut t = tools();
    assert_eq!(
        t.set(ToolKind::Diamond, &d),
        Effect::Select(Selection::default())
    );
    assert_eq!(t.active(), ToolKind::Diamond);
    assert_eq!(t.set(ToolKind::Diamond, &d), Effect::None);
    assert_eq!(t.set(ToolKind::Select, &d), Effect::Redraw);
    assert_eq!(t.active(), ToolKind::Select);
}

fn read_only() -> Document {
    let text = write(&board_of(vec![filled("a", "a1", 0, 0)]))
        .unwrap()
        .replacen("version=0", "version=1", 1);
    let d = doc_from_text(&text);
    assert!(d.is_read_only(), "a newer format version loads read-only");
    d
}

#[test]
fn a_read_only_board_refuses_creation_tools() {
    let d = read_only();
    let mut t = tools();
    assert_eq!(t.set(ToolKind::Rect, &d), Effect::None);
    assert_eq!(t.active(), ToolKind::Select);
}

#[test]
fn a_creation_press_on_a_read_only_board_draws_nothing() {
    let (mut t, writable) = (tools(), empty());
    t.set(ToolKind::Rect, &writable);
    let mut d = read_only();
    assert_eq!(feed(&mut t, &mut d, left(0.0, 0.0), 1.0), Effect::None);
    assert!(t.is_idle());
    assert!(t.draft().is_none());
}

#[test]
fn a_shape_wider_than_the_board_is_refused_as_out_of_range() {
    let (mut t, mut d) = (tools(), empty());
    let picked = t.set(ToolKind::Rect, &d);
    apply(&mut d, &picked);
    feed(&mut t, &mut d, left(-1.6e7, 0.0), 1.0);
    feed(&mut t, &mut d, mv(1.6e7, 0.0, false), 1.0);
    // `feed` unwraps a commit, so the release goes straight to the tools.
    let Effect::Commit(edit) = t.pointer(&d, up(1.6e7, 0.0), 1.0, &STUB) else {
        panic!("a drag commits an insert");
    };
    match d.apply(edit, &STUB) {
        Err(EditError::Limit(l)) => assert_eq!(l.limit, Limit::Range),
        other => panic!("expected a range refusal, got {other:?}"),
    }
}

#[test]
fn a_board_at_the_element_cap_refuses_the_new_shape() {
    let full: Vec<_> = (0..placemat_core::board::LIMITS.elements)
        .map(|i| rect(&format!("e{i}"), "a1", 0, 0))
        .collect();
    let mut d = doc(&board_of(full));
    let mut t = tools();
    let picked = t.set(ToolKind::Rect, &d);
    apply(&mut d, &picked);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    feed(&mut t, &mut d, mv(60.0, 30.0, false), 1.0);
    let Effect::Commit(edit) = t.pointer(&d, up(60.0, 30.0), 1.0, &STUB) else {
        panic!("a drag commits an insert");
    };
    match d.apply(edit, &STUB) {
        Err(EditError::Limit(l)) => assert_eq!(l.limit, Limit::Elements),
        other => panic!("expected an element-cap refusal, got {other:?}"),
    }
}

#[test]
fn a_middle_release_does_not_end_a_drawing() {
    let (mut t, mut d) = (tools(), empty());
    let picked = t.set(ToolKind::Rect, &d);
    apply(&mut d, &picked);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    feed(&mut t, &mut d, mv(60.0, 30.0, false), 1.0);
    let other = Pointer::Up {
        at: (60.0, 30.0),
        button: Button::Middle,
    };
    assert_eq!(feed(&mut t, &mut d, other, 1.0), Effect::None);
    assert!(t.draft().is_some(), "the drawing goes on");
    assert_eq!(d.board().elements().count(), 0);
    let done = feed(&mut t, &mut d, up(60.0, 30.0), 1.0);
    assert!(
        matches!(done, Effect::Commit(Edit::Insert { .. })),
        "{done:?}"
    );
    assert_eq!(boxed(&d).size, Size::new(60, 30));
}
