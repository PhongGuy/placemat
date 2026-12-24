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
        {"op": "add", "kind": "text", "id": "note", "x": 0, "y": 1700, "content": "x", "stroke_colour": "#e03131"},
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
    assert_eq!(shapes["note"]["stroke"], json!({"colour": "#e03131"}));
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
        {"op": "connect", "id": "given_to", "from": {"id": "a"}, "to": {"id": "b", "anchor": [0.25, 0.75]}},
        {"op": "connect", "id": "given_both", "from": {"id": "a", "anchor": [0.75, 0.25]},
         "to": {"id": "b", "anchor": [0.25, 0.75]}},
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
    // The same holds for an anchor on `to`, and for one on each end.
    let ends = |id: &str| json!([shapes[id]["from"], shapes[id]["to"]]);
    let to = json!({"id": "b", "anchor": [0.25, 0.75]});
    assert_eq!(
        [ends("given_to"), ends("given_both")],
        [
            json!([{"id": "a", "anchor": [1.0, 0.5]}, to]),
            json!([{"id": "a", "anchor": [0.75, 0.25]}, to]),
        ]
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

#[test]
fn connect_names_the_first_thing_wrong_in_a_fixed_order() {
    // An op wrong in every way, put right one step at a time.
    let mut op = json!({
        "op": "connect", "x": 5, "id": "has space", "stroke_colour": "red", "label": "\u{7}",
        "from": {"id": "gone"}, "to": {"id": "lost"},
    });
    let unknown = |field: &str, id: &str| json!({"code": "invalid_op", "index": 0, "reason": "unknown_id", "field": field, "id": id});
    let steps = [
        (json!({}), invalid("unexpected_field", "x")),
        (json!({"x": null}), invalid("bad_id", "id")),
        // `r` is on the board: its id is refused before either end is looked up.
        (
            json!({"id": "r"}),
            json!({"code": "invalid_op", "index": 0, "reason": "id_taken", "field": "id", "id": "r"}),
        ),
        (json!({"id": "new"}), invalid("bad_colour", "stroke_colour")),
        (
            json!({"stroke_colour": "#e03131"}),
            invalid("hidden_text", "label"),
        ),
        (json!({"label": "calls"}), unknown("from", "gone")),
        (json!({"from": {"id": "a"}}), unknown("to", "lost")),
        // A line holds no arrow, which only the whole arrow shows.
        (
            json!({"to": {"id": "l"}}),
            json!({"code": "invalid_op", "index": 0, "reason": "unbindable"}),
        ),
    ];
    for (fix, want) in steps {
        op.as_object_mut()
            .unwrap()
            .extend(fix.as_object().unwrap().clone());
        assert_eq!(error(json!([op])), want, "{op}");
    }
    op["to"] = json!({"id": "b"});
    let (shapes, _) = after(json!([op]));
    assert_eq!(shapes["new"]["label"], "calls");
}

/// The `x`, `y`, `w`, `h` of element `id`.
fn frame(shapes: &BTreeMap<String, Value>, id: &str) -> [i64; 4] {
    ["x", "y", "w", "h"].map(|key| shapes[id][key].as_i64().unwrap())
}

#[test]
fn place_puts_a_box_at_its_corner_and_keeps_a_side_that_was_not_given() {
    let (shapes, edited) = after(json!([
        {"op": "place", "id": "a", "x": 30, "y": -40},
        {"op": "place", "id": "b", "x": 400, "y": 0, "w": 320},
    ]));
    assert!(edited.changed);
    assert_eq!(edited.ids, [None, None]);
    assert_eq!(frame(&shapes, "a"), [30, -40, 200, 100]);
    assert_eq!(frame(&shapes, "b"), [400, 0, 320, 100]);
    let (shapes, _) = after(json!([{"op": "place", "id": "a", "x": 0, "y": 0, "w": 7, "h": 9}]));
    assert_eq!(frame(&shapes, "a"), [0, 0, 7, 9]);
    // The arrow bound to both boxes is still bound to them.
    assert_eq!(shapes["r"]["from"]["id"], "a");
}

#[test]
fn place_where_read_board_says_an_element_is_changes_nothing() {
    let (before, _) = after(json!([]));
    for id in ["a", "b", "f", "l", "t"] {
        let [x, y, ..] = frame(&before, id);
        let edited = run(BOARD, json!([{"op": "place", "id": id, "x": x, "y": y}])).unwrap();
        assert!(!edited.changed, "{id}");
        assert_eq!(shapes(&edited), before, "{id}");
    }
    // A hand-edited box with a negative width is placed by its stored corner, not its left edge.
    let flipped = BOARD.replacen("size 200 100", "size -200 100", 1);
    let stay = json!([{"op": "place", "id": "a", "x": 0, "y": 0}]);
    assert!(!run(&flipped, stay).unwrap().changed);
    let edited = run(
        &flipped,
        json!([{"op": "place", "id": "a", "x": 0, "y": 0, "h": 50}]),
    )
    .unwrap();
    assert_eq!(frame(&shapes(&edited), "a"), [0, 0, -200, 50]);
}

#[test]
fn place_moves_a_text_a_line_and_a_stroke_to_within_a_unit_of_the_point() {
    let spots = [
        (0, 0),
        (-1234, 567),
        (999, -1),
        (40_000, 40_000),
        (-7, -7),
        (1, 2),
    ];
    for id in ["f", "l", "t"] {
        for (x, y) in spots {
            let op = json!({"op": "place", "id": id, "x": x, "y": y});
            let edited = run(BOARD, json!([op])).unwrap();
            let [got_x, got_y, ..] = frame(&shapes(&edited), id);
            assert!(
                (got_x - x).abs() <= 1 && (got_y - y).abs() <= 1,
                "{id} at ({x}, {y}): ({got_x}, {got_y})"
            );
            // Its size is its own: only where it sits changes.
            let (before, _) = after(json!([]));
            let ([.., w, h], [.., was_w, was_h]) =
                (frame(&shapes(&edited), id), frame(&before, id));
            assert!(
                (w - was_w).abs() <= 1 && (h - was_h).abs() <= 1,
                "{id}: {w} by {h}"
            );
        }
    }
}

#[test]
fn place_refuses_a_size_on_what_has_none_an_arrow_and_an_unknown_id() {
    let place = |extra: Value| {
        let mut op = json!({"op": "place", "x": 0, "y": 0});
        op.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        error(json!([op]))
    };
    for id in ["t", "l", "f"] {
        assert_eq!(
            place(json!({"id": id, "w": 50})),
            invalid("unexpected_field", "w"),
            "{id}"
        );
        assert_eq!(
            place(json!({"id": id, "h": 50})),
            invalid("unexpected_field", "h"),
            "{id}"
        );
    }
    assert_eq!(place(json!({"id": "r"})), invalid("wrong_kind", "id"));
    assert_eq!(place(json!({"id": "a", "w": 0})), invalid("no_extent", "w"));
    assert_eq!(
        place(json!({"id": "a", "h": -1})),
        invalid("no_extent", "h")
    );
    assert_eq!(
        place(json!({"id": "zz"})),
        json!({"code": "invalid_op", "index": 0, "reason": "unknown_id", "field": "id", "id": "zz"})
    );
    let far = json!({"code": "invalid_op", "index": 0, "reason": "out_of_range"});
    assert_eq!(
        error(json!([{"op": "place", "id": "a", "x": 16_777_217, "y": 0}])),
        far
    );
    assert_eq!(
        error(json!([{"op": "place", "id": "t", "x": 0, "y": -16_777_217}])),
        far
    );
}

#[test]
fn restyle_writes_the_stroke_and_heads_into_every_listed_element_that_takes_them() {
    let (shapes, edited) = after(json!([
        {"op": "restyle", "ids": ["a", "t", "r"], "stroke_colour": "#e03131", "width": 4, "roughness": 2.5,
         "dash": "dashed", "start_head": "bar", "end_head": "none"},
    ]));
    assert!(edited.changed);
    assert_eq!(edited.ids, [None]);
    let stroke = json!({"colour": "#e03131", "width": 4.0, "roughness": 2.5, "dash": "dashed"});
    assert_eq!(shapes["a"]["stroke"], stroke);
    assert_eq!(shapes["r"]["stroke"], stroke);
    assert_eq!(shapes["r"]["heads"], json!(["bar", "none"]));
    // A text takes the colour alone, and a box takes no heads.
    assert_eq!(shapes["t"]["stroke"], json!({"colour": "#e03131"}));
    assert!(shapes["a"].get("heads").is_none());
    assert!(
        shapes["b"].get("stroke").is_none(),
        "an unlisted element changed"
    );
}

#[test]
fn restyle_fills_by_colour_pattern_or_both_and_none_empties() {
    // `a` is unfilled and `b` is filled solid.
    let fill = |extra: Value| {
        let mut op = json!({"op": "restyle", "ids": ["a", "b"]});
        op.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let (shapes, edited) = after(json!([op]));
        (
            shapes["a"].get("fill").cloned(),
            shapes["b"].get("fill").cloned(),
            edited.changed,
        )
    };
    let filled = |colour: &str, style: &str| Some(json!({"colour": colour, "style": style}));
    // A colour alone: hachure where there was no fill, the pattern kept where there was one.
    assert_eq!(
        fill(json!({"fill_colour": "#ffc9c9"})),
        (
            filled("#ffc9c9", "hachure"),
            filled("#ffc9c9", "solid"),
            true
        )
    );
    // A colour with a pattern sets both on both.
    assert_eq!(
        fill(json!({"fill_colour": "#ffc9c9", "fill_style": "zigzag"})),
        (
            filled("#ffc9c9", "zigzag"),
            filled("#ffc9c9", "zigzag"),
            true
        )
    );
    // On `b` only the second of the two changes lands, and the op still counts as a change.
    assert_eq!(
        fill(json!({"fill_colour": "#a5d8ff", "fill_style": "hachure"})),
        (
            filled("#a5d8ff", "hachure"),
            filled("#a5d8ff", "hachure"),
            true
        )
    );
    let pattern_only =
        json!([{"op": "restyle", "ids": ["b"], "fill_colour": "#a5d8ff", "fill_style": "hachure"}]);
    assert!(run(BOARD, pattern_only).unwrap().changed);
    // A pattern alone restyles a fill and leaves an unfilled box unfilled.
    assert_eq!(
        fill(json!({"fill_style": "cross-hatch"})),
        (None, filled("#a5d8ff", "cross-hatch"), true)
    );
    assert_eq!(fill(json!({"fill_colour": "none"})), (None, None, true));
}

#[test]
fn a_restyle_that_leaves_every_element_equal_changes_nothing() {
    for op in [
        json!({"op": "restyle", "ids": ["a"], "width": 2, "roughness": 1, "dash": "solid", "stroke_colour": "#1e1e1e"}),
        json!({"op": "restyle", "ids": ["a"], "fill_colour": "none"}),
        json!({"op": "restyle", "ids": ["b"], "fill_colour": "#a5d8ff", "fill_style": "solid"}),
    ] {
        assert!(!run(BOARD, json!([op.clone()])).unwrap().changed, "{op}");
    }
}

/// One `restyle` of `ids` with the fields of `style`.
fn restyled(ids: &[&str], style: &Value) -> Value {
    let mut op = style.clone();
    op["op"] = json!("restyle");
    op["ids"] = json!(ids);
    json!([op])
}

#[test]
fn restyle_refuses_a_field_that_suits_no_listed_element() {
    let rows: [(&[&str], Value, &str); 14] = [
        // A text takes a colour alone, a stroke of the pen a colour and a width.
        (&["t"], json!({"width": 4}), "width"),
        (&["t"], json!({"roughness": 2}), "roughness"),
        (&["t"], json!({"dash": "dotted"}), "dash"),
        (&["f"], json!({"roughness": 2}), "roughness"),
        (&["f", "t"], json!({"dash": "dotted"}), "dash"),
        // Only a box takes a fill, and only an arrow takes heads.
        (&["r"], json!({"fill_colour": "none"}), "fill_colour"),
        (&["l", "t"], json!({"fill_style": "solid"}), "fill_style"),
        (&["a", "b"], json!({"start_head": "dot"}), "start_head"),
        (&["l"], json!({"end_head": "dot"}), "end_head"),
        // The value an element already shows is refused too: the field is what does not fit.
        (&["a"], json!({"end_head": "none"}), "end_head"),
        // A field that suits does not carry one that does not.
        (
            &["t"],
            json!({"stroke_colour": "#e03131", "width": 4}),
            "width",
        ),
        // Each of these fits one of the two, but the heads fit neither.
        (
            &["a", "f"],
            json!({"width": 4, "fill_colour": "#ffc9c9", "start_head": "bar"}),
            "start_head",
        ),
        // Of several, the first in the schema's order is named.
        (
            &["t", "l"],
            json!({"fill_colour": "#ffc9c9", "end_head": "dot"}),
            "fill_colour",
        ),
        (
            &["t"],
            json!({"end_head": "dot", "dash": "dotted", "roughness": 2}),
            "roughness",
        ),
    ];
    for (ids, style, field) in rows {
        assert_eq!(
            error(restyled(ids, &style)),
            invalid("unexpected_field", field),
            "{ids:?} {style}"
        );
    }
}

#[test]
fn restyle_refuses_a_pattern_alone_when_no_listed_box_is_filled() {
    // As `add` answers a pattern without a colour. `a` is unfilled and `b` is filled.
    let pattern = json!({"fill_style": "zigzag"});
    for ids in [&["a"][..], &["a", "t"]] {
        assert_eq!(
            error(restyled(ids, &pattern)),
            invalid("missing_field", "fill_colour"),
            "{ids:?}"
        );
    }
    // It is found at the pattern's place in the schema: after the dash, before the heads.
    assert_eq!(
        error(restyled(
            &["a"],
            &json!({"fill_style": "zigzag", "end_head": "dot"})
        )),
        invalid("missing_field", "fill_colour")
    );
    // One filled box is enough, and an earlier op may be what filled it.
    let edited = run(BOARD, restyled(&["a", "t", "b"], &pattern)).unwrap();
    let mixed = shapes(&edited);
    assert!(edited.changed && mixed["a"].get("fill").is_none());
    assert_eq!(mixed["b"]["fill"]["style"], "zigzag");
    // Every kind of box counts, not only a rect.
    let styles = ["ellipse", "diamond"].map(|kind| {
        let ops = json!([
            {"op": "add", "kind": kind, "id": "n", "x": 0, "y": 900, "fill_colour": "#ffc9c9"},
            {"op": "restyle", "ids": ["n"], "fill_style": "zigzag"},
        ]);
        run(BOARD, ops)
            .map(|edited| shapes(&edited)["n"]["fill"]["style"].clone())
            .map_err(|refused| format!("{kind}: {refused:?}"))
    });
    assert_eq!(styles, [Ok(json!("zigzag")), Ok(json!("zigzag"))]);
    let filled = json!([
        {"op": "restyle", "ids": ["a"], "fill_colour": "#ffc9c9"},
        {"op": "restyle", "ids": ["a"], "fill_style": "zigzag"},
    ]);
    let (shapes, _) = after(filled);
    assert_eq!(
        shapes["a"]["fill"],
        json!({"colour": "#ffc9c9", "style": "zigzag"})
    );
}

#[test]
fn restyle_looks_at_the_ids_then_the_values_then_what_the_fields_suit() {
    // A text takes neither a fill nor a width, so each of these is wrong in two ways.
    assert_eq!(
        error(restyled(&["t", "gone"], &json!({"fill_colour": "blue"}))),
        json!({"code": "invalid_op", "index": 0, "reason": "unknown_id", "field": "ids", "id": "gone"})
    );
    assert_eq!(
        error(restyled(&["t"], &json!({"fill_colour": "blue"}))),
        invalid("bad_colour", "fill_colour")
    );
    assert_eq!(
        error(restyled(&["t"], &json!({"width": 101, "dash": "solid"}))),
        invalid("out_of_range", "width")
    );
}

#[test]
fn restyle_refuses_an_unknown_id_a_bad_colour_and_a_number_out_of_range() {
    let restyle = |extra: Value| {
        let mut op = json!({"op": "restyle", "ids": ["a"]});
        op.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        error(json!([op]))
    };
    assert_eq!(
        restyle(json!({"ids": ["a", "gone"], "width": 3})),
        json!({"code": "invalid_op", "index": 0, "reason": "unknown_id", "field": "ids", "id": "gone"})
    );
    assert_eq!(
        restyle(json!({"ids": ["a", "no pe"], "width": 3})),
        invalid("unknown_id", "ids")
    );
    assert_eq!(
        restyle(json!({"stroke_colour": "#12345g"})),
        invalid("bad_colour", "stroke_colour")
    );
    assert_eq!(
        restyle(json!({"fill_colour": "blue"})),
        invalid("bad_colour", "fill_colour")
    );
    assert_eq!(
        restyle(json!({"width": 101})),
        invalid("out_of_range", "width")
    );
    assert_eq!(
        restyle(json!({"roughness": 11})),
        invalid("out_of_range", "roughness")
    );
}

#[test]
fn move_shifts_every_listed_element_and_a_repeated_id_moves_once() {
    let (shapes, edited) =
        after(json!([{"op": "move", "ids": ["a", "t", "a"], "dx": 15, "dy": -25}]));
    assert!(edited.changed);
    assert_eq!(edited.ids, [None]);
    assert_eq!(frame(&shapes, "a"), [15, -25, 200, 100]);
    let (before, _) = after(json!([]));
    let ([x, y, ..], [was_x, was_y, ..]) = (frame(&shapes, "t"), frame(&before, "t"));
    assert_eq!((x - was_x, y - was_y), (15, -25));
    assert_eq!(frame(&shapes, "b"), [400, 0, 200, 100]);
    // The arrow was not listed: it stays bound to the box that moved and follows it.
    assert_eq!(
        shapes["r"]["from"],
        json!({"id": "a", "anchor": [1.0, 0.5]})
    );
    // A listed arrow whose boxes stay behind is freed where it was drawn, then moved.
    let (shapes, _) = after(json!([{"op": "move", "ids": ["r"], "dx": 0, "dy": 50}]));
    assert!(shapes["r"]["from"].get("id").is_none(), "{}", shapes["r"]);
    assert_eq!(shapes["r"]["from"]["y"], 100);
}

#[test]
fn a_move_by_nothing_changes_nothing_and_one_off_the_board_is_refused() {
    let edited = run(
        BOARD,
        json!([{"op": "move", "ids": ["a", "b"], "dx": 0, "dy": 0}]),
    )
    .unwrap();
    assert!(!edited.changed);
    assert_eq!(
        error(json!([{"op": "move", "ids": ["a"], "dx": 2_000_000_000, "dy": 0}])),
        json!({"code": "invalid_op", "index": 0, "reason": "out_of_range"})
    );
    assert_eq!(
        error(json!([{"op": "move", "ids": ["a", "q"], "dx": 1, "dy": 1}])),
        json!({"code": "invalid_op", "index": 0, "reason": "unknown_id", "field": "ids", "id": "q"})
    );
}

#[test]
fn label_sets_a_texts_content_and_a_box_or_arrow_label_and_blank_removes_a_label() {
    let (shapes, edited) = after(json!([
        {"op": "label", "id": "t", "text": "Goodbye\nnow"},
        {"op": "label", "id": "a", "text": "Gateway"},
        {"op": "label", "id": "r", "text": "HTTPS"},
    ]));
    assert!(edited.changed);
    assert_eq!(edited.ids, [None, None, None]);
    assert_eq!(shapes["t"]["content"], "Goodbye\nnow");
    assert_eq!(shapes["a"]["label"], "Gateway");
    assert_eq!(shapes["r"]["label"], "HTTPS");
    // The same text again is no change; a blank one takes a label away.
    let again = json!([
        {"op": "label", "id": "a", "text": "Gateway"},
        {"op": "label", "id": "a", "text": "Gateway"},
        {"op": "label", "id": "a", "text": " "},
        {"op": "label", "id": "a", "text": ""},
    ]);
    let (shapes, _) = after(again);
    assert!(shapes["a"].get("label").is_none(), "{}", shapes["a"]);
    let same = run(BOARD, json!([{"op": "label", "id": "t", "text": "Hello"}])).unwrap();
    assert!(!same.changed);
    // A CRLF or a lone CR is a line break, stored as a newline.
    let (shapes, _) = after(json!([
        {"op": "label", "id": "t", "text": "one\r\ntwo\rthree"},
        {"op": "label", "id": "a", "text": "up\r\ndown"},
    ]));
    assert_eq!(shapes["t"]["content"], "one\ntwo\nthree");
    assert_eq!(shapes["a"]["label"], "up\ndown");
}

#[test]
fn label_refuses_a_blank_text_a_kind_without_text_and_text_the_board_cannot_hold() {
    let label = |id: &str, text: &str| error(json!([{"op": "label", "id": id, "text": text}]));
    // A blank free text would be a deleted one, which is `delete`'s to ask for.
    assert_eq!(label("t", ""), invalid("blank_text", "text"));
    assert_eq!(label("t", " \n "), invalid("blank_text", "text"));
    assert_eq!(label("l", "hi"), invalid("wrong_kind", "id"));
    assert_eq!(label("f", "hi"), invalid("wrong_kind", "id"));
    assert_eq!(label("a", "a\u{202e}b"), invalid("hidden_text", "text"));
    // A line ending is let through, and a hidden character beside it is still refused.
    assert_eq!(
        label("t", "one\r\n\u{200b}two"),
        invalid("hidden_text", "text")
    );
    assert_eq!(label("t", "\r\n"), invalid("blank_text", "text"));
    assert_eq!(
        label("a", &"x\n".repeat(16)),
        json!({"code": "invalid_op", "index": 0, "reason": "out_of_range"})
    );
    assert_eq!(
        label("zz", "hi"),
        json!({"code": "invalid_op", "index": 0, "reason": "unknown_id", "field": "id", "id": "zz"})
    );
}

#[test]
fn delete_removes_the_listed_elements_and_frees_the_arrows_bound_to_them() {
    // A repeated id counts once, and an optional field given as null is an absent one.
    let (shapes, edited) = after(json!([{"op": "delete", "ids": ["a", "t", "a"], "id": null}]));
    assert!(edited.changed);
    assert_eq!(edited.ids, [None]);
    assert_eq!(edited.batch.board().len(), 4);
    assert!(!shapes.contains_key("a") && !shapes.contains_key("t"));
    // The arrow stays, with its `from` end free where it was painted.
    assert_eq!(shapes["r"]["from"]["y"], 50);
    assert!(shapes["r"]["from"].get("id").is_none(), "{}", shapes["r"]);
    assert_eq!(shapes["r"]["to"]["id"], "b");
}

#[test]
fn a_deleted_id_is_unknown_to_the_ops_after_it_and_free_for_a_new_element() {
    let gone = |index: usize, field: &str| json!({"code": "invalid_op", "index": index, "reason": "unknown_id", "field": field, "id": "a"});
    let delete = json!({"op": "delete", "ids": ["a"]});
    assert_eq!(
        error(json!([delete, {"op": "move", "ids": ["a"], "dx": 1, "dy": 1}])),
        gone(1, "ids")
    );
    assert_eq!(error(json!([delete, delete])), gone(1, "ids"));
    assert_eq!(
        error(json!([delete, {"op": "label", "id": "a", "text": "x"}])),
        gone(1, "id")
    );
    assert_eq!(
        error(json!([delete, {"op": "connect", "from": {"id": "a"}, "to": {"id": "b"}}])),
        gone(1, "from")
    );
    // A caller's id serves the ops after it, is free again once deleted, and can be reused.
    let (shapes, edited) = after(json!([
        {"op": "add", "kind": "rect", "id": "n", "x": 0, "y": 900},
        {"op": "label", "id": "n", "text": "first"},
        {"op": "delete", "ids": ["n", "a"]},
        {"op": "add", "kind": "ellipse", "id": "n", "x": 0, "y": 900},
        {"op": "add", "kind": "text", "id": "a", "x": 0, "y": 1100, "content": "again"},
    ]));
    assert_eq!(
        edited.ids,
        [
            Some("n".to_owned()),
            None,
            None,
            Some("n".to_owned()),
            Some("a".to_owned())
        ]
    );
    assert_eq!(shapes["n"]["kind"], "ellipse");
    assert!(shapes["n"].get("label").is_none());
    assert_eq!(shapes["a"]["kind"], "text");
}

#[test]
fn an_edit_never_writes_through_a_link_swapped_in_for_the_boards_folder() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use placemat_core::board::{ElementId, Kind};
    use rustix::fs::{CWD, RenameFlags, renameat_with};

    use super::{EditArgs, edit_board};
    use crate::beneath::{Root, Steps};
    use crate::error::ToolError;

    let keep = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let [root, outside] = [0, 1].map(|i| std::fs::canonicalize(keep[i].path()).unwrap());
    let (sub, link) = (root.join("sub"), root.join("link"));
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("b.board"), BOARD).unwrap();
    std::fs::write(outside.join("b.board"), BOARD).unwrap();
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let served = Root::new(root.clone());
    let step =
        json!({"path": "sub/b.board", "ops": [{"op": "move", "ids": ["a"], "dx": 1, "dy": 0}]});
    let args: EditArgs = serde_json::from_value(step).unwrap();
    let done = AtomicBool::new(false);
    let started = Instant::now();
    let (mut landed, mut refused) = (0, 0);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            // Exchanged twice a turn, so `sub` ends as the real folder; in between it is a link
            // that leads out of the root.
            while !done.load(Ordering::SeqCst) {
                for _ in 0..2 {
                    let _ = renameat_with(CWD, &sub, CWD, &link, RenameFlags::EXCHANGE);
                }
            }
        });
        // Two seconds of edits, and 200 at least however slow the disk. Few rounds land on a real
        // one, so with none landed yet it goes on for up to a minute.
        let mut round = 0;
        while round < 200
            || started.elapsed() < Duration::from_secs(2)
            || (landed == 0 && started.elapsed() < Duration::from_secs(60))
        {
            round += 1;
            match edit_board(&served, &args, &Steps::default(), &|| false) {
                // A folder seen as moved after the rename has the edit all the same.
                Ok(_) | Err(Failed::Tool(ToolError::RootUnavailable)) => landed += 1,
                // One seen as moved before the rename has not.
                Err(Failed::Tool(ToolError::NotFound | ToolError::Conflict { revision: None })) => {
                    refused += 1;
                }
                other => {
                    done.store(true, Ordering::SeqCst);
                    panic!("round {round}: {other:?}");
                }
            }
        }
        done.store(true, Ordering::SeqCst);
    });
    println!("{landed} landed, {refused} refused");
    assert!(landed > 0, "no edit landed, so nothing was raced");
    // Nothing outside was written or made, and every edit that landed is in the real board.
    assert_eq!(
        std::fs::read_to_string(outside.join("b.board")).unwrap(),
        BOARD
    );
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1);
    assert_eq!(
        std::fs::read_dir(&sub).unwrap().count(),
        1,
        "a temporary file was left"
    );
    let loaded = board::load(&std::fs::read(sub.join("b.board")).unwrap()).unwrap();
    let a = loaded.board.get(&ElementId::new("a").unwrap()).unwrap();
    let Kind::Rect(b) = &a.kind else {
        panic!("{:?}", a.kind)
    };
    assert_eq!(b.at.x, landed);
}

