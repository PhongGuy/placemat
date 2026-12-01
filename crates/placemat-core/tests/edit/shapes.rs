//! Drawing geometry: normalised boxes, Shift, clicks, the threshold, lines and arrows.

use placemat_core::board::{ArrowEnd, Heads, Kind, Point, Size};
use placemat_core::edit::{Effect, ToolKind};

use crate::create::{boxed, draw, empty, feed, left, mv, only, tools, up};
use crate::util::{board_of, doc, rect};

fn box_of(from: (f64, f64), to: (f64, f64), shift: bool) -> (Point, Size) {
    let (mut t, mut d) = (tools(), empty());
    draw(&mut t, &mut d, ToolKind::Rect, from, to, shift);
    let b = boxed(&d);
    (b.at, b.size)
}

#[test]
fn a_drag_in_any_direction_normalises_to_top_left() {
    let want = (Point::new(40, 70), Size::new(60, 30));
    assert_eq!(box_of((40.0, 70.0), (100.0, 100.0), false), want);
    assert_eq!(box_of((100.0, 100.0), (40.0, 70.0), false), want);
    assert_eq!(box_of((100.0, 70.0), (40.0, 100.0), false), want);
    assert_eq!(box_of((40.0, 100.0), (100.0, 70.0), false), want);
}

#[test]
fn a_flat_drag_keeps_a_side_of_one() {
    assert_eq!(
        box_of((0.0, 0.0), (50.0, 0.2), false),
        (Point::new(0, 0), Size::new(50, 1))
    );
}

#[test]
fn shift_squares_a_box_from_the_press_corner() {
    assert_eq!(
        box_of((100.0, 100.0), (40.0, 80.0), true),
        (Point::new(40, 40), Size::new(60, 60))
    );
    assert_eq!(
        box_of((0.0, 0.0), (30.0, 90.0), true),
        (Point::new(0, 0), Size::new(90, 90))
    );
}

#[test]
fn a_click_makes_a_default_box_centred_on_it() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Ellipse, &d);
    feed(&mut t, &mut d, left(500.0, 500.0), 1.0);
    assert!(matches!(
        feed(&mut t, &mut d, up(500.0, 500.0), 1.0),
        Effect::Commit(_)
    ));
    let b = boxed(&d);
    assert_eq!((b.at, b.size), (Point::new(450, 450), Size::new(100, 100)));
    assert_eq!(t.active(), ToolKind::Select);
}

#[test]
fn a_move_under_the_threshold_is_still_a_click() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Rect, &d);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    feed(&mut t, &mut d, mv(2.0, 2.0, false), 1.0);
    feed(&mut t, &mut d, up(2.0, 2.0), 1.0);
    let b = boxed(&d);
    assert_eq!((b.at, b.size), (Point::new(-50, -50), Size::new(100, 100)));
}

#[test]
fn the_threshold_is_in_screen_pixels() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Rect, &d);
    feed(&mut t, &mut d, left(0.0, 0.0), 4.0);
    feed(&mut t, &mut d, mv(2.0, 3.0, false), 4.0);
    feed(&mut t, &mut d, up(2.0, 3.0), 4.0);
    let b = boxed(&d);
    assert_eq!((b.at, b.size), (Point::new(0, 0), Size::new(2, 3)));
}

#[test]
fn a_drag_back_to_the_start_makes_nothing_and_keeps_the_tool() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Rect, &d);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    feed(&mut t, &mut d, mv(50.0, 0.0, false), 1.0);
    feed(&mut t, &mut d, mv(0.2, 0.3, false), 1.0);
    assert_eq!(feed(&mut t, &mut d, up(0.2, 0.3), 1.0), Effect::Redraw);
    assert_eq!(d.board().elements().count(), 0);
    assert_eq!(t.active(), ToolKind::Rect);
}

fn line_points(from: (f64, f64), to: (f64, f64), shift: bool) -> (Point, Vec<Point>) {
    let (mut t, mut d) = (tools(), empty());
    draw(&mut t, &mut d, ToolKind::Line, from, to, shift);
    let Kind::Line(p) = only(&d).kind else {
        panic!("not a line")
    };
    (p.at, p.points)
}

#[test]
fn a_line_is_two_points_in_tenths_from_the_press() {
    assert_eq!(
        line_points((10.0, 10.0), (110.0, 60.0), false),
        (
            Point::new(10, 10),
            vec![Point::new(0, 0), Point::new(1000, 500)]
        )
    );
    assert_eq!(
        line_points((100.0, 100.0), (40.0, 70.0), false),
        (
            Point::new(100, 100),
            vec![Point::new(0, 0), Point::new(-600, -300)]
        )
    );
}

#[test]
fn shift_snaps_a_line_to_fifteen_degrees() {
    assert_eq!(
        line_points((0.0, 0.0), (100.0, 10.0), true).1,
        vec![Point::new(0, 0), Point::new(1000, 0)]
    );
    assert_eq!(
        line_points((0.0, 0.0), (100.0, 90.0), true).1,
        vec![Point::new(0, 0), Point::new(950, 950)]
    );
}

#[test]
fn an_arrow_has_two_free_ends_and_the_default_heads() {
    let (mut t, mut d) = (tools(), empty());
    draw(
        &mut t,
        &mut d,
        ToolKind::Arrow,
        (10.0, 10.0),
        (110.0, 60.0),
        false,
    );
    let Kind::Arrow(a) = only(&d).kind else {
        panic!("not an arrow")
    };
    assert_eq!(a.from, ArrowEnd::Free(Point::new(10, 10)));
    assert_eq!(a.to, ArrowEnd::Free(Point::new(110, 60)));
    assert_eq!(a.heads, Heads::default());
}

#[test]
fn a_click_with_the_line_or_arrow_tool_makes_nothing() {
    for kind in [ToolKind::Line, ToolKind::Arrow] {
        let (mut t, mut d) = (tools(), empty());
        t.set(kind, &d);
        feed(&mut t, &mut d, left(30.0, 30.0), 1.0);
        assert_eq!(feed(&mut t, &mut d, up(30.0, 30.0), 1.0), Effect::Redraw);
        assert_eq!(d.board().elements().count(), 0);
        assert_eq!(t.active(), kind);
    }
}

#[test]
fn a_board_with_no_key_left_refuses_the_press() {
    let mut d = doc(&board_of(vec![rect("h", &"z".repeat(64), 0, 0)]));
    let mut t = tools();
    t.set(ToolKind::Rect, &d);
    let effect = feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    assert!(matches!(effect, Effect::Refused(ref l) if l.limit == "range"));
    assert!(t.is_idle());
    assert!(t.draft().is_none());
}
