//! `edit_board` through an in-process client: what the decoder refuses, and the fields each op
//! takes.

use serde_json::{Value, json};

use crate::common::{BOX, Harness};

/// A server whose one board, `a.board`, holds the box `a`.
async fn board() -> Harness {
    Harness::start(&[("a.board", BOX)]).await
}

/// The error of an `edit_board` call on `a.board` with `ops`.
async fn refused(h: &Harness, ops: Value) -> Value {
    h.error("edit_board", json!({"path": "a.board", "ops": ops}))
        .await
}

/// What an op that broke a field rule answers.
fn invalid(index: usize, reason: &str, field: &str) -> Value {
    json!({"code": "invalid_op", "index": index, "reason": reason, "field": field})
}

fn on_disk(h: &Harness) -> String {
    std::fs::read_to_string(h.root().join("a.board")).unwrap()
}

#[tokio::test]
async fn a_key_the_schema_does_not_have_is_refused_by_the_decoder() {
    let h = board().await;
    let moved = json!({"op": "move", "ids": ["a"], "dx": 10, "dy": 0});
    let rows = [
        // The words `read_board` nests its styles under.
        json!({"path": "a.board", "ops": [{"op": "restyle", "ids": ["a"], "stroke": {"colour": "#ff0000"}}]}),
        json!({"path": "a.board", "ops": [{"op": "restyle", "ids": ["a"], "fill": {"colour": "#ff0000"}}]}),
        json!({"path": "a.board", "ops": [{"op": "connect", "from": {"x": 0, "y": 0}, "to": {"id": "a"}, "heads": ["none", "arrow"]}]}),
        json!({"path": "a.board", "ops": [{"op": "connect", "from": {"x": 0, "y": 0}, "to": {"target": "a"}}]}),
        // A misspelled `if_revision` must not decode as an absent one, which skips the check.
        json!({"path": "a.board", "if_revison": "0000000000000000", "ops": [moved.clone()]}),
        json!({"path": "a.board", "revision": "0000000000000000", "ops": [moved]}),
    ];
    for args in rows {
        let error = h.error("edit_board", args.clone()).await;
        assert_eq!(error["code"], "invalid_arguments", "{args}");
        let reason = error["reason"].as_str().unwrap();
        assert!(reason.starts_with("unknown field"), "{args}: {reason}");
        assert_eq!(error.as_object().unwrap().len(), 2, "{args}: {error}");
    }
    assert_eq!(on_disk(&h), BOX);
}

#[tokio::test]
async fn a_wrong_type_a_number_past_i32_or_an_unknown_word_is_invalid_arguments() {
    let h = board().await;
    let rows = [
        json!([{"op": "place", "id": "a", "x": "1", "y": 0}]),
        json!([{"op": "place", "id": "a", "x": 2_147_483_648_i64, "y": 0}]),
        json!([{"op": "place", "id": "a", "x": 1.5, "y": 0}]),
        json!([{"op": "resize", "id": "a"}]),
        json!([{"op": "add", "kind": "arrow", "x": 0, "y": 0}]),
        json!([{"op": "restyle", "ids": ["a"], "dash": "wavy"}]),
        json!([{"op": "restyle", "ids": ["a"], "fill_style": "cross_hatch"}]),
        json!([{"op": "restyle", "ids": ["a"], "start_head": "circle"}]),
        json!([{"op": "delete", "ids": "a"}]),
        json!([{"op": "connect", "from": {"id": "a", "anchor": [0.5]}, "to": {"x": 0, "y": 0}}]),
        json!([{"ids": ["a"]}]),
        json!({"op": "delete", "ids": ["a"]}),
    ];
    for ops in rows {
        let error = refused(&h, ops.clone()).await;
        assert_eq!(error["code"], "invalid_arguments", "{ops}");
        assert!(error.get("index").is_none(), "{ops}: {error}");
    }
    for args in [json!({"ops": []}), json!({"path": "a.board"})] {
        let code = h.code("edit_board", args.clone()).await;
        assert_eq!(code, "invalid_arguments", "{args}");
    }
    assert_eq!(
        refused(&h, json!([])).await,
        json!({"code": "invalid_arguments", "reason": "ops is empty"})
    );
    assert_eq!(on_disk(&h), BOX);
}

