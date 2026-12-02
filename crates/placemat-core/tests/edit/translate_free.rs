//! A move frees each moved arrow end whose target stays behind, where it was painted.

use placemat_core::edit::Edit;
use placemat_core::scene::Scene;

use crate::board_util::ALL_KINDS;
use crate::util::{
    STUB, arrow, board_of, bound, changed_lines, doc, doc_from_text, free, id, rect, text,
};

const BOUND: &str = "9rLm2xQe";

fn translate(list: &[&str], dx: i32, dy: i32) -> Edit {
    Edit::Translate {
        ids: list.iter().map(|s| id(s)).collect(),
        dx,
        dy,
    }
}

/// ALL_KINDS after moving `list` by (10, 20): the changed lines, then undo back to the bytes.
fn moved(list: &[&str]) -> Vec<(String, String)> {
    let mut d = doc_from_text(ALL_KINDS);
    assert!(
        d.apply(translate(list, 10, 20), &STUB).unwrap(),
        "the move changes the board"
    );
    assert_eq!(d.history_len(), 1, "the move is one undo step");
    let after = text(&d);
    let lines = changed_lines(ALL_KINDS, &after)
        .into_iter()
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .collect();
    assert!(d.undo(&STUB), "undo takes the move back");
    assert_eq!(text(&d), ALL_KINDS, "undo restores the original bytes");
    lines
}

fn lines(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

#[test]
fn an_arrow_moved_alone_frees_both_ends_at_their_tips_plus_the_offset() {
    // The tips are (285, 170) and (475, 170), five units in from each anchor point.
    assert_eq!(
        moved(&[BOUND]),
        lines(&[
            ("    from \"3kTq8wZp\" x=1 y=0.5", "    from 295 190"),
            ("    to \"7hWc4nRd\" x=0 y=0.5", "    to 485 190"),
        ])
    );
}

#[test]
fn an_arrow_moved_alone_looks_the_same() {
    let mut d = doc_from_text(ALL_KINDS);
    let before = Scene::draft(d.board().get(&id(BOUND)).unwrap(), d.board(), &STUB);
    d.apply(translate(&[BOUND], 10, 20), &STUB).unwrap();
    let after = Scene::draft(d.board().get(&id(BOUND)).unwrap(), d.board(), &STUB);
    assert_eq!(
        after.origin,
        (before.origin.0 + 10.0, before.origin.1 + 20.0)
    );
    assert_eq!(after.geometry.outline, before.geometry.outline);
}

#[test]
fn an_end_whose_target_moves_too_stays_bound() {
    assert_eq!(
        moved(&[BOUND, "3kTq8wZp"]),
        lines(&[
            ("    at 80 120", "    at 90 140"),
            ("    to \"7hWc4nRd\" x=0 y=0.5", "    to 485 190"),
        ])
    );
    assert_eq!(
        moved(&[BOUND, "3kTq8wZp", "7hWc4nRd"]),
        lines(&[
            ("    at 80 120", "    at 90 140"),
            ("    at 480 120", "    at 490 140"),
        ])
    );
}

#[test]
fn a_target_moved_alone_leaves_the_arrows_bytes() {
    assert_eq!(
        moved(&["7hWc4nRd"]),
        lines(&[("    at 480 120", "    at 490 140")])
    );
}

#[test]
fn a_freed_end_is_rounded_and_clamped_as_delete_does() {
    // The tip at thirds lands at (71.647, 66.314); plus (1, 1) it rounds to (73, 67).
    let board = board_of(vec![
        rect("r", "a1", 0, 0),
        arrow("x", "a2", bound("r", 3_333, 6_667), free(1_000, 0)),
    ]);
    let mut d = doc(&board);
    let before = text(&d);
    d.apply(translate(&["x"], 1, 1), &STUB).unwrap();
    let after = text(&d);
    assert_eq!(
        changed_lines(&before, &after),
        [
            ("    from \"r\" x=0.3333 y=0.6667", "    from 73 67"),
            ("    to 1000 0", "    to 1001 1"),
        ]
    );
    // The right side of a rect at the range's edge, moved past it, clamps to the edge.
    let board = board_of(vec![
        rect("r", "a1", 16_777_000, 0),
        arrow("x", "a2", bound("r", 10_000, 5_000), free(0, 0)),
    ]);
    let mut d = doc(&board);
    let before = text(&d);
    d.apply(translate(&["x"], 1_000, 0), &STUB).unwrap();
    let after = text(&d);
    assert_eq!(
        changed_lines(&before, &after),
        [
            ("    from \"r\" x=1 y=0.5", "    from 16777216 50"),
            ("    to 0 0", "    to 1000 0"),
        ]
    );
}
