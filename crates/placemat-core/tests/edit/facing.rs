//! The sides an arrow between two elements leaves and enters by.

use placemat_core::board::{Anchor, ArrowEnd, Boxed, Element, Kind, Path, Point, Size, Text};
use placemat_core::edit::{Edit, facing_anchor, facing_anchors};

use crate::util::{STUB, arrow, board_of, doc, el, free, id, rect};

const LEFT: (u16, u16) = (0, 5_000);
const RIGHT: (u16, u16) = (10_000, 5_000);
const TOP: (u16, u16) = (5_000, 0);
const BOTTOM: (u16, u16) = (5_000, 10_000);

fn body(at: (i32, i32), size: (i32, i32)) -> Boxed {
    Boxed::new(Point::new(at.0, at.1), Size::new(size.0, size.1))
}

fn sized(i: &str, at: (i32, i32), size: (i32, i32)) -> Element {
    el(i, "a1", Kind::Rect(body(at, size)))
}

/// The `(from, to)` anchors as plain pairs.
fn facing(a: &Element, b: &Element) -> ((u16, u16), (u16, u16)) {
    let (from, to) = facing_anchors(a, b, &STUB).unwrap();
    ((from.x, from.y), (to.x, to.y))
}

#[test]
fn boxes_side_by_side_face_through_their_left_and_right_sides() {
    let (a, b) = (rect("a", "a1", 0, 0), rect("b", "a2", 400, 0));
    assert_eq!(facing(&a, &b), (RIGHT, LEFT));
    assert_eq!(facing(&b, &a), (LEFT, RIGHT));
}

#[test]
fn boxes_stacked_face_through_their_top_and_bottom_sides() {
    let (a, b) = (rect("a", "a1", 0, 0), rect("b", "a2", 0, 300));
    assert_eq!(facing(&a, &b), (BOTTOM, TOP));
    assert_eq!(facing(&b, &a), (TOP, BOTTOM));
}

#[test]
fn a_diagonal_takes_the_axis_with_the_larger_gap_and_a_tie_goes_horizontal() {
    let a = rect("a", "a1", 0, 0);
    // Gaps 100 across and 300 down.
    assert_eq!(facing(&a, &rect("b", "a2", 300, 400)), (BOTTOM, TOP));
    // Gaps 300 across and 50 down.
    assert_eq!(facing(&a, &rect("b", "a2", 500, 150)), (RIGHT, LEFT));
    // Gaps 100 and 100.
    assert_eq!(facing(&a, &rect("b", "a2", 300, 200)), (RIGHT, LEFT));
    // The same tie up and to the left.
    assert_eq!(facing(&a, &rect("b", "a2", -300, -200)), (LEFT, RIGHT));
}

#[test]
fn the_same_centre_goes_right_to_left() {
    let (a, b) = (rect("a", "a1", 0, 0), rect("b", "a2", 0, 0));
    assert_eq!(facing(&a, &b), (RIGHT, LEFT));
    // A smaller box sharing the centre (100, 50).
    assert_eq!(facing(&a, &sized("c", (90, 45), (20, 10))), (RIGHT, LEFT));
}

#[test]
fn a_box_inside_another_follows_the_centre_offset() {
    let a = rect("a", "a1", 0, 0);
    // Centre (160, 50): 60 to the right of the outer centre.
    assert_eq!(facing(&a, &sized("b", (150, 45), (20, 10))), (RIGHT, LEFT));
    // Centre (100, 85): 35 below it.
    assert_eq!(facing(&a, &sized("b", (90, 80), (20, 10))), (BOTTOM, TOP));
    // Centre (100, 15): 35 above it.
    assert_eq!(facing(&a, &sized("b", (90, 10), (20, 10))), (TOP, BOTTOM));
}

#[test]
fn overlapping_and_touching_boxes_follow_the_centre_offset() {
    let a = rect("a", "a1", 0, 0);
    // Overlapping with centres 50 apart on both axes: the tie goes horizontal.
    assert_eq!(facing(&a, &rect("b", "a2", 50, 50)), (RIGHT, LEFT));
    // Overlapping, 10 across and 60 down.
    assert_eq!(facing(&a, &rect("b", "a2", 10, 60)), (BOTTOM, TOP));
    // Sharing an edge: no gap, centres 200 apart across.
    assert_eq!(facing(&a, &rect("b", "a2", 200, 0)), (RIGHT, LEFT));
}

#[test]
fn every_bindable_kind_uses_the_same_sides() {
    let b = rect("b", "a2", 400, 0);
    for kind in [
        Kind::Rect(body((0, 0), (200, 100))),
        Kind::Ellipse(body((0, 0), (200, 100))),
        Kind::Diamond(body((0, 0), (200, 100))),
        // 40 by 25 with the stub measure.
        Kind::Text(Text::new(Point::new(0, 0), "abcd".to_owned())),
    ] {
        let a = el("a", "a1", kind);
        assert_eq!(facing(&a, &b), (RIGHT, LEFT), "{:?}", a.kind);
        assert_eq!(facing(&b, &a), (LEFT, RIGHT), "{:?}", a.kind);
    }
}

