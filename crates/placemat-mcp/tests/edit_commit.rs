//! `edit_board` on disk, through an in-process client: what lands and reads back, what leaves
//! the file alone, and who wins when the file changes under an edit.

use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::Path;

use serde_json::{Value, json};

use crate::common::{BOX, Harness};

/// `BOX` as Placemat writes it, so an edit changes nothing but what it was asked to.
fn written() -> String {
    let loaded = placemat_core::board::load(BOX.as_bytes()).unwrap();
    placemat_core::board::write(&loaded.board).unwrap()
}

fn edit(ops: Value) -> Value {
    json!({"path": "sub/a.board", "ops": ops})
}

fn on_disk(h: &Harness) -> String {
    std::fs::read_to_string(h.root().join("sub/a.board")).unwrap()
}

/// The names in `dir`, sorted: a temporary file left behind shows here.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The elements `read_board` answers for the board, by id.
async fn elements(h: &Harness) -> (Value, serde_json::Map<String, Value>) {
    let read = h.ok("read_board", json!({"path": "sub/a.board"})).await;
    let by_id = read["elements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["id"].as_str().unwrap().to_owned(), e.clone()))
        .collect();
    (read, by_id)
}

fn moved() -> Value {
    json!([{"op": "move", "ids": ["a"], "dx": 10, "dy": 0}])
}

#[tokio::test]
async fn every_op_lands_in_one_write_and_reads_back_through_read_board() {
    let h = Harness::start(&[("sub/a.board", &written())]).await;
    let file = h.root().join("sub/a.board");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
    let ops = json!([
        {"op": "add", "kind": "rect", "id": "api", "x": 400, "y": 0, "w": 120, "h": 80, "label": "API"},
        {"op": "add", "kind": "text", "id": "note", "x": 0, "y": 300, "content": "A note"},
        {"op": "add", "kind": "line", "id": "rule", "x": 0, "y": 500, "to": {"x": 300, "y": 500}},
        {"op": "add", "kind": "ellipse", "id": "spare", "x": 900, "y": 900},
        {"op": "connect", "from": {"id": "a"}, "to": {"id": "api"}, "label": "calls"},
        {"op": "move", "ids": ["api"], "dx": 50, "dy": 10},
        {"op": "place", "id": "a", "x": -20, "y": 30, "w": 220},
        {"op": "restyle", "ids": ["a", "api"], "stroke_colour": "#e03131", "fill_colour": "#ffc9c9"},
        {"op": "label", "id": "note", "text": "A better note"},
        {"op": "delete", "ids": ["spare"]},
    ]);
    let done = h.ok("edit_board", edit(ops)).await;
    let mut keys: Vec<&str> = done
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["changed", "count", "ids", "path", "revision", "warnings"]
    );
    assert_eq!(done["path"], "sub/a.board");
    assert_eq!(
        (&done["changed"], &done["count"]),
        (&json!(true), &json!(5))
    );
    assert_eq!(done["warnings"], json!([]));
    let arrow = done["ids"][4].as_str().unwrap().to_owned();
    assert_eq!(
        done["ids"],
        json!([
            "api", "note", "rule", "spare", arrow, null, null, null, null, null
        ])
    );
    // The revision answered is the one the next read gives, and the board holds what was asked.
    let (read, by_id) = elements(&h).await;
    assert_eq!(read["revision"], done["revision"]);
    assert_eq!(read["count"], 5);
    let fill = json!({"colour": "#ffc9c9", "style": "hachure"});
    assert_eq!(
        by_id["a"],
        json!({"id": "a", "kind": "rect", "x": -20, "y": 30, "w": 220, "h": 100,
               "fill": fill, "stroke": {"colour": "#e03131"}})
    );
    assert_eq!(
        by_id["api"],
        json!({"id": "api", "kind": "rect", "x": 450, "y": 10, "w": 120, "h": 80, "label": "API",
               "fill": fill, "stroke": {"colour": "#e03131"}})
    );
    assert_eq!(by_id["note"]["content"], "A better note");
    assert_eq!(by_id["rule"]["kind"], "line");
    assert_eq!(by_id[&arrow]["from"]["id"], "a");
    assert_eq!(by_id[&arrow]["to"]["id"], "api");
    assert_eq!(by_id[&arrow]["label"], "calls");
    assert!(!by_id.contains_key("spare"));
    // One replace: the file is what Placemat writes, keeps its mode, and no temporary file stays.
    let loaded = placemat_core::board::load(on_disk(&h).as_bytes()).unwrap();
    assert_eq!(
        placemat_core::board::write(&loaded.board).unwrap(),
        on_disk(&h)
    );
    assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o777, 0o640);
    assert_eq!(names(&h.root().join("sub")), ["a.board"]);
}

