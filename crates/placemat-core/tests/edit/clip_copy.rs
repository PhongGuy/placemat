//! Copying a selection as board text: only the selection, at this version, with ends bound
//! outside it freed where they were painted.

use placemat_core::board::{ArrowEnd, Board, Kind, Point, VERSION, WriteError, load, write};
use placemat_core::edit::Selection;
use placemat_core::edit::clip::copy;

use crate::util::{STUB, arrow, board_of, bound, doc, doc_from_text, id, in_block, rect, sel};

pub(crate) const PLAIN_TO: &str = "to \"b\" x=0 y=0.5";
pub(crate) const QUALIFIED_TO: &str = "to \"b\" x=0 y=0.5 float=#true port=\"user_id\"";

/// Rects a and b side by side, rect c below a, arrow x from a's right edge to b's left edge.
/// Rects are 200 x 100 with the default 2-unit stroke, so an attached tip sits 5 units in.
pub(crate) fn linked() -> Board {
    board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
        rect("c", "a3", 0, 400),
        arrow("x", "a4", bound("a", 10_000, 5_000), bound("b", 0, 5_000)),
    ])
}

/// `linked` as text with x's `to` end carrying a newer build's qualifiers.
pub(crate) fn qualified() -> String {
    in_block(&write(&linked()).unwrap(), "x", PLAIN_TO, QUALIFIED_TO)
}

fn copied(text: &str, list: &[&str]) -> Board {
    let d = doc_from_text(text);
    let out = copy(&d, &sel(list), &STUB).unwrap().unwrap();
    load(out.as_bytes()).unwrap().board
}

fn ends(b: &Board, i: &str) -> (ArrowEnd, ArrowEnd) {
    let Kind::Arrow(a) = &b.get(&id(i)).unwrap().kind else {
        panic!("{i} is not an arrow")
    };
    (a.from.clone(), a.to.clone())
}

#[test]
fn an_empty_selection_copies_nothing() {
    let d = doc(&linked());
    assert_eq!(copy(&d, &Selection::default(), &STUB).unwrap(), None);
    assert_eq!(copy(&d, &sel(&["zz"]), &STUB).unwrap(), None);
}

#[test]
fn the_copy_is_a_canonical_board_at_this_version_holding_only_the_selection() {
    let d = doc(&linked());
    let text = copy(&d, &sel(&["a", "c"]), &STUB).unwrap().unwrap();
    assert!(text.starts_with(&format!("placemat-board version={VERSION}\n")));
    let board = load(text.as_bytes()).unwrap().board;
    assert_eq!(write(&board).unwrap(), text, "the copy is canonical");
    let ids: Vec<&str> = board.elements().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a", "c"]);
    assert_eq!(
        board.get(&id("a")),
        d.board().get(&id("a")),
        "seed and z kept"
    );
}

#[test]
fn an_arrow_copied_with_both_targets_stays_bound() {
    let board = copied(&write(&linked()).unwrap(), &["a", "b", "x"]);
    assert_eq!(
        ends(&board, "x"),
        (bound("a", 10_000, 5_000), bound("b", 0, 5_000))
    );
}

#[test]
fn an_arrow_copied_alone_is_freed_at_its_painted_tips() {
    let board = copied(&write(&linked()).unwrap(), &["x"]);
    assert_eq!(
        ends(&board, "x"),
        (
            ArrowEnd::Free(Point::new(205, 50)),
            ArrowEnd::Free(Point::new(395, 50))
        )
    );
}

#[test]
fn only_the_end_whose_target_stays_behind_is_freed() {
    let board = copied(&write(&linked()).unwrap(), &["a", "x"]);
    assert_eq!(
        ends(&board, "x"),
        (
            bound("a", 10_000, 5_000),
            ArrowEnd::Free(Point::new(395, 50))
        )
    );
}

#[test]
fn an_end_that_stays_bound_keeps_its_qualifiers() {
    let d = doc_from_text(&qualified());
    let text = copy(&d, &sel(&["a", "b", "x"]), &STUB).unwrap().unwrap();
    assert!(text.contains(QUALIFIED_TO), "{text}");
}

/// (#171) A freed end is a fixed end, so a newer build's qualifiers go with the binding.
#[test]
fn an_end_freed_by_the_copy_drops_its_qualifiers() {
    let d = doc_from_text(&qualified());
    let text = copy(&d, &sel(&["a", "x"]), &STUB).unwrap().unwrap();
    assert!(!text.contains("float="), "{text}");
    assert!(!text.contains("port="), "{text}");
}

#[test]
fn board_level_unknown_data_stays_behind_and_element_data_rides_along() {
    let text = format!(
        r##"placemat-board version={VERSION} future=1

widget "a" {{
    x 1
}}

rect "c" hint=1 {{
    at 0 0
    seed 3
    size 1 1
    fill none
    stroke "#000000" width=1 roughness=0 dash=solid
    later "x"
    z "a1"
}}

loose 1
"##
    );
    let d = doc_from_text(&text);
    let out = copy(&d, &sel(&["c"]), &STUB).unwrap().unwrap();
    for gone in ["future=1", "widget", "loose"] {
        assert!(!out.contains(gone), "{gone} left in {out}");
    }
    assert!(out.contains("rect \"c\" hint=1"), "{out}");
    assert!(out.contains("later \"x\""), "{out}");
}

#[test]
fn copying_from_a_read_only_board_is_refused() {
    let newer = write(&linked()).unwrap().replacen(
        &format!("version={VERSION}"),
        &format!("version={}", VERSION + 1),
        1,
    );
    let d = doc_from_text(&newer);
    assert!(d.is_read_only());
    let refused = copy(&d, &sel(&["a"]), &STUB);
    assert!(
        matches!(refused, Err(WriteError::ReadOnly { found }) if found == VERSION + 1),
        "{refused:?}"
    );
}

/// A keyed unknown node is never copied, so an end bound to it is freed even when its id is
/// in the selection; with no box to resolve, its tip is the origin.
#[test]
fn an_end_bound_to_a_selected_unknown_node_is_freed_without_its_qualifiers() {
    let to_w = QUALIFIED_TO.replace("\"b\"", "\"w\"");
    let text = format!(
        "{}\nwidget \"w\" {{\n    x 1\n}}\n",
        in_block(&write(&linked()).unwrap(), "x", PLAIN_TO, &to_w)
    );
    let d = doc_from_text(&text);
    let out = copy(&d, &sel(&["a", "w", "x"]), &STUB).unwrap().unwrap();
    assert!(!out.contains("float="), "{out}");
    assert!(!out.contains("port="), "{out}");
    let board = load(out.as_bytes()).unwrap().board;
    assert_eq!(
        ends(&board, "x"),
        (bound("a", 10_000, 5_000), ArrowEnd::Free(Point::new(0, 0)))
    );
}