#[test]
fn a_stored_negative_size_mirrors_the_fraction() {
    // Stored from its bottom-right corner; it still covers (0, 0) to (200, 100).
    let a = sized("a", (200, 100), (-200, -100));
    assert_eq!(facing(&a, &rect("b", "a2", 400, 0)), (LEFT, LEFT));
    assert_eq!(facing(&a, &rect("b", "a2", 0, 300)), (TOP, TOP));
    assert_eq!(facing(&rect("b", "a2", 400, 0), &a), (LEFT, LEFT));
}

#[test]
fn unbindable_kinds_and_flat_boxes_have_no_facing_sides() {
    let o = Point::new(0, 0);
    let path = Path::new(o, vec![o, Point::new(1000, 0)]);
    let b = rect("b", "a2", 400, 0);
    for e in [
        el("x", "a1", Kind::Line(path.clone())),
        el("x", "a1", Kind::Freedraw(path)),
        arrow("x", "a1", free(0, 0), free(9, 9)),
        sized("x", (0, 0), (0, 100)),
        el("x", "a1", Kind::Text(Text::new(o, String::new()))),
    ] {
        assert!(facing_anchors(&e, &b, &STUB).is_none(), "{:?}", e.kind);
        assert!(facing_anchors(&b, &e, &STUB).is_none(), "{:?}", e.kind);
    }
}

#[test]
fn an_arrow_bound_at_the_facing_anchors_inserts() {
    let (a, b) = (rect("a", "a1", 0, 0), rect("b", "a2", 400, 0));
    let (from, to) = facing_anchors(&a, &b, &STUB).unwrap();
    let mut d = doc(&board_of(vec![a, b]));
    let end = |target: &str, anchor: Anchor| ArrowEnd::Bound {
        target: id(target),
        anchor,
    };
    let e = arrow("c", "a3", end("a", from), end("b", to));
    assert!(d.apply(Edit::Insert { elements: vec![e] }, &STUB).unwrap());
}

/// The side of `e` an arrow to the point `(x, y)` leaves by.
fn side(e: &Element, x: i32, y: i32) -> (u16, u16) {
    let anchor = facing_anchor(e, Point::new(x, y), &STUB).unwrap();
    (anchor.x, anchor.y)
}

#[test]
fn a_free_point_is_faced_by_the_side_nearest_it() {
    // A 200 by 100 box at the origin.
    let a = rect("a", "a1", 0, 0);
    assert_eq!(side(&a, 600, 50), RIGHT);
    assert_eq!(side(&a, -400, 50), LEFT);
    assert_eq!(side(&a, 100, -300), TOP);
    assert_eq!(side(&a, 100, 500), BOTTOM);
    // Gaps 100 across and 300 down, then the tie, which leaves by the right.
    assert_eq!(side(&a, 300, 400), BOTTOM);
    assert_eq!(side(&a, 300, 200), RIGHT);
    // A point inside the box goes by the larger centre offset.
    assert_eq!(side(&a, 20, 50), LEFT);
    assert_eq!(side(&a, 100, 90), BOTTOM);
}

#[test]
fn a_free_point_agrees_with_a_unit_box_there_and_a_flipped_box_keeps_its_frame() {
    let a = rect("a", "a1", 0, 0);
    for (x, y) in [(600, 50), (-400, 50), (100, -300), (300, 200), (20, 50)] {
        let unit = sized("p", (x, y), (1, 1));
        let (from, _) = facing_anchors(&a, &unit, &STUB).unwrap();
        assert_eq!(side(&a, x, y), (from.x, from.y), "({x}, {y})");
    }
    // A stored negative width mirrors the frame: the side toward larger x is the anchor 0.
    let flipped = sized("f", (200, 0), (-200, 100));
    assert_eq!(side(&flipped, 600, 50), LEFT);
}

#[test]
fn an_unbindable_target_faces_no_point() {
    let o = Point::new(0, 0);
    let path = Path::new(o, vec![o, Point::new(1000, 0)]);
    for e in [
        el("x", "a1", Kind::Line(path.clone())),
        el("x", "a1", Kind::Freedraw(path)),
        arrow("x", "a1", free(0, 0), free(9, 9)),
        sized("x", (0, 0), (0, 100)),
        el("x", "a1", Kind::Text(Text::new(o, String::new()))),
    ] {
        assert!(
            facing_anchor(&e, Point::new(500, 500), &STUB).is_none(),
            "{:?}",
            e.kind
        );
    }
}
