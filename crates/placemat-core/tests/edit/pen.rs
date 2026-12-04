//! The pen: a drag commits one freedraw and the pen stays; Escape drops, abandon and a lost
//! release commit; none read-only.

use placemat_core::board::{Colour, Dash, Element, Kind, Path, Point, Stroke, write};
use placemat_core::edit::{Document, Edit, Effect, Pointer, StylePatch, ToolKind, Tools};

use crate::create::{apply, empty, feed, left, mv, tools, up};
use crate::util::{board_of, doc, doc_from_text, filled};

const RED: Colour = Colour::rgb(0xe0, 0x31, 0x31);

/// Picks the pen on `d`, applying the selection it clears.
pub fn pen(t: &mut Tools, d: &mut Document) {
    let picked = t.set(ToolKind::Pen, d);
    apply(d, &picked);
    assert_eq!(t.active(), ToolKind::Pen, "the pen was not picked");
}

/// Presses at the first point and moves through the rest at `zoom`, leaving the button down.
pub fn drag(t: &mut Tools, d: &mut Document, pts: &[(f64, f64)], zoom: f64) {
    feed(t, d, left(pts[0].0, pts[0].1), zoom);
    for p in &pts[1..] {
        feed(t, d, mv(p.0, p.1, false), zoom);
    }
}

/// `drag`, then a release at the last point; the release's effect.
pub fn stroke(t: &mut Tools, d: &mut Document, pts: &[(f64, f64)], zoom: f64) -> Effect {
    drag(t, d, pts, zoom);
    let last = pts[pts.len() - 1];
    feed(t, d, up(last.0, last.1), zoom)
}

/// The one element a commit inserts.
pub fn inserted(effect: &Effect) -> &Element {
    let Effect::Commit(Edit::Insert { elements }) = effect else {
        panic!("expected an insert, got {effect:?}");
    };
    assert_eq!(elements.len(), 1, "one element per stroke");
    &elements[0]
}

pub fn path(e: &Element) -> &Path {
    let Kind::Freedraw(p) = &e.kind else {
        panic!("not a freedraw: {:?}", e.kind);
    };
    p
}

fn straight() -> Vec<(f64, f64)> {
    (0..=100).map(|k| (10.0 + f64::from(k), 20.0)).collect()
}

#[test]
fn a_drag_commits_one_freedraw_and_the_pen_stays() {
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    let done = stroke(&mut t, &mut d, &straight(), 1.0);
    let e = inserted(&done);
    assert_eq!(path(e).at, Point::new(10, 20));
    assert_eq!(
        path(e).points,
        [Point::new(0, 0), Point::new(1000, 0)],
        "simplified to its ends"
    );
    assert_eq!(
        e.stroke,
        Stroke::default(),
        "default style: #1e1e1e, width 2, roughness 1, solid"
    );
    assert_eq!(t.active(), ToolKind::Pen, "the pen stays after a stroke");
    assert!(t.is_idle());
    assert_eq!(d.board().len(), 1);
    assert_eq!(d.history_len(), 1, "one stroke is one undo step");
}

#[test]
fn a_click_commits_a_dot() {
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    let done = stroke(&mut t, &mut d, &[(5.0, 5.0)], 1.0);
    assert_eq!(path(inserted(&done)).points, [Point::new(0, 0)]);
}

#[test]
fn a_press_on_a_shape_draws_over_it() {
    let mut d = doc(&board_of(vec![filled("a", "a1", 0, 0)]));
    let mut t = tools();
    pen(&mut t, &mut d);
    let done = stroke(&mut t, &mut d, &[(100.0, 50.0), (150.0, 60.0)], 1.0);
    inserted(&done);
    assert_eq!(d.board().len(), 2);
}

#[test]
fn the_pen_writes_colour_and_width_but_default_roughness_and_dash() {
    let (mut t, mut d) = (tools(), empty());
    let mut p = StylePatch::default();
    p.stroke_colour = Some(RED);
    p.width = Some(40);
    p.roughness = Some(0);
    p.dash = Some(Dash::Dotted);
    t.restyle(&p);
    pen(&mut t, &mut d);
    let s = inserted(&stroke(&mut t, &mut d, &straight(), 1.0)).stroke;
    assert_eq!((s.colour, s.width), (RED, 40));
    assert_eq!(
        (s.roughness, s.dash),
        (10, Dash::Solid),
        "shape style never leaks into ink"
    );
}

#[test]
fn escape_mid_stroke_drops_it_and_keeps_the_pen_then_returns_to_select() {
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    drag(&mut t, &mut d, &straight()[..50], 1.0);
    assert_eq!(t.escape(&d), Effect::Redraw);
    assert!(t.is_idle());
    assert_eq!(t.active(), ToolKind::Pen);
    assert_eq!(
        feed(&mut t, &mut d, up(60.0, 20.0), 1.0),
        Effect::None,
        "the release finds nothing"
    );
    assert!(d.board().is_empty());
    assert_eq!(t.escape(&d), Effect::Redraw);
    assert_eq!(t.active(), ToolKind::Select, "an idle pen leaves on Escape");
}

#[test]
fn abandon_mid_stroke_commits_what_was_drawn() {
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    drag(
        &mut t,
        &mut d,
        &[(0.0, 0.0), (50.0, 0.0), (50.0, 50.0)],
        2.0,
    );
    let done = t.abandon(&d);
    let e = inserted(&done);
    assert!(path(e).points.len() >= 2, "{:?}", path(e).points);
    assert_eq!(path(e).points[0], Point::new(0, 0));
    apply(&mut d, &done);
    assert!(t.is_idle());
    assert_eq!(t.active(), ToolKind::Pen);
    assert_eq!(d.board().len(), 1);
}

#[test]
fn a_lost_release_commits_what_was_drawn() {
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    drag(&mut t, &mut d, &straight()[..50], 1.0);
    let lost = Pointer::Move {
        at: (300.0, 300.0),
        held: false,
        shift: false,
        no_bind: false,
    };
    let done = feed(&mut t, &mut d, lost, 1.0);
    let e = inserted(&done);
    let last = *path(e).points.last().unwrap();
    assert!(
        last.x < 600 && last.y == 0,
        "the point where nothing was held is not drawn: {last:?}"
    );
    assert!(t.is_idle());
    assert_eq!(d.board().len(), 1);
}

#[test]
fn picking_another_tool_mid_stroke_is_refused() {
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    drag(&mut t, &mut d, &straight()[..10], 1.0);
    assert_eq!(t.set(ToolKind::Rect, &d), Effect::None);
    assert_eq!(t.active(), ToolKind::Pen);
}

#[test]
fn a_read_only_board_has_no_pen() {
    let text = write(empty().board())
        .unwrap()
        .replacen("version=0", "version=1", 1);
    let d = doc_from_text(&text);
    assert!(d.is_read_only());
    let mut t = tools();
    assert_eq!(t.set(ToolKind::Pen, &d), Effect::None);
    assert_eq!(t.active(), ToolKind::Select);
}

#[test]
fn a_double_click_with_the_pen_opens_nothing() {
    let mut d = doc(&board_of(vec![filled("a", "a1", 0, 0)]));
    let mut t = tools();
    pen(&mut t, &mut d);
    assert_eq!(t.double_click(&d, (100.0, 50.0), 1.0), Effect::None);
    assert_eq!(t.double_click(&d, (900.0, 900.0), 1.0), Effect::None);
}

#[test]
fn undo_takes_back_one_stroke() {
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    stroke(&mut t, &mut d, &straight(), 1.0);
    assert!(d.undo(&crate::util::STUB));
    assert!(d.board().is_empty());
}
