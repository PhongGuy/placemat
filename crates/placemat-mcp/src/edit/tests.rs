//! The ops on a board in memory: each test loads a board, applies ops and looks at the
//! elements as `read_board` would send them.

use std::cell::Cell;
use std::collections::BTreeMap;

use placemat_core::board;
use placemat_core::font::BundledMeasure;
use placemat_core::scene::Scene;
use serde_json::{Value, json};

use super::args::Op;
use super::ops::{Edited, apply_all};
use crate::shape;
use crate::slot::Failed;

/// Two boxes, a text, a line, a freehand stroke and an arrow from `a` to `b`.
const BOARD: &str = r##"placemat-board version=1

rect "a" {
    at 0 0
    seed 1
    size 200 100
    fill none
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a1"
}

rect "b" {
    at 400 0
    seed 2
    size 200 100
    fill "#a5d8ff" style=solid
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a2"
}

freedraw "f" {
    at 0 500
    seed 3
    points 0 0 5 5 10 0
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a3"
}

line "l" {
    at 220 180
    seed 4
    points 0 0 160 80
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a4"
}

arrow "r" {
    from "a" x=1 y=0.5
    seed 5
    to "b" x=0 y=0.5
    head start=none end=arrow
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a5"
}

text "t" {
    at 0 300
    seed 6
    content "Hello"
    font family=hand size=20 align=left
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a6"
}
"##;

/// `ops` applied to the board `text` holds.
fn run(text: &str, ops: Value) -> Result<Edited, Failed> {
    let ops: Vec<Op> = serde_json::from_value(ops).unwrap();
    apply_all(board::load(text.as_bytes()).unwrap(), &ops, &|| false)
}

/// The edited board's elements by id, each as `read_board` sends it.
fn shapes(edited: &Edited) -> BTreeMap<String, Value> {
    let board = edited.batch.board();
    let scene = Scene::outline(board, &BundledMeasure);
    board
        .elements()
        .map(|e| (e.id.as_str().to_owned(), shape::element(e, &scene)))
        .collect()
}

/// `BOARD` after `ops`, which must all apply.
fn after(ops: Value) -> (BTreeMap<String, Value>, Edited) {
    let edited = run(BOARD, ops).unwrap();
    (shapes(&edited), edited)
}

/// The `error` object of `ops` on `BOARD`, which must be refused.
fn error(ops: Value) -> Value {
    error_on(BOARD, ops)
}

fn error_on(text: &str, ops: Value) -> Value {
    match run(text, ops) {
        Err(Failed::Tool(error)) => error.body()["error"].clone(),
        other => panic!("not refused: {other:?}"),
    }
}

/// What op 0 answers when it breaks a rule in `field`.
fn invalid(reason: &str, field: &str) -> Value {
    json!({"code": "invalid_op", "index": 0, "reason": reason, "field": field})
}

/// The id op `index` made.
fn made(edited: &Edited, index: usize) -> &str {
    edited.ids[index].as_deref().unwrap()
}

#[test]
fn add_makes_each_kind_where_it_was_asked() {
    let (shapes, edited) = after(json!([
        {"op": "add", "kind": "rect", "id": "n1", "x": 10, "y": 20, "w": 50, "h": 40, "label": "Hi"},
        {"op": "add", "kind": "ellipse", "x": -300, "y": 0},
        {"op": "add", "kind": "diamond", "x": 0, "y": -300, "label": "A label wide enough to stretch its box"},
        {"op": "add", "kind": "text", "x": 700, "y": 700, "content": "Two\nlines"},
        {"op": "add", "kind": "line", "x": 900, "y": 0, "to": {"x": 1000, "y": 50}},
    ]));
    assert!(edited.changed);
    assert_eq!(made(&edited, 0), "n1");
    assert_eq!(
        shapes["n1"],
        json!({"id": "n1", "kind": "rect", "x": 10, "y": 20, "w": 50, "h": 40, "label": "Hi"})
    );
    // Without a size a box is the 100-unit square, or fits its label.
    let ellipse = &shapes[made(&edited, 1)];
    assert_eq!(
        *ellipse,
        json!({"id": made(&edited, 1), "kind": "ellipse", "x": -300, "y": 0, "w": 100, "h": 100})
    );
    let diamond = &shapes[made(&edited, 2)];
    assert_eq!((&diamond["x"], &diamond["y"]), (&json!(0), &json!(-300)));
    assert!(diamond["w"].as_i64().unwrap() > 100, "{diamond}");
    let text = &shapes[made(&edited, 3)];
    assert_eq!(text["kind"], "text");
    assert_eq!(text["content"], "Two\nlines");
    let line = &shapes[made(&edited, 4)];
    assert_eq!(
        (&line["kind"], &line["points"]),
        (&json!("line"), &json!(2))
    );
    // Every op answers an id, and each is a different element.
    assert_eq!(edited.ids.len(), 5);
    assert_eq!(edited.batch.board().len(), 11);
}

