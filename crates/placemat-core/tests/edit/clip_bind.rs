//! Pasted bindings: remapped inside the set, freed where the insert would refuse them, and a
//! paste past the element limit refused whole.

use placemat_core::board::{
    ArrowEnd, Board, Element, ElementId, Kind, LIMITS, Limit, Loaded, Point, Rng, VERSION, write,
};
use placemat_core::edit::clip::parse;
use placemat_core::edit::{Document, EditError};
use placemat_core::scene::Scene;

use crate::clip_copy::{linked, qualified};
use crate::clip_paste::{at, elements, pasted};
use crate::util::{STUB, arrow, board_of, bound, doc, el, free, in_block, rect, text};

/// The new id of the rect pasted at (x, y).
fn rect_at(list: &[Element], x: i32, y: i32) -> ElementId {
    list.iter()
        .find(|e| at(e) == Some(Point::new(x, y)))
        .unwrap()
        .id
        .clone()
}

/// The ends of the only arrow in `list`.
fn arrow_ends(list: &[Element]) -> (ArrowEnd, ArrowEnd) {
    let a = list
        .iter()
        .find_map(|e| {
            if let Kind::Arrow(a) = &e.kind {
                Some(a)
            } else {
                None
            }
        })
        .unwrap();
    (a.from.clone(), a.to.clone())
}

#[test]
fn an_arrow_bound_to_copied_shapes_stays_bound_to_their_new_ids() {
    let list = pasted(&write(&linked()).unwrap(), &Board::new());
    let (a, b) = (rect_at(&list, 0, 0), rect_at(&list, 400, 0));
    assert_eq!(
        arrow_ends(&list),
        (
            bound(a.as_str(), 10_000, 5_000),
            bound(b.as_str(), 0, 5_000)
        )
    );
}

/// Arrow x bound from a keyed node no Placemat knows to a free point.
pub(crate) fn bound_to_unknown() -> String {
    format!(
        "placemat-board version={VERSION}\n\nwidget \"w\" {{\n    x 1\n}}\n\n{}",
        write(&board_of(vec![arrow(
            "x",
            "a1",
            bound("w", 0, 0),
            free(90, 40)
        )]))
        .unwrap()
        .split_once('\n')
        .unwrap()
        .1
        .trim_start()
    )
}

#[test]
fn an_end_bound_to_an_unknown_node_is_freed_at_the_origin() {
    let list = pasted(&bound_to_unknown(), &Board::new());
    assert_eq!(list.len(), 1, "the unknown node is not pasted");
    assert_eq!(
        arrow_ends(&list),
        (ArrowEnd::Free(Point::new(0, 0)), free(90, 40))
    );
}

#[test]
fn an_end_bound_to_an_arrow_or_to_itself_is_freed() {
    let src = board_of(vec![
        rect("a", "a1", 0, 0),
        arrow("x", "a2", bound("a", 10_000, 5_000), free(600, 50)),
        arrow("y", "a3", bound("x", 0, 0), bound("y", 0, 0)),
    ]);
    let list = pasted(&write(&src).unwrap(), &Board::new());
    let y = list.iter().find(|e| e.z.as_str() == "a3").unwrap();
    let Kind::Arrow(a) = &y.kind else {
        panic!("y is not an arrow")
    };
    assert!(matches!(a.from, ArrowEnd::Free(_)), "{:?}", a.from);
    assert!(matches!(a.to, ArrowEnd::Free(_)), "{:?}", a.to);
    let x = list.iter().find(|e| e.z.as_str() == "a2").unwrap();
    let Kind::Arrow(xa) = &x.kind else {
        panic!("x is not an arrow")
    };
    assert_eq!(xa.from, bound(rect_at(&list, 0, 0).as_str(), 10_000, 5_000));
}

#[test]
fn both_ends_on_one_target_free_only_the_to_end() {
    let src = board_of(vec![
        rect("a", "a1", 0, 0),
        arrow("x", "a2", bound("a", 10_000, 5_000), bound("a", 0, 5_000)),
    ]);
    let list = pasted(&write(&src).unwrap(), &Board::new());
    let a = rect_at(&list, 0, 0);
    assert_eq!(
        arrow_ends(&list),
        (
            bound(a.as_str(), 10_000, 5_000),
            ArrowEnd::Free(Point::new(5, 50))
        )
    );
}

