//! Writing a binding: Geometry::Bind and bound inserts, their refusals, and freeing an end.

use placemat_core::board::{Anchor, Kind, Path, Point};
use placemat_core::edit::{Edit, EditError, Geometry, LineEnd};

use crate::board_util::ALL_KINDS;
use crate::util::{
    STUB, arrow, board_of, bound, changed_lines, doc, doc_from_text, el, free, id, rect, text,
};

const RECT: &str = "7hWc4nRd";
const FREE: &str = "aFree001";
const BOUND: &str = "9rLm2xQe";

fn bind(i: &str, end: LineEnd, target: &str, x: u16, y: u16) -> Edit {
    let geometry = Geometry::Bind {
        end,
        target: id(target),
        anchor: Anchor::new(x, y),
    };
    Edit::Resize {
        id: id(i),
        geometry,
    }
}

/// ALL_KINDS after `e`, as one undo step that undo takes back to the original bytes.
fn lines_after(e: Edit) -> Vec<(String, String)> {
    let mut d = doc_from_text(ALL_KINDS);
    assert!(d.apply(e, &STUB).unwrap(), "the edit changes the board");
    assert_eq!(d.history_len(), 1, "the edit is one undo step");
    let after = text(&d);
    let lines = changed_lines(ALL_KINDS, &after)
        .into_iter()
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .collect();
    assert!(d.undo(&STUB), "undo takes the edit back");
    assert_eq!(text(&d), ALL_KINDS, "undo restores the original bytes");
    lines
}

fn pair(a: &str, b: &str) -> Vec<(String, String)> {
    vec![(a.to_owned(), b.to_owned())]
}

#[test]
fn binding_writes_only_the_ends_line() {
    assert_eq!(
        lines_after(bind(FREE, LineEnd::End, RECT, 0, 5_000)),
        pair("    to -40 -7", "    to \"7hWc4nRd\" x=0 y=0.5")
    );
    assert_eq!(
        lines_after(bind(BOUND, LineEnd::End, "b2Dy6sKu", 5_000, 0)),
        pair(
            "    to \"7hWc4nRd\" x=0 y=0.5",
            "    to \"b2Dy6sKu\" x=0.5 y=0"
        )
    );
    assert_eq!(
        lines_after(bind(FREE, LineEnd::Start, "q1Nf3jTb", 0, 0)),
        pair("    from 120 340", "    from \"q1Nf3jTb\" x=0 y=0")
    );
}

#[test]
fn a_free_end_geometry_frees_a_bound_end() {
    let to = Geometry::End {
        end: LineEnd::End,
        to: Point::new(6_000, 1_700),
    };
    assert_eq!(
        lines_after(Edit::Resize {
            id: id(BOUND),
            geometry: to
        }),
        pair("    to \"7hWc4nRd\" x=0 y=0.5", "    to 600 170")
    );
}

#[test]
fn an_equal_binding_records_nothing() {
    let mut d = doc_from_text(ALL_KINDS);
    assert!(
        !d.apply(bind(BOUND, LineEnd::End, RECT, 0, 5_000), &STUB)
            .unwrap()
    );
    assert_eq!(d.history_len(), 0);
}

#[test]
fn each_unbindable_target_is_refused() {
    let mut d = doc_from_text(ALL_KINDS);
    for (i, end, target) in [
        (FREE, LineEnd::End, "zz404zzz"),
        (FREE, LineEnd::End, "e5Gp0vXa"),
        (FREE, LineEnd::End, "f7Hj2kLm"),
        (FREE, LineEnd::End, BOUND),
        (FREE, LineEnd::End, FREE),
        (BOUND, LineEnd::End, "3kTq8wZp"),
    ] {
        let r = d.apply(bind(i, end, target, 0, 0), &STUB);
        assert!(
            matches!(r, Err(EditError::Unbindable)),
            "{i} to {target}: {r:?}"
        );
    }
    assert_eq!(d.history_len(), 0);
    assert_eq!(text(&d), ALL_KINDS);
}

#[test]
fn an_insert_binds_to_the_board_or_to_its_own_elements() {
    let mut d = doc(&board_of(vec![rect("a", "a1", 0, 0)]));
    let x = arrow("x", "a2", bound("a", 10_000, 5_000), free(500, 50));
    assert!(d.apply(Edit::Insert { elements: vec![x] }, &STUB).unwrap());
    let pair = vec![
        rect("b", "a3", 800, 0),
        arrow("y", "a4", bound("b", 0, 5_000), free(0, 300)),
    ];
    assert!(d.apply(Edit::Insert { elements: pair }, &STUB).unwrap());
}

#[test]
fn an_insert_with_an_unbindable_end_is_refused_whole() {
    let o = Point::new(0, 0);
    let board = board_of(vec![
        rect("a", "a1", 0, 0),
        el(
            "l",
            "a2",
            Kind::Line(Path::new(o, vec![o, Point::new(100, 0)])),
        ),
        arrow("w", "a3", free(0, 0), free(10, 10)),
    ]);
    let mut d = doc(&board);
    let before = text(&d);
    for bad in [
        arrow("x", "a4", bound("nope", 0, 0), free(0, 0)),
        arrow("x", "a4", bound("x", 0, 0), free(0, 0)),
        arrow("x", "a4", bound("a", 0, 0), bound("a", 10_000, 0)),
        arrow("x", "a4", bound("l", 0, 0), free(0, 0)),
        arrow("x", "a4", free(0, 0), bound("w", 0, 0)),
    ] {
        let insert = Edit::Insert {
            elements: vec![rect("c", "a5", 900, 0), bad.clone()],
        };
        let r = d.apply(insert, &STUB);
        assert!(matches!(r, Err(EditError::Unbindable)), "{bad:?}: {r:?}");
    }
    assert_eq!(text(&d), before);
    assert_eq!(d.history_len(), 0);
}

#[test]
fn binding_one_end_ignores_a_loaded_bad_binding_on_the_other() {
    let loaded = ALL_KINDS.replace("    from 120 340", "    from \"e5Gp0vXa\" x=0 y=0");
    let mut d = doc_from_text(&loaded);
    assert!(
        d.apply(bind(FREE, LineEnd::End, RECT, 0, 5_000), &STUB)
            .unwrap()
    );
}