#[test]
fn a_new_element_takes_the_style_fields_over_the_default() {
    let (shapes, edited) = after(json!([
        {"op": "add", "kind": "rect", "id": "plain", "x": 0, "y": 900},
        {"op": "add", "kind": "rect", "id": "styled", "x": 0, "y": 1100, "stroke_colour": "#FF0000",
         "width": 3.44, "roughness": 0, "dash": "dotted", "fill_colour": "#a5d8ff80"},
        {"op": "add", "kind": "ellipse", "id": "solid", "x": 0, "y": 1300, "fill_colour": "#a5d8ff",
         "fill_style": "cross-hatch"},
        {"op": "add", "kind": "rect", "id": "unfilled", "x": 0, "y": 1500, "fill_colour": "none"},
        {"op": "add", "kind": "text", "id": "note", "x": 0, "y": 1700, "content": "x", "width": 100},
    ]));
    assert!(edited.changed);
    assert!(
        shapes["plain"].get("stroke").is_none(),
        "{}",
        shapes["plain"]
    );
    assert!(shapes["plain"].get("fill").is_none(), "{}", shapes["plain"]);
    // Width and roughness are kept to the nearest tenth; a colour alone fills in hachure.
    assert_eq!(
        shapes["styled"]["stroke"],
        json!({"colour": "#ff0000", "width": 3.4, "roughness": 0.0, "dash": "dotted"})
    );
    assert_eq!(
        shapes["styled"]["fill"],
        json!({"colour": "#a5d8ff80", "style": "hachure"})
    );
    assert_eq!(
        shapes["solid"]["fill"],
        json!({"colour": "#a5d8ff", "style": "cross-hatch"})
    );
    assert!(shapes["unfilled"].get("fill").is_none());
    assert_eq!(shapes["note"]["stroke"], json!({"width": 100.0}));
}

#[test]
fn a_callers_id_names_the_new_element_and_a_taken_or_malformed_one_is_refused() {
    let (shapes, edited) = after(json!([
        {"op": "add", "kind": "rect", "id": "api", "x": 0, "y": 900},
        {"op": "add", "kind": "text", "id": "db_1-x", "x": 400, "y": 900, "content": "db"},
    ]));
    assert_eq!(shapes["api"]["kind"], "rect");
    assert_eq!(shapes["db_1-x"]["kind"], "text");
    assert_eq!(
        edited.ids,
        [Some("api".to_owned()), Some("db_1-x".to_owned())]
    );
    // An id of the wrong form is refused without being echoed.
    for id in ["", "has space", "caf\u{e9}", &"x".repeat(33)] {
        let op = json!({"op": "add", "kind": "rect", "id": id, "x": 0, "y": 0});
        assert_eq!(error(json!([op])), invalid("bad_id", "id"), "{id:?}");
    }
    // One that is on the board, or was made earlier in the call, is taken, and is echoed.
    let taken = |index: usize, id: &str| json!({"code": "invalid_op", "index": index, "reason": "id_taken", "field": "id", "id": id});
    let op = |id: &str| json!({"op": "add", "kind": "rect", "id": id, "x": 0, "y": 900});
    assert_eq!(error(json!([op("a")])), taken(0, "a"));
    assert_eq!(error(json!([op("n"), op("n")])), taken(1, "n"));
    // A node this build does not understand holds its id too.
    let newer = format!("{BOARD}\nsticker \"s1\" {{\n    at 0 0\n}}\n");
    assert_eq!(error_on(&newer, json!([op("s1")])), taken(0, "s1"));
}