#[test]
fn a_remapped_end_keeps_its_qualifiers() {
    let clip = parse(&qualified(), &Board::new(), &mut Rng::seeded(5), &STUB).unwrap();
    let mut d = doc(&Board::new());
    d.apply(clip.into_insert(0, 0).unwrap(), &STUB).unwrap();
    assert!(
        text(&d).contains("float=#true port=\"user_id\""),
        "{}",
        text(&d)
    );
}

/// An end the paste frees loses a newer build's qualifiers.
#[test]
fn an_end_freed_by_the_paste_drops_its_qualifiers() {
    let only_x = board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
        arrow("x", "a4", bound("a", 10_000, 5_000), bound("b", 0, 5_000)),
    ]);
    let plain = write(&only_x).unwrap();
    // x's `to` gains qualifiers and a new target, w ...
    let qualified_to_w = in_block(
        &plain,
        "x",
        "to \"b\" x=0 y=0.5",
        "to \"w\" x=0 y=0.5 float=#true port=\"p\"",
    );
    // ... and b's block becomes an unknown node keyed w, so w is live but not an element.
    let src = in_block(&qualified_to_w, "b", "rect \"b\"", "widget \"w\"");
    let clip = parse(&src, &Board::new(), &mut Rng::seeded(5), &STUB).unwrap();
    let mut d = doc(&Board::new());
    d.apply(clip.into_insert(0, 0).unwrap(), &STUB).unwrap();
    assert!(!text(&d).contains("float="), "{}", text(&d));
    assert!(!text(&d).contains("port="), "{}", text(&d));
}

#[test]
fn into_insert_moves_shapes_and_free_ends_but_not_bound_ones() {
    let src = board_of(vec![
        rect("a", "a1", 0, 0),
        arrow("x", "a2", bound("a", 10_000, 5_000), free(600, 50)),
    ]);
    let clip = parse(
        &write(&src).unwrap(),
        &Board::new(),
        &mut Rng::seeded(5),
        &STUB,
    )
    .unwrap();
    let list = elements(clip, 30, -7);
    let a = rect_at(&list, 30, -7);
    assert_eq!(
        arrow_ends(&list),
        (bound(a.as_str(), 10_000, 5_000), free(630, 43))
    );
}

#[test]
fn into_insert_refuses_an_offset_past_the_coordinate_range() {
    let clip = parse(
        &write(&linked()).unwrap(),
        &Board::new(),
        &mut Rng::seeded(5),
        &STUB,
    )
    .unwrap();
    assert!(matches!(
        clip.into_insert(1 << 25, 0),
        Err(EditError::OutOfRange { .. })
    ));
}

#[test]
fn a_lone_text_keeps_its_kind_and_content() {
    let t = el(
        "t",
        "a1",
        Kind::Text(placemat_core::board::Text::new(
            Point::new(3, 4),
            "hi".into(),
        )),
    );
    let list = pasted(&write(&board_of(vec![t])).unwrap(), &Board::new());
    assert!(matches!(&list[0].kind, Kind::Text(x) if x.content == "hi"));
}

#[test]
fn a_paste_past_the_element_limit_lands_nothing() {
    // One slot short of the limit, so the four pasted shapes cannot all fit.
    let full = board_of(
        (1..LIMITS.elements)
            .map(|i| rect(&format!("r{i}"), "a1", 0, 0))
            .collect(),
    );
    let mut loaded = Loaded::empty();
    loaded.board = full;
    let scene = Scene::build(&loaded.board, &STUB);
    let mut d = Document::new(loaded, scene);
    let clip = parse(
        &write(&linked()).unwrap(),
        d.board(),
        &mut Rng::seeded(5),
        &STUB,
    )
    .unwrap();
    let err = d.apply(clip.into_insert(0, 0).unwrap(), &STUB).unwrap_err();
    assert!(
        matches!(&err, EditError::Limit(r) if r.limit == Limit::Elements),
        "{err:?}"
    );
    assert_eq!(d.board().len(), LIMITS.elements - 1, "nothing landed");
    assert_eq!(d.history_len(), 0);
    assert!(d.selection().is_empty());
}
