//! An arrow end's unknown qualifiers (a newer build's `float`, `port`) stay while the end keeps
//! its target and go when an edit rebinds, re-places or frees it; undo brings them back.

use placemat_core::board::{Anchor, Boxed, Kind, Point, Size, write};
use placemat_core::edit::{Edit, Geometry, LineEnd};

use crate::util::{
    STUB, arrow, board_of, bound, changed_lines, doc_from_text, el, id, in_block, rect, text,
};

const PLAIN: &str = "to \"b\" x=0 y=0.5";
const QUALIFIED: &str = "to \"b\" x=0 y=0.5 float=#true port=\"user_id\"";

/// Rects a, b and c, and arrow x from a's right edge to b's left edge with its `to` qualified.
fn qualified() -> String {
    let board = board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
        rect("c", "a3", 0, 400),
        arrow("x", "a4", bound("a", 10_000, 5_000), bound("b", 0, 5_000)),
    ]);
    in_block(&write(&board).unwrap(), "x", PLAIN, QUALIFIED)
}

/// The text after `e` is applied to `start`; undo must restore `start` byte for byte.
fn after(start: &str, e: Edit) -> String {
    let mut d = doc_from_text(start);
    assert!(d.apply(e, &STUB).unwrap(), "the edit changes the board");
    let out = text(&d);
    assert!(d.undo(&STUB), "the edit can be undone");
    assert_eq!(text(&d), start, "undo brings the qualifiers back");
    out
}

/// The only arrow's `to` line.
fn to_line(board: &str) -> String {
    board
        .lines()
        .find(|l| l.starts_with("    to "))
        .unwrap()
        .to_owned()
}

fn resize(i: &str, geometry: Geometry) -> Edit {
    Edit::Resize {
        id: id(i),
        geometry,
    }
}

fn bind(end: LineEnd, target: &str, x: u16, y: u16) -> Edit {
    let geometry = Geometry::Bind {
        end,
        target: id(target),
        anchor: Anchor::new(x, y),
    };
    resize("x", geometry)
}

fn translate(list: &[&str]) -> Edit {
    Edit::Translate {
        ids: list.iter().map(|s| id(s)).collect(),
        dx: 10,
        dy: 0,
    }
}

fn unqualified(line: &str) -> bool {
    !line.contains("float") && !line.contains("port")
}

#[test]
fn the_qualified_board_loads_and_writes_unchanged() {
    let start = qualified();
    assert_eq!(text(&doc_from_text(&start)), start);
    assert_eq!(to_line(&start), format!("    {QUALIFIED}"));
}

#[test]
fn rebinding_to_another_target_drops_the_qualifiers() {
    let out = after(&qualified(), bind(LineEnd::End, "c", 5_000, 0));
    assert_eq!(to_line(&out), "    to \"c\" x=0.5 y=0");
}

#[test]
fn re_anchoring_on_the_same_target_by_hand_drops_the_qualifiers() {
    let out = after(&qualified(), bind(LineEnd::End, "b", 0, 2_500));
    assert_eq!(to_line(&out), "    to \"b\" x=0 y=0.25");
}

#[test]
fn dragging_the_end_off_its_shape_drops_the_qualifiers() {
    let geometry = Geometry::End {
        end: LineEnd::End,
        to: Point::new(3_000, 500),
    };
    let out = after(&qualified(), resize("x", geometry));
    assert_eq!(to_line(&out), "    to 300 50");
}

#[test]
fn rebinding_the_start_end_drops_its_qualifiers() {
    let plain = "from \"a\" x=1 y=0.5";
    let start = in_block(&qualified(), "x", plain, &format!("{plain} port=\"id\""));
    let out = after(&start, bind(LineEnd::Start, "c", 5_000, 0));
    let from = out.lines().find(|l| l.starts_with("    from ")).unwrap();
    assert_eq!(from, "    from \"c\" x=0.5 y=0");
    assert_eq!(to_line(&out), format!("    {QUALIFIED}"));
}

#[test]
fn rebinding_the_other_end_keeps_this_ends_qualifiers() {
    let out = after(&qualified(), bind(LineEnd::Start, "c", 5_000, 0));
    assert_eq!(to_line(&out), format!("    {QUALIFIED}"));
}

#[test]
fn moving_the_arrow_alone_frees_its_ends_and_drops_the_qualifiers() {
    let line = to_line(&after(&qualified(), translate(&["x"])));
    assert!(!line.contains("\"b\"") && unqualified(&line), "{line}");
}

#[test]
fn moving_the_arrow_with_both_targets_keeps_the_qualifiers() {
    let out = after(&qualified(), translate(&["a", "b", "x"]));
    assert_eq!(to_line(&out), format!("    {QUALIFIED}"));
}

#[test]
fn moving_the_target_alone_leaves_the_arrows_bytes() {
    let start = qualified();
    let out = after(&start, translate(&["b"]));
    assert_eq!(
        changed_lines(&start, &out),
        [("    at 400 0", "    at 410 0")]
    );
}

#[test]
fn deleting_the_target_frees_the_end_and_drops_its_qualifiers() {
    let e = Edit::Delete { ids: vec![id("b")] };
    let line = to_line(&after(&qualified(), e));
    assert!(!line.contains("\"b\"") && unqualified(&line), "{line}");
}

#[test]
fn deleting_the_other_target_keeps_this_ends_qualifiers() {
    let e = Edit::Delete { ids: vec![id("a")] };
    let out = after(&qualified(), e);
    assert_eq!(to_line(&out), format!("    {QUALIFIED}"));
}

#[test]
fn normalising_a_negative_target_mirrors_the_anchor_and_keeps_the_qualifiers() {
    let board = board_of(vec![
        rect("a", "a1", 0, 0),
        el(
            "b",
            "a2",
            Kind::Rect(Boxed::new(Point::new(600, 100), Size::new(-200, -100))),
        ),
        arrow("x", "a3", bound("a", 10_000, 5_000), bound("b", 0, 5_000)),
    ]);
    let start = in_block(&write(&board).unwrap(), "x", PLAIN, QUALIFIED);
    let geometry = Geometry::Box {
        at: Point::new(400, 0),
        size: Size::new(200, 100),
    };
    let out = after(&start, resize("b", geometry));
    assert_eq!(
        to_line(&out),
        "    to \"b\" x=1 y=0.5 float=#true port=\"user_id\""
    );
}