#[test]
fn add_refuses_what_the_board_cannot_hold() {
    let rect = |extra: Value| {
        let mut op = json!({"op": "add", "kind": "rect", "x": 0, "y": 900});
        op.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        json!([op])
    };
    let text = |content: &str| json!([{"op": "add", "kind": "text", "x": 0, "y": 900, "content": content}]);
    let bare = |reason: &str| json!({"code": "invalid_op", "index": 0, "reason": reason});
    // A text needs something to show.
    assert_eq!(error(text("")), invalid("blank_text", "content"));
    assert_eq!(error(text(" \n\t")), invalid("blank_text", "content"));
    // A hidden character is refused wherever text goes in, and never echoed.
    assert_eq!(error(text("a\u{202e}b")), invalid("hidden_text", "content"));
    assert_eq!(
        error(rect(json!({"label": "a\u{200b}b"}))),
        invalid("hidden_text", "label")
    );
    // No extent: a side under 1, or a line whose ends meet.
    assert_eq!(
        error(rect(json!({"w": 0, "h": 10}))),
        invalid("no_extent", "w")
    );
    assert_eq!(
        error(rect(json!({"w": 10, "h": -5}))),
        invalid("no_extent", "h")
    );
    let line = json!([{"op": "add", "kind": "line", "x": 5, "y": 5, "to": {"x": 5, "y": 5}}]);
    assert_eq!(error(line), bare("no_extent"));
    // A colour is `#rrggbb` or `#rrggbbaa`.
    assert_eq!(
        error(rect(json!({"stroke_colour": "red"}))),
        invalid("bad_colour", "stroke_colour")
    );
    assert_eq!(
        error(rect(json!({"fill_colour": "#12345"}))),
        invalid("bad_colour", "fill_colour")
    );
    // Numbers outside their range, each named.
    for (extra, field) in [
        (json!({"width": 100.5}), "width"),
        (json!({"width": -0.1}), "width"),
        (json!({"roughness": 10.5}), "roughness"),
    ] {
        assert_eq!(error(rect(extra)), invalid("out_of_range", field));
    }
    // A coordinate or size past 2^24, and a text past 16 lines or 256 characters a line.
    let far = json!([{"op": "add", "kind": "rect", "x": 16_777_217, "y": 0}]);
    assert_eq!(error(far), bare("out_of_range"));
    assert_eq!(
        error(rect(json!({"w": 16_777_217, "h": 1}))),
        bare("out_of_range")
    );
    assert_eq!(error(text(&"x\n".repeat(16))), bare("out_of_range"));
    assert_eq!(
        error(rect(json!({"label": "x".repeat(257)}))),
        bare("out_of_range")
    );
}

#[test]
fn a_line_ending_is_stored_as_a_newline_and_any_other_hidden_character_is_refused() {
    let (shapes, edited) = after(json!([
        {"op": "add", "kind": "text", "id": "crlf", "x": 0, "y": 900, "content": "one\r\ntwo"},
        {"op": "add", "kind": "text", "id": "cr", "x": 0, "y": 1100, "content": "one\rtwo"},
        {"op": "add", "kind": "rect", "id": "box", "x": 0, "y": 1300, "label": "one\r\ntwo\rthree"},
    ]));
    assert!(edited.changed);
    assert_eq!(shapes["crlf"]["content"], "one\ntwo");
    assert_eq!(shapes["cr"]["content"], "one\ntwo");
    assert_eq!(shapes["box"]["label"], "one\ntwo\nthree");
    // Only the line ending is let through: a hidden character beside one is still refused.
    let text = |content: &str| json!([{"op": "add", "kind": "text", "x": 0, "y": 900, "content": content}]);
    assert_eq!(
        error(text("one\r\n\u{200b}two")),
        invalid("hidden_text", "content")
    );
    // Text that is nothing but line endings is blank, not hidden.
    assert_eq!(error(text("\r\n\r")), invalid("blank_text", "content"));
}

/// A board of `count` unit boxes, ids `e0` onward.
fn boxes(count: usize) -> String {
    let mut text = String::from("placemat-board version=1\n");
    let mut z = board::ZKey::first();
    for i in 0..count {
        text.push_str(&format!(
            "\nrect \"e{i}\" {{\n    at {i} 0\n    seed 1\n    size 1 1\n    fill none\n    stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    z \"{}\"\n}}\n",
            z.as_str()
        ));
        z = z.after().unwrap();
    }
    text
}

#[test]
fn an_add_on_a_full_board_answers_the_elements_limit_under_its_index() {
    let full = boxes(board::LIMITS.elements);
    let moved = json!({"op": "add", "kind": "rect", "x": 0, "y": 50});
    assert_eq!(
        error_on(&full, json!([moved])),
        json!({"code": "limit", "limit": "elements", "index": 0})
    );
}

#[test]
fn stop_is_asked_before_each_op_and_ends_the_call() {
    let ops: Vec<Op> = serde_json::from_value(json!([
        {"op": "add", "kind": "rect", "x": 0, "y": 900},
        {"op": "add", "kind": "rect", "x": 0, "y": 1100},
        {"op": "add", "kind": "rect", "x": 0, "y": 1300},
    ]))
    .unwrap();
    for (stops_at, asked_want) in [(1, 1), (3, 3), (9, 3)] {
        let asked = Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() == stops_at
        };
        let got = apply_all(board::load(BOARD.as_bytes()).unwrap(), &ops, &stop);
        assert_eq!(asked.get(), asked_want, "{stops_at}");
        assert_eq!(
            matches!(got, Err(Failed::Stopped)),
            stops_at <= 3,
            "{stops_at}"
        );
    }
}