#[tokio::test]
async fn a_field_from_outside_an_ops_row_is_unexpected_and_named() {
    let h = board().await;
    let free = json!({"x": 0, "y": 0});
    let rows = [
        (
            json!({"op": "add", "kind": "rect", "x": 0, "y": 0, "content": "hi"}),
            "content",
        ),
        (
            json!({"op": "add", "kind": "ellipse", "x": 0, "y": 0, "start_head": "dot"}),
            "start_head",
        ),
        (
            json!({"op": "add", "kind": "text", "x": 0, "y": 0, "content": "hi", "label": "hi"}),
            "label",
        ),
        (
            json!({"op": "add", "kind": "text", "x": 0, "y": 0, "content": "hi", "fill_colour": "#ff0000"}),
            "fill_colour",
        ),
        (
            json!({"op": "add", "kind": "line", "x": 0, "y": 0, "to": free, "label": "hi"}),
            "label",
        ),
        (
            json!({"op": "add", "kind": "line", "x": 0, "y": 0, "to": {"id": "a"}}),
            "to",
        ),
        (
            json!({"op": "connect", "from": free, "to": {"id": "a"}, "x": 5}),
            "x",
        ),
        (
            json!({"op": "connect", "from": free, "to": {"id": "a"}, "fill_colour": "#ff0000"}),
            "fill_colour",
        ),
        (
            json!({"op": "move", "ids": ["a"], "dx": 1, "dy": 1, "x": 5}),
            "x",
        ),
        (
            json!({"op": "place", "id": "a", "x": 0, "y": 0, "dx": 5}),
            "dx",
        ),
        (
            json!({"op": "restyle", "ids": ["a"], "width": 2, "label": "hi"}),
            "label",
        ),
        (
            json!({"op": "label", "id": "a", "text": "hi", "ids": ["a"]}),
            "ids",
        ),
        (json!({"op": "delete", "ids": ["a"], "id": "a"}), "id"),
        // An end is an element or a point, never both, and a point has no anchor.
        (
            json!({"op": "connect", "from": {"id": "a", "x": 0}, "to": free}),
            "from",
        ),
        (
            json!({"op": "connect", "from": free, "to": {"id": "a", "y": 0}}),
            "to",
        ),
        (
            json!({"op": "connect", "from": free, "to": {"anchor": [0.5, 0.5], "x": 9, "y": 9}}),
            "to",
        ),
        (
            json!({"op": "connect", "from": free, "to": {"anchor": [0.5, 0.5], "x": 9}}),
            "to",
        ),
        // A line ends at a point, so no part of an element belongs there.
        (
            json!({"op": "add", "kind": "line", "x": 0, "y": 0, "to": {"anchor": [0.5, 0.5]}}),
            "to",
        ),
        (
            json!({"op": "add", "kind": "line", "x": 0, "y": 0, "to": {"anchor": [0.5, 0.5], "x": 9, "y": 9}}),
            "to",
        ),
        // A text takes a colour and no other stroke field, as `restyle` has it.
        (
            json!({"op": "add", "kind": "text", "x": 0, "y": 0, "content": "hi", "width": 2}),
            "width",
        ),
        (
            json!({"op": "add", "kind": "text", "x": 0, "y": 0, "content": "hi", "roughness": 1}),
            "roughness",
        ),
        (
            json!({"op": "add", "kind": "text", "x": 0, "y": 0, "content": "hi", "stroke_colour": "#ff0000", "dash": "solid"}),
            "dash",
        ),
        // No fill has no pattern.
        (
            json!({"op": "add", "kind": "rect", "x": 0, "y": 0, "fill_colour": "none", "fill_style": "solid"}),
            "fill_style",
        ),
        (
            json!({"op": "restyle", "ids": ["a"], "fill_colour": "none", "fill_style": "solid"}),
            "fill_style",
        ),
        // Of several stray fields, the first in the schema's order is named.
        (
            json!({"op": "delete", "ids": ["a"], "text": "hi", "y": 1, "kind": "rect"}),
            "kind",
        ),
    ];
    for (op, field) in rows {
        let error = refused(&h, json!([op])).await;
        assert_eq!(error, invalid(0, "unexpected_field", field), "{op}");
    }
    assert_eq!(on_disk(&h), BOX);
}