#[tokio::test]
async fn a_refused_call_leaves_the_file_byte_for_byte_and_no_temporary_file() {
    let h = Harness::start(&[("sub/a.board", BOX)]).await;
    let inode = std::fs::metadata(h.root().join("sub/a.board"))
        .unwrap()
        .ino();
    let add = json!({"op": "add", "kind": "rect", "x": 0, "y": 500});
    let rows = [
        (
            json!([add, {"op": "delete", "ids": ["gone"]}]),
            json!({"code": "invalid_op", "index": 1, "reason": "unknown_id", "field": "ids", "id": "gone"}),
        ),
        (
            json!([add, add, {"op": "label", "id": "a"}]),
            json!({"code": "invalid_op", "index": 2, "reason": "missing_field", "field": "text"}),
        ),
        (
            json!([{"op": "delete", "ids": ["a"]}, {"op": "add", "kind": "text", "x": 0, "y": 0, "content": " "}]),
            json!({"code": "invalid_op", "index": 1, "reason": "blank_text", "field": "content"}),
        ),
    ];
    for (ops, want) in rows {
        assert_eq!(
            h.error("edit_board", edit(ops.clone())).await,
            want,
            "{ops}"
        );
        assert_eq!(on_disk(&h), BOX, "{ops}");
        assert_eq!(names(&h.root().join("sub")), ["a.board"], "{ops}");
    }
    assert_eq!(
        std::fs::metadata(h.root().join("sub/a.board"))
            .unwrap()
            .ino(),
        inode
    );
}

#[tokio::test]
async fn a_call_that_changes_nothing_writes_nothing_even_to_a_hand_edited_board() {
    // A comment and a blank line Placemat would not write: any save would drop them.
    let by_hand = BOX.replacen("\n\n", "\n\n// drawn by hand\n\n", 1);
    assert_ne!(by_hand, written());
    let h = Harness::start(&[("sub/a.board", &by_hand)]).await;
    let before = std::fs::metadata(h.root().join("sub/a.board")).unwrap();
    let read = h.ok("read_board", json!({"path": "sub/a.board"})).await;
    let ops = json!([
        {"op": "move", "ids": ["a"], "dx": 0, "dy": 0},
        {"op": "place", "id": "a", "x": 0, "y": 0},
        {"op": "restyle", "ids": ["a"], "width": 2, "fill_colour": "none"},
    ]);
    let done = h.ok("edit_board", edit(ops)).await;
    assert_eq!(
        done,
        json!({"path": "sub/a.board", "revision": read["revision"], "changed": false,
               "ids": [null, null, null], "count": 1, "warnings": []})
    );
    assert_eq!(on_disk(&h), by_hand);
    let after = std::fs::metadata(h.root().join("sub/a.board")).unwrap();
    assert_eq!(
        (after.ino(), after.mtime_nsec()),
        (before.ino(), before.mtime_nsec())
    );
    assert_eq!(names(&h.root().join("sub")), ["a.board"]);
}

#[tokio::test]
async fn if_revision_must_name_the_bytes_on_disk_or_the_call_is_a_conflict() {
    let h = Harness::start(&[("sub/a.board", BOX)]).await;
    let first = h.ok("read_board", json!({"path": "sub/a.board"})).await;
    let with =
        |revision: &Value| json!({"path": "sub/a.board", "if_revision": revision, "ops": moved()});
    let done = h.ok("edit_board", with(&first["revision"])).await;
    assert_ne!(done["revision"], first["revision"]);
    let edited = on_disk(&h);
    // The old revision is stale now: the answer names the file's, and nothing is written.
    for stale in [
        first["revision"].clone(),
        json!(""),
        json!("not a revision"),
    ] {
        assert_eq!(
            h.error("edit_board", with(&stale)).await,
            json!({"code": "conflict", "revision": done["revision"]}),
            "{stale}"
        );
    }
    assert_eq!(on_disk(&h), edited);
    // The revision an edit answers is good for the next edit, and without one there is no check.
    let again = h.ok("edit_board", with(&done["revision"])).await;
    let read = h.ok("read_board", json!({"path": "sub/a.board"})).await;
    assert_eq!(read["revision"], again["revision"]);
    h.ok("edit_board", edit(moved())).await;
    assert_eq!(elements(&h).await.1["a"]["x"], 30);
}

#[tokio::test]
async fn a_board_this_build_cannot_write_or_load_is_refused_before_any_op() {
    let newer = BOX.replacen("version=1", "version=2", 1);
    let h = Harness::start(&[("sub/a.board", &newer), ("sub/bad.board", "not a board")]).await;
    // The op is one that would be refused, to show the board is checked first.
    let ops = json!([{"op": "delete", "ids": ["gone"]}]);
    assert_eq!(
        h.error("edit_board", edit(ops.clone())).await,
        json!({"code": "board_read_only"})
    );
    assert_eq!(on_disk(&h), newer);
    let error = h
        .error("edit_board", json!({"path": "sub/bad.board", "ops": ops}))
        .await;
    assert_eq!(error["code"], "load_failed");
    // A stale revision is said before either.
    let stale = json!({"path": "sub/a.board", "if_revision": "0000000000000000", "ops": moved()});
    assert_eq!(h.code("edit_board", stale).await, "conflict");
}

#[tokio::test]
async fn a_board_that_cannot_be_read_is_a_failed_write_and_not_a_failed_load() {
    let h = Harness::start(&[("sub/a.board", BOX)]).await;
    let file = h.root().join("sub/a.board");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads a file whatever its mode, so there is nothing to show when running as root.
    if std::fs::read(&file).is_ok() {
        return;
    }
    assert_eq!(
        h.error("edit_board", edit(moved())).await,
        json!({"code": "write_failed", "class": "denied"})
    );
    assert_eq!(names(&h.root().join("sub")), ["a.board"]);
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(on_disk(&h), BOX);
}
