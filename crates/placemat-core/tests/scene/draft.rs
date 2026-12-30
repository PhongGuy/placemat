//! A draft is drawn exactly as the same element will be once committed.

use placemat_core::board::{
    Arrow, ArrowEnd, Board, Boxed, Element, ElementId, Kind, Loaded, Path, Point, Seed, Size, ZKey,
};
use placemat_core::edit::{Document, Edit};
use placemat_core::scene::{FixedAdvance, Op, Rect, Scene};

use crate::util::{everything, id, small_board};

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
            .flat_map(|set| set.ops())
            .flat_map(|op| match op {
                Op::Move(x, y) | Op::Line(x, y) => vec![x, y],
                Op::Cubic(c) => c.to_vec(),
                _ => vec![],
            });
        for v in coords {
            assert!(v.is_finite());
        }
    }
}

/// Every kind of element, its arrows bound: a draft given an element's rank shows as that element
/// does in the whole board.
#[test]
fn a_draft_shows_as_its_committed_element() {
    let mut r = fastrand::Rng::with_seed(472);
    for n in 0..20 {
        let board = small_board(&mut r);
        let scene = Scene::build(&board, &STUB);
        for v in scene.visible(everything()) {
            let draft = Scene::draft(board.get(v.id).unwrap(), &board, &STUB);
            let shown = draft.visible(v.id, v.rank);
            assert_eq!((shown.id, shown.rank), (v.id, v.rank), "board {n}");
            assert_eq!(shown.bounds, v.bounds, "board {n} {}", v.id);
            assert_eq!(shown.origin, v.origin, "board {n} {}", v.id);
            assert_eq!(shown.geometry, v.geometry, "board {n} {}", v.id);
            assert!(shown.fill.is_none(), "a draft holds its own fill lines");
        }
    }
}

#[test]
fn an_elements_rank_is_its_place_in_paint_order_through_edits() {
    let mut r = fastrand::Rng::with_seed(473);
    let mut loaded = Loaded::empty();
    loaded.board = small_board(&mut r);
    let scene = Scene::outline(&loaded.board, &STUB);
    let mut doc = Document::new(loaded, scene);
    let check = |doc: &Document| {
        let order: Vec<_> = doc.board().paint_order().map(|e| e.id.clone()).collect();
        for (n, id) in order.iter().enumerate() {
            assert_eq!(doc.scene().rank(id), u32::try_from(n).ok(), "{id}");
        }
        order
    };
    let order = check(&doc);
    assert!(order.len() > 2, "{} elements", order.len());
    let gone = order[order.len() / 2].clone();
    let ids = vec![gone.clone()];
    assert!(doc.apply(Edit::Delete { ids }, &STUB).unwrap());
    check(&doc);
    assert_eq!(doc.scene().rank(&gone), None);
    let mut e = element(Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(9, 9))));
    e.id = id("under");
    e.z = ZKey::new("Zz").unwrap();
    let elements = vec![e];
    assert!(doc.apply(Edit::Insert { elements }, &STUB).unwrap());
    let order = check(&doc);
    assert_eq!(doc.scene().rank(&id("under")), Some(0), "{order:?}");
}
