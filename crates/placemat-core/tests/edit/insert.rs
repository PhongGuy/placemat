//! Inserting new elements: one undo step that selects them, refused when it cannot apply.

use placemat_core::board::{Board, Boxed, Kind, Point, Size, load, write};
use placemat_core::edit::{Edit, EditError};

use crate::util::{STUB, board_of, doc, doc_from_text, el, id, rect, sel, text};

#[test]
fn an_insert_adds_the_element_selects_it_and_is_one_undo_step() {
    let mut d = doc(&board_of(vec![rect("a", "a1", 0, 0)]));
    d.select(sel(&["a"]));
    let before = text(&d);
    let changed = d
        .apply(
            Edit::Insert {
                elements: vec![rect("n", "a2", 500, 0)],
            },
            &STUB,
        )
        .unwrap();
    assert!(changed);
    assert!(d.board().get(&id("n")).is_some());
    assert_eq!(d.selection(), &sel(&["n"]));
    assert_eq!(d.history_len(), 1);

    assert!(d.undo(&STUB));
    assert!(d.board().get(&id("n")).is_none());
    assert_eq!(d.selection(), &sel(&["a"]));
    assert_eq!(text(&d), before);

    assert!(d.redo(&STUB));
    assert!(d.board().get(&id("n")).is_some());
    assert_eq!(d.selection(), &sel(&["n"]));
}

#[test]
fn an_empty_insert_changes_nothing() {
    let mut d = doc(&Board::new());
    assert!(!d.apply(Edit::Insert { elements: vec![] }, &STUB).unwrap());
    assert_eq!(d.history_len(), 0);
}

#[test]
fn an_existing_id_is_refused_and_the_board_is_unchanged() {
    let mut d = doc(&board_of(vec![rect("a", "a1", 0, 0)]));
    let before = text(&d);
    let err = d
        .apply(
            Edit::Insert {
                elements: vec![rect("a", "a2", 900, 0)],
            },
            &STUB,
        )
        .unwrap_err();
    assert!(matches!(err, EditError::Exists { id: ref i } if *i == id("a")));
    assert_eq!(text(&d), before);
    assert_eq!(d.history_len(), 0);
}

#[test]
fn a_repeated_id_within_one_insert_is_refused() {
    let mut d = doc(&Board::new());
    let err = d
        .apply(
            Edit::Insert {
                elements: vec![rect("n", "a1", 0, 0), rect("n", "a2", 10, 0)],
            },
            &STUB,
        )
        .unwrap_err();
    assert!(matches!(err, EditError::Exists { .. }));
    assert_eq!(d.board().elements().count(), 0);
}

#[test]
fn an_out_of_range_element_is_refused_as_a_limit() {
    let mut d = doc(&Board::new());
    let far = el(
        "f",
        "a1",
        Kind::Rect(Boxed::new(Point::new(1 << 25, 0), Size::new(10, 10))),
    );
    let err = d
        .apply(
            Edit::Insert {
                elements: vec![far],
            },
            &STUB,
        )
        .unwrap_err();
    assert!(matches!(err, EditError::Limit(_)));
    assert_eq!(d.board().elements().count(), 0);
    assert_eq!(d.history_len(), 0);
}

#[test]
fn a_read_only_board_refuses_an_insert() {
    let newer = write(&board_of(vec![rect("a", "a1", 0, 0)]))
        .unwrap()
        .replacen("version=0", "version=1", 1);
    assert!(load(newer.as_bytes()).is_ok());
    let mut d = doc_from_text(&newer);
    let err = d
        .apply(
            Edit::Insert {
                elements: vec![rect("n", "a2", 0, 0)],
            },
            &STUB,
        )
        .unwrap_err();
    assert!(matches!(err, EditError::ReadOnly));
}

#[test]
fn an_insert_refused_part_way_rolls_back_whole() {
    let mut d = doc(&board_of(vec![rect("x", "a1", 0, 0)]));
    d.select(sel(&["x"]));
    let before = text(&d);
    // The board takes an insert in id order, so `a` is on it when `b` is refused.
    let far = el(
        "b",
        "a3",
        Kind::Rect(Boxed::new(Point::new(1 << 25, 0), Size::new(10, 10))),
    );
    let err = d
        .apply(
            Edit::Insert {
                elements: vec![far, rect("a", "a2", 500, 0)],
            },
            &STUB,
        )
        .unwrap_err();
    assert!(matches!(err, EditError::Limit(_)), "{err:?}");
    assert!(d.board().get(&id("a")).is_none());
    assert_eq!(text(&d), before);
    assert_eq!(d.history_len(), 0);
    assert_eq!(d.selection(), &sel(&["x"]));
    assert!(!d.is_dirty());
}

#[test]
fn an_existing_id_refusal_keeps_the_selection() {
    let mut d = doc(&board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
    ]));
    d.select(sel(&["b"]));
    let err = d
        .apply(
            Edit::Insert {
                elements: vec![rect("a", "a3", 900, 0)],
            },
            &STUB,
        )
        .unwrap_err();
    assert!(matches!(err, EditError::Exists { .. }), "{err:?}");
    assert_eq!(d.selection(), &sel(&["b"]));
}
