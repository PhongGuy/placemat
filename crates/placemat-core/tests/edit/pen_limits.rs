//! The pen against the board's point limits: no headroom refuses the press, little headroom
//! stops the stroke there.

use placemat_core::board::{Element, Kind, LIMITS, Limit, Path, Point};
use placemat_core::edit::{Document, Effect};

use crate::create::{empty, feed, left, tools};
use crate::pen::{inserted, path, pen, stroke};
use crate::util::{board_of, doc, el};

/// A document whose board has exactly `left` points of headroom: 24 full lines and one more.
fn with_headroom(left: usize) -> Document {
    let full = LIMITS.points_per_element;
    assert!(
        left <= full && LIMITS.points_total == 25 * full,
        "the limits moved"
    );
    let line = |i: String, n: usize| {
        el(
            &i,
            "a1",
            Kind::Line(Path::new(Point::new(0, 0), vec![Point::new(0, 0); n])),
        )
    };
    let mut lines: Vec<Element> = (0..24).map(|i| line(format!("l{i}"), full)).collect();
    lines.push(line("last".to_owned(), full - left));
    doc(&board_of(lines))
}

#[test]
fn a_board_without_two_points_of_headroom_refuses_the_press() {
    let mut d = with_headroom(1);
    let mut t = tools();
    pen(&mut t, &mut d);
    let refused = feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    let Effect::Refused(r) = refused else {
        panic!("expected a refusal, got {refused:?}");
    };
    assert_eq!(r.limit, Limit::PointsTotal);
    assert!(t.is_idle(), "a refused press starts nothing");

    // The refusal left the rng alone: the next stroke draws the seed a fresh pen draws first.
    let mut roomy = empty();
    let after = stroke(&mut t, &mut roomy, &[(0.0, 0.0)], 1.0);
    let (mut fresh_t, mut fresh_d) = (tools(), empty());
    pen(&mut fresh_t, &mut fresh_d);
    let first = stroke(&mut fresh_t, &mut fresh_d, &[(0.0, 0.0)], 1.0);
    assert_eq!(
        inserted(&after).seed,
        inserted(&first).seed,
        "the refused press moved the rng"
    );
}

#[test]
fn a_stroke_stops_at_the_board_headroom() {
    let mut d = with_headroom(10);
    let mut t = tools();
    pen(&mut t, &mut d);
    let zigzag: Vec<(f64, f64)> = (0..50)
        .map(|k| (f64::from(k) * 10.0, if k % 2 == 0 { 0.0 } else { 20.0 }))
        .collect();
    let done = stroke(&mut t, &mut d, &zigzag, 1.0);
    let n = path(inserted(&done)).points.len();
    assert!((2..=10).contains(&n), "{n} points within a headroom of 10");
    assert_eq!(d.board().points_left(), 10 - n, "the insert fitted");
}