#[tokio::test]
async fn a_required_field_that_is_absent_is_missing_and_named() {
    let h = board().await;
    let free = json!({"x": 0, "y": 0});
    let rows = [
        (json!({"op": "add", "x": 0, "y": 0}), "kind"),
        (json!({"op": "add", "kind": "rect", "x": 0}), "y"),
        (
            json!({"op": "add", "kind": "text", "x": 0, "y": 0}),
            "content",
        ),
        (json!({"op": "add", "kind": "line", "x": 0, "y": 0}), "to"),
        (json!({"op": "connect", "from": free}), "to"),
        (json!({"op": "move", "ids": ["a"], "dx": 1}), "dy"),
        (json!({"op": "place", "x": 0, "y": 0}), "id"),
        (json!({"op": "restyle", "width": 2}), "ids"),
        (json!({"op": "label", "id": "a"}), "text"),
        (json!({"op": "delete"}), "ids"),
        // An empty list names nothing to change.
        (json!({"op": "move", "ids": [], "dx": 1, "dy": 1}), "ids"),
        (json!({"op": "restyle", "ids": [], "width": 2}), "ids"),
        (json!({"op": "delete", "ids": []}), "ids"),
        // A new box takes both sides or neither.
        (
            json!({"op": "add", "kind": "rect", "x": 0, "y": 0, "w": 50}),
            "h",
        ),
        (
            json!({"op": "add", "kind": "diamond", "x": 0, "y": 0, "h": 50}),
            "w",
        ),
        // A pattern on a new box needs its colour.
        (
            json!({"op": "add", "kind": "rect", "x": 0, "y": 0, "fill_style": "solid"}),
            "fill_colour",
        ),
        // An end with neither an element nor a whole point.
        (json!({"op": "connect", "from": {}, "to": free}), "from"),
        (json!({"op": "connect", "from": free, "to": {"x": 4}}), "to"),
        // An anchor says where on an element, and names none.
        (
            json!({"op": "connect", "from": {"anchor": [0.5, 0.5]}, "to": free}),
            "from",
        ),
        (
            json!({"op": "connect", "from": free, "to": {"anchor": [0.5, 0.5]}}),
            "to",
        ),
        // What is missing is named before what is stray.
        (json!({"op": "move", "ids": ["a"], "x": 5, "y": 5}), "dx"),
    ];
    for (op, field) in rows {
        let error = refused(&h, json!([op])).await;
        assert_eq!(error, invalid(0, "missing_field", field), "{op}");
    }
    // A restyle that changes no style: no one field is the cause, so none is named.
    assert_eq!(
        refused(&h, json!([{"op": "restyle", "ids": ["a"]}])).await,
        json!({"code": "invalid_op", "index": 0, "reason": "missing_field"})
    );
    assert_eq!(on_disk(&h), BOX);
}

#[tokio::test]
async fn the_first_op_that_breaks_a_rule_refuses_the_call_under_its_index() {
    let h = board().await;
    let good = json!({"op": "move", "ids": ["a"], "dx": 10, "dy": 0});
    let stray = json!({"op": "delete", "ids": ["a"], "w": 5});
    let missing = json!({"op": "label", "id": "a"});
    assert_eq!(
        refused(&h, json!([good, good, stray, missing])).await,
        invalid(2, "unexpected_field", "w")
    );
    assert_eq!(
        refused(&h, json!([good, missing, stray])).await,
        invalid(1, "missing_field", "text")
    );
    assert_eq!(on_disk(&h), BOX);
}
