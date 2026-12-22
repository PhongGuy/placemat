//! `edit_board` through an in-process client: what the decoder refuses, and the fields each op
//! takes.

use serde_json::json;

use crate::common::{BOX, Harness};

/// A server whose one board, `a.board`, holds the box `a`.
async fn board() -> Harness {
    Harness::start(&[("a.board", BOX)]).await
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