#[test]
fn connect_binds_each_end_by_the_side_that_faces_the_other() {
    let (shapes, _) = after(json!([
        {"op": "connect", "id": "both", "from": {"id": "a"}, "to": {"id": "b"}, "label": "calls",
         "start_head": "dot", "end_head": "triangle", "dash": "dashed"},
        {"op": "connect", "id": "down", "from": {"id": "a"}, "to": {"x": 100, "y": 400}},
        {"op": "connect", "id": "into", "from": {"x": 500, "y": -200}, "to": {"id": "b"}},
        {"op": "connect", "id": "given", "from": {"id": "a", "anchor": [0.25, 0.75]}, "to": {"id": "t"}},
        {"op": "connect", "id": "loose", "from": {"x": 0, "y": 800}, "to": {"x": 50, "y": 850}},
    ]));
    assert_eq!(
        shapes["both"],
        json!({
            "id": "both", "kind": "arrow",
            "from": {"id": "a", "anchor": [1.0, 0.5]}, "to": {"id": "b", "anchor": [0.0, 0.5]},
            "heads": ["dot", "triangle"], "label": "calls", "stroke": {"dash": "dashed"},
        })
    );
    // A free point is faced by one side; the other end is the point itself.
    assert_eq!(
        shapes["down"]["from"],
        json!({"id": "a", "anchor": [0.5, 1.0]})
    );
    assert_eq!(shapes["down"]["to"], json!({"x": 100, "y": 400}));
    assert_eq!(
        shapes["into"]["to"],
        json!({"id": "b", "anchor": [0.5, 0.0]})
    );
    // A given anchor is kept, and the other end still faces the element.
    assert_eq!(
        shapes["given"]["from"],
        json!({"id": "a", "anchor": [0.25, 0.75]})
    );
    assert_eq!(
        shapes["given"]["to"],
        json!({"id": "t", "anchor": [0.5, 0.0]})
    );
    assert_eq!(shapes["loose"]["from"], json!({"x": 0, "y": 800}));
    assert!(shapes["loose"].get("heads").is_none());
}

#[test]
fn connect_reaches_an_element_made_earlier_in_the_call_and_takes_an_id_of_its_own() {
    let (shapes, edited) = after(json!([
        {"op": "add", "kind": "rect", "id": "api", "x": 0, "y": 900},
        {"op": "add", "kind": "rect", "id": "db", "x": 400, "y": 900},
        {"op": "connect", "from": {"id": "api"}, "to": {"id": "db"}},
        {"op": "connect", "id": "back", "from": {"id": "db"}, "to": {"id": "api"}},
    ]));
    let arrow = &shapes[made(&edited, 2)];
    assert_eq!(arrow["from"]["id"], "api");
    assert_eq!(arrow["to"]["id"], "db");
    assert_eq!(shapes["back"]["kind"], "arrow");
    assert_eq!(made(&edited, 3), "back");
    let taken = json!({"op": "connect", "id": "r", "from": {"id": "a"}, "to": {"id": "b"}});
    assert_eq!(
        error(json!([taken])),
        json!({"code": "invalid_op", "index": 0, "reason": "id_taken", "field": "id", "id": "r"})
    );
}

#[test]
fn connect_refuses_what_the_board_cannot_hold() {
    let connect = |from: Value, to: Value| json!([{"op": "connect", "from": from, "to": to}]);
    let bare = |reason: &str| json!({"code": "invalid_op", "index": 0, "reason": reason});
    let free = json!({"x": 0, "y": 900});
    let hidden = json!([{"op": "connect", "from": free, "to": {"id": "a"}, "label": "\u{7}"}]);
    assert_eq!(error(hidden), invalid("hidden_text", "label"));
    // Two free ends that meet leave nothing to draw.
    assert_eq!(
        error(connect(free.clone(), free.clone())),
        bare("no_extent")
    );
    let anchored = |anchor: Value| connect(json!({"id": "a", "anchor": anchor}), free.clone());
    assert_eq!(
        error(anchored(json!([1.5, 0]))),
        invalid("out_of_range", "from")
    );
    assert_eq!(
        error(anchored(json!([0, -0.01]))),
        invalid("out_of_range", "from")
    );
    // An arrow binds to a rect, ellipse, diamond or text, and not twice to one element.
    for to in [
        json!({"id": "l"}),
        json!({"id": "l", "anchor": [0.5, 0.5]}),
        json!({"id": "f"}),
        json!({"id": "r"}),
    ] {
        assert_eq!(
            error(connect(free.clone(), to.clone())),
            bare("unbindable"),
            "{to}"
        );
    }
    assert_eq!(
        error(connect(json!({"id": "a"}), json!({"id": "a"}))),
        bare("unbindable")
    );
    // An id that is not on the board is echoed only when it has an id's form.
    assert_eq!(
        error(connect(json!({"id": "nope"}), free.clone())),
        json!({"code": "invalid_op", "index": 0, "reason": "unknown_id", "field": "from", "id": "nope"})
    );
    assert_eq!(
        error(connect(free, json!({"id": "no pe"}))),
        invalid("unknown_id", "to")
    );
}
