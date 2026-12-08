//! Parsing clipboard text: refusals, and fresh ids and z keys above the board.

use placemat_core::board::{
    Board, Element, Kind, LIMITS, Limit, LoadError, Point, Rng, VERSION, ZKey, write,
};
use placemat_core::edit::Edit;
use placemat_core::edit::clip::{Clip, PasteError, parse};

use crate::clip_copy::linked;
use crate::util::{STUB, board_of, id, rect};

pub(crate) fn elements(clip: Clip, dx: i32, dy: i32) -> Vec<Element> {
    let Edit::Insert { elements } = clip.into_insert(dx, dy).unwrap() else {
        panic!("not an insert")
    };
    elements
}

pub(crate) fn pasted(text: &str, onto: &Board) -> Vec<Element> {
    elements(parse(text, onto, &mut Rng::seeded(5), &STUB).unwrap(), 0, 0)
}

pub(crate) fn at(e: &Element) -> Option<Point> {
    if let Kind::Rect(b) = &e.kind {
        Some(b.at)
    } else {
        None
    }
}

fn refused(text: &str, onto: &Board) -> PasteError {
    parse(text, onto, &mut Rng::seeded(5), &STUB).unwrap_err()
}

#[test]
fn text_that_is_not_a_board_is_refused() {
    let none = Board::new();
    for garbage in ["", "hello", "placemat-board", "{{{"] {
        assert!(
            matches!(refused(garbage, &none), PasteError::NotABoard(_)),
            "{garbage:?}"
        );
    }
    let huge = "x".repeat(LIMITS.hard_bytes + 1);
    assert!(matches!(
        refused(&huge, &none),
        PasteError::NotABoard(LoadError::TooLarge)
    ));
}

#[test]
fn a_newer_board_is_refused_with_its_version_even_when_empty() {
    let found = VERSION + 1;
    let empty = format!("placemat-board version={found}\n");
    assert!(matches!(refused(&empty, &Board::new()), PasteError::Newer { found: f } if f == found));
    let full = write(&linked()).unwrap().replacen(
        &format!("version={VERSION}"),
        &format!("version={found}"),
        1,
    );
    assert!(matches!(refused(&full, &Board::new()), PasteError::Newer { found: f } if f == found));
}

#[test]
fn a_board_with_no_shapes_is_empty() {
    let empty = format!("placemat-board version={VERSION}\n");
    assert!(matches!(refused(&empty, &Board::new()), PasteError::Empty));
}

#[test]
fn every_id_is_fresh_distinct_and_off_the_board() {
    let onto = board_of(vec![rect("a", "a1", 0, 0), rect("b", "a2", 0, 0)]);
    let list = pasted(&write(&linked()).unwrap(), &onto);
    assert_eq!(list.len(), 4);
    let mut ids: Vec<&str> = list.iter().map(|e| e.id.as_str()).collect();
    for i in &ids {
        assert!(!["a", "b", "c", "x"].contains(i), "{i} kept");
        assert!(!onto.contains_id(i), "{i} is on the board");
    }
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 4, "an id repeated");
}

#[test]
fn z_keys_land_above_the_board_in_source_paint_order_and_seeds_stay() {
    let onto = board_of(vec![rect("q", "a5", 0, 0)]);
    let list = pasted(&write(&linked()).unwrap(), &onto);
    let z: Vec<&str> = list.iter().map(|e| e.z.as_str()).collect();
    assert_eq!(z, ["a6", "a7", "a8", "a9"]);
    assert_eq!(at(&list[0]), Some(Point::new(0, 0)), "a paints first");
    assert_eq!(at(&list[1]), Some(Point::new(400, 0)));
    assert_eq!(at(&list[2]), Some(Point::new(0, 400)));
    assert!(matches!(list[3].kind, Kind::Arrow(_)));
    assert!(
        list.iter()
            .all(|e| e.seed == linked().get(&id("a")).unwrap().seed)
    );
}

#[test]
fn a_board_with_no_room_on_top_refuses_the_paste() {
    let top = "z".repeat(64);
    let onto = board_of(vec![rect("q", &top, 0, 0)]);
    assert!(ZKey::new(&top).unwrap().after().is_none());
    let mut rng = Rng::seeded(7);
    let err = parse(&write(&linked()).unwrap(), &onto, &mut rng, &STUB).unwrap_err();
    assert!(matches!(err, PasteError::Limit(r) if r.limit == Limit::Order));
    assert_eq!(
        rng.element_id(&Board::new()),
        Rng::seeded(7).element_id(&Board::new()),
        "the refusal drew no id"
    );
}

#[test]
fn a_newer_board_that_does_not_load_is_still_refused_as_newer() {
    let found = VERSION + 1;
    let broken = |v: u32| format!("placemat-board version={v}\n\nw {{\n    corner 0 = 1\n}}\n");
    assert!(
        matches!(refused(&broken(found), &Board::new()), PasteError::Newer { found: f } if f == found),
        "a newer board names its version"
    );
    assert!(
        matches!(
            refused(&broken(VERSION), &Board::new()),
            PasteError::NotABoard(LoadError::Syntax { .. })
        ),
        "the current version keeps its syntax error"
    );
}