/// What 200 `place` ops cost when each has to outline a freehand stroke at the point limit:
/// the board's point total in strokes of the most points one may hold.
#[test]
#[ignore = "a measurement: run it by hand with --release -- --ignored --nocapture"]
fn two_hundred_places_of_strokes_at_the_point_limit() {
    let per = board::LIMITS.points_per_element;
    let strokes = board::LIMITS.points_total / per;
    let mut text = String::from("placemat-board version=1\n");
    let mut z = board::ZKey::first();
    for stroke in 0..strokes {
        let points: String = (0..per).map(|i| format!(" {i} {}", (i % 2) * 5)).collect();
        text.push_str(&format!(
            "\nfreedraw \"f{stroke}\" {{\n    at 0 {}\n    seed 1\n    points{points}\n    stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    z \"{}\"\n}}\n",
            stroke * 100,
            z.as_str()
        ));
        z = z.after().unwrap();
    }
    let ops: Vec<Value> = (0..200)
        .map(|i| json!({"op": "place", "id": format!("f{}", i % strokes), "x": 7 * i + 1, "y": 11 * i + 1}))
        .collect();
    let ops: Vec<Op> = serde_json::from_value(Value::Array(ops)).unwrap();
    let loaded = board::load(text.as_bytes()).unwrap();
    let started = std::time::Instant::now();
    let edited = apply_all(loaded, &ops, &|| false).unwrap();
    println!(
        "200 place ops over {strokes} strokes of {per} points: {:?}",
        started.elapsed()
    );
    assert!(edited.changed);
}
