//! The handshake, the tool list and the wrapper, before any tool reads a file.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::common::{Harness, NOTICE};

#[tokio::test]
async fn the_server_names_itself_and_carries_the_notice() {
    let h = Harness::start(&[]).await;
    let info = h.info();
    let server = info.server_info.as_ref().unwrap();
    assert_eq!(server.name, "placemat");
    assert_eq!(server.version, env!("CARGO_PKG_VERSION"));
    assert!(info.instructions.as_deref().unwrap().contains(NOTICE));
}

/// No word a strict client may reject, at any depth.
fn assert_flat(schema: &Value, tool: &str) {
    match schema {
        Value::Object(map) => {
            for (key, value) in map {
                let banned = ["$ref", "$defs", "anyOf", "oneOf", "allOf", "default"];
                assert!(!banned.contains(&key.as_str()), "{tool}: {key} in {schema}");
                assert!(
                    key != "type" || value.is_string(),
                    "{tool}: type array in {schema}"
                );
                assert_flat(value, tool);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| assert_flat(item, tool)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[tokio::test]
async fn every_tool_is_listed_with_its_hints_and_a_flat_schema() {
    let h = Harness::start(&[]).await;
    let tools: Vec<Value> = h
        .tools()
        .await
        .iter()
        .map(|t| serde_json::to_value(t).unwrap())
        .collect();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, TOOLS);
    for tool in &tools {
        let name = tool["name"].as_str().unwrap();
        let hints = match name {
            "create_board" => {
                json!({"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false})
            }
            "edit_board" => {
                json!({"readOnlyHint": false, "destructiveHint": true, "openWorldHint": false})
            }
            _ => json!({"readOnlyHint": true, "openWorldHint": false}),
        };
        assert_eq!(tool["annotations"], hints, "{name}");
        assert!(tool.get("outputSchema").is_none(), "{name}");
        assert_flat(&tool["inputSchema"], name);
    }
    let named = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap();
    let (list, read) = (named("list_boards"), named("read_board"));
    assert!(list["inputSchema"].get("required").is_none(), "{list}");
    assert_eq!(list["inputSchema"]["properties"]["under"]["type"], "string");
    for word in ["truncated", "`under`"] {
        assert!(
            list["description"].as_str().unwrap().contains(word),
            "{word}"
        );
    }
    let schema = &read["inputSchema"];
    assert_eq!(schema["required"], json!(["path"]));
    assert_eq!(
        schema["properties"]["region"]["required"],
        json!(["x", "y", "w", "h"])
    );
    assert_eq!(
        schema["properties"]["region"]["properties"]["w"]["minimum"],
        0
    );
    assert!(
        schema["properties"]["region"]["properties"]["x"]
            .get("minimum")
            .is_none()
    );
    assert_eq!(schema["properties"]["limit"]["minimum"], 1);
    assert_eq!(schema["properties"]["limit"]["maximum"], 500);
    for word in ["written by a newer Placemat", "next_offset", "revision"] {
        assert!(
            read["description"].as_str().unwrap().contains(word),
            "{word}"
        );
    }
    let render = &named("render_board")["inputSchema"];
    assert_eq!(render["required"], json!(["path"]));
    assert_eq!(
        render["properties"]["region"]["required"],
        json!(["x", "y", "w", "h"])
    );
    assert_eq!(render["properties"]["max_side"]["minimum"], 256);
    assert_eq!(render["properties"]["max_side"]["maximum"], 1568);
}

/// Compares the tool list `h` serves with `tests/golden/{file}`, or writes it there under
/// `PLACEMAT_BLESS=1`.
async fn assert_golden(h: &Harness, file: &str) {
    // Schemas are JSON maps, and whether a map keeps insertion order depends on what else
    // is in the build. Sorting their keys gives a workspace and a single-crate run one text.
    let mut tools = h.tools().await;
    for tool in &mut tools {
        let mut schema = Value::Object(tool.input_schema.as_ref().clone());
        schema.sort_all_objects();
        tool.input_schema = Arc::new(schema.as_object().unwrap().clone());
    }
    let now = serde_json::to_string_pretty(&tools).unwrap() + "\n";
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(file);
    let bless = std::env::var("PLACEMAT_BLESS").is_ok_and(|v| v == "1");
    assert!(
        !(bless && std::env::var_os("CI").is_some()),
        "PLACEMAT_BLESS=1 is refused under CI"
    );
    if bless {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &now).unwrap();
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}; bless it once with PLACEMAT_BLESS=1",
            path.display()
        )
    });
    assert_eq!(
        committed, now,
        "tools/list drifted from tests/golden/{file}"
    );
}

/// The tools a server started without `--read-only` lists, in the order it lists them.
const TOOLS: &[&str] = if cfg!(unix) {
    &[
        "create_board",
        "edit_board",
        "list_boards",
        "read_board",
        "render_board",
    ]
} else {
    &["list_boards", "read_board", "render_board"]
};

#[cfg(unix)]
#[tokio::test]
async fn create_board_takes_one_path_and_says_what_to_do_after_a_lost_answer() {
    let h = Harness::start(&[]).await;
    let tools = h.tools().await;
    let create = tools.iter().find(|t| t.name == "create_board").unwrap();
    let schema = Value::Object(create.input_schema.as_ref().clone());
    assert_eq!(schema["required"], json!(["path"]));
    assert_eq!(schema["properties"]["path"]["type"], "string");
    assert_eq!(schema["properties"].as_object().unwrap().len(), 1);
    let description = create.description.as_deref().unwrap();
    for word in [
        "exists",
        "timed_out",
        "call again",
        "list_boards",
        "busy",
        "unconfirmed",
        "write_failed",
        "root_unavailable",
        "or in the served folder itself",
        "invalid_path",
        "hidden character",
        "direction mark",
        "joiner",
        "255 bytes",
        "241 bytes",
    ] {
        assert!(description.contains(word), "{word}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn edit_board_takes_one_flat_op_object_that_is_closed_at_every_level() {
    let h = Harness::start(&[]).await;
    let tools = h.tools().await;
    let edit = tools.iter().find(|t| t.name == "edit_board").unwrap();
    let schema = Value::Object(edit.input_schema.as_ref().clone());
    assert_flat(&schema, "edit_board");
    assert_eq!(schema["required"], json!(["path", "ops"]));
    assert_eq!(schema["properties"].as_object().unwrap().len(), 3);
    assert_eq!(schema["properties"]["if_revision"]["type"], "string");
    let ops = &schema["properties"]["ops"];
    assert_eq!(
        (&ops["minItems"], &ops["maxItems"]),
        (&json!(1), &json!(200))
    );
    let op = &ops["items"];
    assert_eq!(op["type"], "object");
    assert_eq!(op["required"], json!(["op"]));
    let fields = op["properties"].as_object().unwrap();
    assert_eq!(fields.len(), 23, "{:?}", fields.keys().collect::<Vec<_>>());
    // Closed: a key from outside the schema is the decoder's to refuse, at each level.
    let (from, to) = (&fields["from"], &fields["to"]);
    for (level, object) in [
        ("arguments", &schema),
        ("op", op),
        ("from", from),
        ("to", to),
    ] {
        assert_eq!(object["additionalProperties"], false, "{level}");
    }
    // Every enum is a plain list of words, with no description per word.
    let words = |field: &str| json!({"type": "string", "enum": fields[field]["enum"]});
    let enums = [
        (
            "op",
            json!([
                "add", "connect", "move", "place", "restyle", "label", "delete"
            ]),
        ),
        (
            "kind",
            json!(["rect", "ellipse", "diamond", "text", "line"]),
        ),
        ("dash", json!(["solid", "dashed", "dotted"])),
        (
            "fill_style",
            json!(["hachure", "cross-hatch", "solid", "zigzag"]),
        ),
        (
            "start_head",
            json!(["none", "arrow", "triangle", "bar", "dot"]),
        ),
        (
            "end_head",
            json!(["none", "arrow", "triangle", "bar", "dot"]),
        ),
    ];
    for (field, want) in enums {
        assert_eq!(fields[field]["enum"], want, "{field}");
        let mut bare = fields[field].clone();
        bare.as_object_mut().unwrap().remove("description");
        assert_eq!(bare, words(field), "{field}");
    }
    // The hints a client may check; the server's own rules are what refuse.
    let ids = &fields["ids"];
    assert_eq!(
        (&ids["minItems"], &ids["maxItems"]),
        (&json!(1), &json!(500))
    );
    assert_eq!(ids["items"]["type"], "string");
    for side in ["w", "h"] {
        assert_eq!(fields[side]["minimum"], 1, "{side}");
    }
    for (field, max) in [("width", 100), ("roughness", 10)] {
        assert_eq!(fields[field]["type"], "number", "{field}");
        assert_eq!(fields[field]["minimum"], 0, "{field}");
        assert_eq!(fields[field]["maximum"], max, "{field}");
    }
    assert!(from.get("required").is_none(), "{from}");
    let mut end: Vec<&String> = from["properties"].as_object().unwrap().keys().collect();
    end.sort();
    assert_eq!(end, ["anchor", "id", "x", "y"]);
    let anchor = &from["properties"]["anchor"];
    assert_eq!(anchor["items"]["type"], "number");
    assert_eq!(
        (&anchor["minItems"], &anchor["maxItems"]),
        (&json!(2), &json!(2))
    );
    // A description on every field, since the words are documented nowhere else.
    for (name, field) in fields {
        assert!(field["description"].is_string(), "{name}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn edit_board_says_what_a_model_must_know_before_it_edits() {
    let h = Harness::start(&[]).await;
    let tools = h.tools().await;
    let edit = tools.iter().find(|t| t.name == "edit_board").unwrap();
    let description = edit.description.as_deref().unwrap();
    for word in [
        // All or nothing, in order, and a stray field is refused.
        "in order",
        "or not at all",
        "`index`",
        "refused, never ignored",
        // The names that differ from `read_board`'s output.
        "`stroke_colour`",
        "`fill_colour`",
        "`start_head`",
        "`stroke`, `fill` and `heads`",
        // What a style field may be given to.
        "`stroke_colour` alone",
        "`restyle` skips listed elements a field does not suit, and refuses a field that suits none.",
        // A board that is read-only, and a folder that moved before or after the save.
        "read-only",
        "`write_failed`",
        "without a `revision`",
        "`root_unavailable`",
        // The revision, and what to do when the outcome is unknown.
        "`if_revision`",
        "`conflict`",
        "`timed_out`",
        "cancelled",
        "lost answer",
        "read the board again",
        // What the first edit of a hand-edited board does.
        "rewrites the whole file",
        "loses its comments",
        "`normalised`",
        // The limits, the board that cannot be edited among them.
        "241 bytes",
        "cannot be edited",
        "200 ops",
        "500 ids",
        "2,000 ids",
        "64 KiB",
        "16 MiB",
        "-32600",
    ] {
        assert!(description.contains(word), "{word}");
    }
    for op in [
        "add", "connect", "move", "place", "restyle", "label", "delete",
    ] {
        assert!(description.contains(&format!("`{op}`")), "{op}");
    }
}

#[tokio::test]
async fn the_tool_list_matches_the_golden() {
    let h = Harness::start(&[]).await;
    // Windows has no write tools yet, so its list is the read-only one.
    let file = if cfg!(unix) {
        "tools.json"
    } else {
        "tools-read-only.json"
    };
    assert_golden(&h, file).await;
}

#[tokio::test]
async fn the_read_only_tool_list_matches_its_golden() {
    let h = Harness::start_with(&[], |options| options.read_only(true)).await;
    assert_golden(&h, "tools-read-only.json").await;
}

#[tokio::test]
async fn a_failed_call_is_a_wrapped_tool_error_with_a_fresh_nonce() {
    let h = Harness::start(&[]).await;
    let first = h.call("read_board", json!({"path": "nope.board"})).await;
    let second = h.call("read_board", json!({"path": "nope.board"})).await;
    assert!(first.is_error && second.is_error);
    assert_eq!(first.body, json!({"error": {"code": "not_found"}}));
    assert_ne!(first.nonce, second.nonce);
}

#[tokio::test]
async fn a_wrongly_typed_argument_is_an_invalid_arguments_tool_error() {
    let h = Harness::start(&[]).await;
    let rows = [
        json!({}),
        json!({"path": 7}),
        json!({"path": "a.board", "limit": "many"}),
        json!({"path": "a.board", "limit": -1}),
        json!({"path": "a.board", "offset": -1}),
        json!({"path": "a.board", "region": {"x": 0, "y": 0, "w": -1, "h": 1}}),
        json!({"path": "a.board", "region": {"x": 0.5, "y": 0, "w": 1, "h": 1}}),
        json!({"path": "a.board", "region": {"x": 0, "y": 0}}),
    ];
    for args in rows {
        // `error` has already checked the wrapper, the one `error` object and the reason's length.
        let error = h.error("read_board", args.clone()).await;
        assert_eq!(error["code"], "invalid_arguments", "{args}");
        assert_eq!(error.as_object().unwrap().len(), 2, "{args}: {error}");
        assert!(!error["reason"].as_str().unwrap().is_empty(), "{args}");
    }
    assert_eq!(
        h.code("list_boards", json!({"under": 7})).await,
        "invalid_arguments"
    );
    // Pins rmcp's "failed to deserialize parameters: " prefix: were a library bump to change it,
    // the reason would start with the new prefix and not with the decoder's own words.
    let typed = h.error("read_board", json!({"path": 7})).await;
    let reason = typed["reason"].as_str().unwrap();
    assert!(reason.starts_with("invalid type"), "{reason}");
    // A reason is cut, however long the decoder's message.
    let long = h
        .error(
            "read_board",
            json!({"path": "a.board", "limit": "x".repeat(2000)}),
        )
        .await;
    assert!(
        long["reason"].as_str().unwrap().chars().count() <= 200,
        "{long}"
    );
    // An unknown tool is still a protocol error, and the server is still there afterwards.
    assert!(h.try_call("no_such_tool", json!({})).await.is_err());
    assert_eq!(
        h.code("read_board", json!({"path": "nope.board"})).await,
        "not_found"
    );
}
