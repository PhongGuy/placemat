//! Choosing a bind target: the topmost bindable shape near or under the pointer, and its anchor.

use placemat_core::board::{Anchor, Boxed, Kind, Path, Point, Size, Text};
use placemat_core::edit::{BIND_DISTANCE_PX, Document, bind_target};

use crate::util::{STUB, arrow, board_of, doc, el, free, id, rect};

fn hit(d: &Document, at: (f64, f64), zoom: f64, skip: &[&str]) -> Option<(String, Anchor)> {
    let skip: Vec<_> = skip.iter().map(|s| id(s)).collect();
    bind_target(d, at, zoom, &skip, &STUB).map(|(t, a)| (t.as_str().to_owned(), a))
}

fn on(t: &str, x: u16, y: u16) -> Option<(String, Anchor)> {
    Some((t.to_owned(), Anchor::new(x, y)))
}

/// a over 0..200 and b over 100..300, both 0..100 high, b painted above a.
fn overlapping() -> Document {
    doc(&board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 100, 0),
    ]))
}

#[test]
fn the_topmost_shape_wins_and_a_skip_reveals_the_one_beneath() {
    let d = overlapping();
    assert_eq!(hit(&d, (150.0, 30.0), 1.0, &[]), on("b", 0, 3_000));
    assert_eq!(hit(&d, (150.0, 30.0), 1.0, &["b"]), on("a", 10_000, 3_000));
}

#[test]
fn a_shape_binds_within_fifteen_screen_pixels() {
    assert_eq!(BIND_DISTANCE_PX, 15.0);
    let d = overlapping();
    assert_eq!(hit(&d, (-14.0, 50.0), 1.0, &[]), on("a", 0, 5_000));
    assert_eq!(hit(&d, (-16.0, 50.0), 1.0, &[]), None);
    assert_eq!(hit(&d, (-7.0, 50.0), 2.0, &[]), on("a", 0, 5_000));
    assert_eq!(hit(&d, (-8.0, 50.0), 2.0, &[]), None);
    assert_eq!(hit(&d, (-3.0, -4.0), 1.0, &[]), on("a", 0, 0));
    assert_eq!(hit(&d, (500.0, 500.0), 1.0, &[]), None);
}

#[test]
fn ellipses_diamonds_negative_boxes_and_text_bind() {
    let body = || Boxed::new(Point::new(0, 0), Size::new(200, 100));
    let e = doc(&board_of(vec![el("e", "a1", Kind::Ellipse(body()))]));
    assert_eq!(hit(&e, (210.0, 50.0), 1.0, &[]), on("e", 10_000, 5_000));
    let d = doc(&board_of(vec![el("d", "a1", Kind::Diamond(body()))]));
    assert_eq!(hit(&d, (100.0, -10.0), 1.0, &[]), on("d", 5_000, 0));
    let flipped = Boxed::new(Point::new(200, 100), Size::new(-200, -100));
    let n = doc(&board_of(vec![el("n", "a1", Kind::Rect(flipped))]));
    assert_eq!(hit(&n, (-10.0, 50.0), 1.0, &[]), on("n", 10_000, 5_000));
    let mut t = Text::new(Point::new(0, 0), "abcd".to_owned());
    t.font.size = 200;
    let t = doc(&board_of(vec![el("t", "a1", Kind::Text(t))]));
    assert_eq!(hit(&t, (50.0, 12.5), 1.0, &[]), on("t", 10_000, 5_000));
}

#[test]
fn lines_arrows_freehand_and_flat_shapes_never_bind() {
    let o = Point::new(0, 0);
    let d = doc(&board_of(vec![
        el(
            "l",
            "a1",
            Kind::Line(Path::new(o, vec![o, Point::new(1000, 0)])),
        ),
        arrow("w", "a2", free(0, 20), free(100, 20)),
        el(
            "f",
            "a3",
            Kind::Freedraw(Path::new(o, vec![o, Point::new(1000, 100)])),
        ),
        el(
            "z",
            "a4",
            Kind::Rect(Boxed::new(Point::new(50, 0), Size::new(0, 100))),
        ),
    ]));
    assert_eq!(hit(&d, (50.0, 10.0), 1.0, &[]), None);
}
