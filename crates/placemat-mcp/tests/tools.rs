//! The handshake, the tool list and the wrapper, before any tool reads a file.

use std::path::Path;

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
                let banned = ["$ref", "$defs", "anyOf", "oneOf", "default"];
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
async fn both_tools_are_listed_read_only_with_flat_schemas() {
    let h = Harness::start(&[]).await;
    let tools: Vec<Value> = h
        .tools()
        .await
        .iter()
        .map(|t| serde_json::to_value(t).unwrap())
        .collect();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["list_boards", "read_board"]);
    for tool in &tools {
        let name = tool["name"].as_str().unwrap();
        assert_eq!(
            tool["annotations"],
            json!({"readOnlyHint": true, "openWorldHint": false}),
            "{name}"
        );
        assert!(tool.get("outputSchema").is_none(), "{name}");
        assert_flat(&tool["inputSchema"], name);
    }
    let (list, read) = (&tools[0], &tools[1]);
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
}

#[tokio::test]
async fn the_tool_list_matches_the_golden() {
    let h = Harness::start(&[]).await;
    let now = serde_json::to_string_pretty(&h.tools().await).unwrap() + "\n";
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/tools.json");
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
        "tools/list drifted from tests/golden/tools.json"
    );
}
