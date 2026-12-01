//! Drawing geometry: normalised boxes, Shift, clicks, the threshold, lines and arrows.

use placemat_core::board::{ArrowEnd, Heads, Kind, Limit, Point, Size};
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

/// Press points with a fraction, as the camera gives for a real drag, and where each rounds.
const FRACTIONAL: [((f64, f64), Point); 3] = [
    ((0.4, 0.6), Point::new(0, 1)),
    ((10.2, 20.7), Point::new(10, 21)),
    ((3.49, 3.51), Point::new(3, 4)),
];

#[test]
fn shift_keeps_a_box_square_from_a_fractional_press() {
    for (press, corner) in FRACTIONAL {
        let to = (press.0 + 120.3, press.1 + 40.0);
        assert_eq!(
            box_of(press, to, true),
            (corner, Size::new(120, 120)),
            "{press:?}"
        );
        assert_eq!(
            box_of(press, to, false).0,
            corner,
            "{press:?}: the press corner is where a drag without Shift puts it"
        );
        let back = (press.0 - 120.3, press.1 - 40.0);
        assert_eq!(
            box_of(press, back, true).1,
            Size::new(120, 120),
            "{press:?} up and left"
        );
    }
}

#[test]
fn a_box_without_shift_rounds_each_corner_from_a_fractional_press() {
    assert_eq!(
        box_of((0.4, 0.6), (120.7, 40.6), false),
        (Point::new(0, 1), Size::new(121, 40))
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
fn shift_keeps_a_line_on_its_angle_from_a_fractional_press() {
    for (press, corner) in FRACTIONAL {
        let (at, level) = line_points(press, (press.0 + 100.0, press.1 + 10.0), true);
        assert_eq!(at, corner, "{press:?}");
        assert_eq!(level[1], Point::new(1000, 0), "{press:?} level");
        let (_, diagonal) = line_points(press, (press.0 + 100.0, press.1 + 90.0), true);
        assert_eq!(diagonal[1].x, diagonal[1].y, "{press:?} at 45 degrees");
    }
}

#[test]
fn shift_keeps_an_arrow_on_its_angle_from_a_fractional_press() {
    for (press, corner) in FRACTIONAL {
        let (mut t, mut d) = (tools(), empty());
        let to = (press.0 + 100.0, press.1 + 90.0);
        draw(&mut t, &mut d, ToolKind::Arrow, press, to, true);
        let Kind::Arrow(a) = only(&d).kind else {
            panic!("not an arrow")
        };
        let (ArrowEnd::Free(from), ArrowEnd::Free(end)) = (a.from.clone(), a.to.clone()) else {
            panic!("bound ends: {a:?}")
        };
        assert_eq!(from, corner, "{press:?}");
        assert_eq!(end.x - from.x, end.y - from.y, "{press:?} at 45 degrees");
    }
}

#[test]
fn a_line_without_shift_rounds_each_end_from_a_fractional_press() {
    assert_eq!(
        line_points((0.4, 0.6), (100.7, 90.2), false),
        (
            Point::new(0, 1),
            vec![Point::new(0, 0), Point::new(1010, 890)]
        )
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
    assert!(matches!(effect, Effect::Refused(ref l) if l.limit == Limit::Order));
    assert!(t.is_idle());
    assert!(t.draft().is_none());
}

#[test]
fn a_refused_press_draws_nothing_from_the_rng() {
    // The same seeded rng for both: a refused press before the drawing must not shift it.
    let mut full = doc(&board_of(vec![rect("h", &"z".repeat(64), 0, 0)]));
    let mut t = tools();
    t.set(ToolKind::Rect, &full);
    let refused = feed(&mut t, &mut full, left(0.0, 0.0), 1.0);
    assert!(matches!(refused, Effect::Refused(_)), "{refused:?}");

    let mut d = empty();
    draw(
        &mut t,
        &mut d,
        ToolKind::Rect,
        (0.0, 0.0),
        (50.0, 50.0),
        false,
    );
    let (mut fresh, mut want) = (tools(), empty());
    draw(
        &mut fresh,
        &mut want,
        ToolKind::Rect,
        (0.0, 0.0),
        (50.0, 50.0),
        false,
    );
    let (got, want) = (only(&d), only(&want));
    assert_eq!((got.id, got.seed), (want.id, want.seed));
}

#[test]
fn shift_snaps_an_arrow_to_fifteen_degrees() {
    let (mut t, mut d) = (tools(), empty());
    draw(
        &mut t,
        &mut d,
        ToolKind::Arrow,
        (0.0, 0.0),
        (100.0, 30.0),
        true,
    );
    let Kind::Arrow(a) = only(&d).kind else {
        panic!("not an arrow")
    };
    // 16.7 degrees snaps to 15 and keeps the length, 104.4.
    assert_eq!(a.from, ArrowEnd::Free(Point::new(0, 0)));
    assert_eq!(a.to, ArrowEnd::Free(Point::new(101, 27)));
}

#[test]
fn shift_let_go_on_a_later_move_unconstrains_the_box() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Rect, &d);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    feed(&mut t, &mut d, mv(30.0, 90.0, true), 1.0);
    let Kind::Rect(square) = &t.draft().unwrap().kind else {
        panic!("not a rectangle")
    };
    assert_eq!(
        square.size,
        Size::new(90, 90),
        "squared while Shift is held"
    );
    feed(&mut t, &mut d, mv(30.0, 90.0, false), 1.0);
    feed(&mut t, &mut d, up(30.0, 90.0), 1.0);
    let b = boxed(&d);
    assert_eq!((b.at, b.size), (Point::new(0, 0), Size::new(30, 90)));
}

#[test]
fn a_line_dragged_back_to_the_start_makes_nothing_and_keeps_the_tool() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Line, &d);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    feed(&mut t, &mut d, mv(50.0, 0.0, false), 1.0);
    feed(&mut t, &mut d, mv(0.2, 0.3, false), 1.0);
    assert_eq!(feed(&mut t, &mut d, up(0.2, 0.3), 1.0), Effect::Redraw);
    assert_eq!(d.board().elements().count(), 0);
    assert_eq!(t.active(), ToolKind::Line);
}
