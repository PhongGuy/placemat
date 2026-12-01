//! A draft is drawn exactly as the same element will be once committed.

use placemat_core::board::{
    Arrow, ArrowEnd, Board, Boxed, Element, ElementId, Kind, Path, Point, Seed, Size, ZKey,
};
use placemat_core::scene::{FixedAdvance, Op, Rect, Scene};

const STUB: FixedAdvance = FixedAdvance::new(0.5, 1.25);

fn element(kind: Kind) -> Element {
    Element::new(
        ElementId::new("draft1").unwrap(),
        Seed::new(42).unwrap(),
        ZKey::new("a1").unwrap(),
        kind,
    )
}

fn committed(e: &Element) -> (Rect, (f64, f64), placemat_core::scene::Geometry) {
    let mut board = Board::new();
    board.insert(e.clone()).unwrap();
    let scene = Scene::build(&board, &STUB);
    let v = scene
        .visible(Rect::new(-1e6, -1e6, 1e6, 1e6))
        .next()
        .unwrap();
    (v.bounds, v.origin, v.geometry.clone())
}

#[test]
fn a_draft_box_matches_its_committed_geometry() {
    let e = element(Kind::Rect(Boxed::new(
        Point::new(10, 20),
        Size::new(100, 50),
    )));
    let draft = Scene::draft(&e, &Board::new(), &STUB);
    let (bounds, origin, geometry) = committed(&e);
    assert_eq!(draft.bounds, bounds);
    assert_eq!(draft.origin, origin);
    assert_eq!(draft.geometry, geometry);
    assert!(!draft.geometry.fallback);
    assert!(!draft.geometry.rough.is_empty());
}

#[test]
fn a_draft_arrow_matches_its_committed_geometry() {
    let e = element(Kind::Arrow(Arrow::new(
        ArrowEnd::Free(Point::new(15, 25)),
        ArrowEnd::Free(Point::new(135, 65)),
    )));
    let draft = Scene::draft(&e, &Board::new(), &STUB);
    let (bounds, origin, geometry) = committed(&e);
    assert_eq!(draft.bounds, bounds);
    assert_eq!(draft.origin, origin);
    assert_eq!(draft.geometry, geometry);
}

// A line or arrow pressed but not yet dragged is a zero-length path; it must still yield
// finite geometry rather than a panic or NaN.
#[test]
fn a_zero_length_line_or_arrow_draft_stays_finite() {
    let p = Point::new(30, 40);
    for kind in [
        Kind::Line(Path::new(p, vec![Point::new(0, 0); 2])),
        Kind::Arrow(Arrow::new(ArrowEnd::Free(p), ArrowEnd::Free(p))),
    ] {
        let draft = Scene::draft(&element(kind), &Board::new(), &STUB);
        let b = draft.bounds;
        assert!([b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()));
        assert!(draft.origin.0.is_finite() && draft.origin.1.is_finite());
        let coords = draft
            .geometry
            .rough
            .iter()
            .chain(&draft.geometry.outline)
            .flat_map(|set| &set.ops)
            .flat_map(|op| match *op {
                Op::Move(x, y) | Op::Line(x, y) => vec![x, y],
                Op::Cubic(c) => c.to_vec(),
                _ => vec![],
            });
        for v in coords {
            assert!(v.is_finite());
        }
    }
}
