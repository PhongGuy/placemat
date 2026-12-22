//! The warnings `edit_board` answers when it rewrites a board that was not in Placemat's own
//! form, or one the load had to repair.

use serde_json::{Value, json};

use crate::common::{BOX, Harness};

fn edit(ops: Value) -> Value {
    json!({"path": "a.board", "ops": ops})
}

fn moved() -> Value {
    json!([{"op": "move", "ids": ["a"], "dx": 10, "dy": 0}])
}

fn on_disk(h: &Harness) -> String {
    std::fs::read_to_string(h.root().join("a.board")).unwrap()
}

/// `text` as Placemat writes it.
fn written(text: &str) -> String {
    let loaded = placemat_core::board::load(text.as_bytes()).unwrap();
    placemat_core::board::write(&loaded.board).unwrap()
}

#[tokio::test]
async fn a_board_already_in_placemats_form_is_edited_without_a_warning() {
    let h = Harness::start(&[("a.board", &written(BOX))]).await;
    assert_eq!(
        h.ok("edit_board", edit(moved())).await["warnings"],
        json!([])
    );
}

#[tokio::test]
async fn the_first_edit_of_a_hand_edited_board_says_normalised_and_the_next_does_not() {
    let by_hand = BOX.replacen("\n\n", "\n\n// drawn by hand\n\n", 1);
    let h = Harness::start(&[("a.board", &by_hand)]).await;
    // An edit that changes nothing rewrites nothing, so it has nothing to warn about.
    let still = json!([{"op": "move", "ids": ["a"], "dx": 0, "dy": 0}]);
    assert_eq!(h.ok("edit_board", edit(still)).await["warnings"], json!([]));
    assert_eq!(on_disk(&h), by_hand);
    let first = h.ok("edit_board", edit(moved())).await;
    assert_eq!(first["warnings"], json!([{"code": "normalised"}]));
    assert!(
        !on_disk(&h).contains("drawn by hand"),
        "the comment survived"
    );
    assert_eq!(on_disk(&h), written(&on_disk(&h)));
    let second = h.ok("edit_board", edit(moved())).await;
    assert_eq!(second["warnings"], json!([]));
}

#[tokio::test]
async fn a_version_0_board_is_written_as_version_1_and_says_normalised() {
    let old = written(BOX).replacen("version=1", "version=0", 1);
    let h = Harness::start(&[("a.board", &old)]).await;
    let done = h.ok("edit_board", edit(moved())).await;
    assert_eq!(done["warnings"], json!([{"code": "normalised"}]));
    assert!(on_disk(&h).starts_with("placemat-board version=1\n"));
}

/// Two elements with the id `a`, and an arrow bound to an element that is not there: the load
/// renames one and frees the other's end.
const BROKEN: &str = r##"placemat-board version=1

rect "a" {
    at 0 0
    seed 1
    size 200 100
    fill none
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a1"
}

ellipse "a" {
    at 400 0
    seed 2
    size 200 100
    fill none
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a2"
}

arrow "r" {
    from "ghost" x=1 y=0.5
    seed 3
    to 900 900
    head start=none end=arrow
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a3"
}
"##;

/// Each element's kind by id, as `read_board` gives them.
async fn kinds(h: &Harness) -> std::collections::BTreeMap<String, String> {
    let read = h.ok("read_board", json!({"path": "a.board"})).await;
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    read["elements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (text(&e["id"]), text(&e["kind"])))
        .collect()
}

#[tokio::test]
async fn a_repaired_board_says_how_many_repairs_and_keeps_the_ids_read_board_gave() {
    let h = Harness::start(&[("a.board", BROKEN)]).await;
    let before = kinds(&h).await;
    assert_eq!(before.len(), 3);
    let renamed = before
        .iter()
        .find(|(id, kind)| *kind == "ellipse" && *id != "a")
        .map(|(id, _)| id.clone())
        .expect("the second `a` was renamed");
    // The id `read_board` gave the renamed element is the one `edit_board` knows it by.
    let ops = json!([{"op": "label", "id": renamed, "text": "second"}]);
    let done = h.ok("edit_board", edit(ops)).await;
    assert_eq!(
        done["warnings"],
        json!([{"code": "normalised"}, {"code": "repaired", "count": 2}])
    );
    assert_eq!(kinds(&h).await, before);
    // The repairs are on disk now, so the next edit has none to report.
    let ops = json!([{"op": "label", "id": renamed, "text": "third"}]);
    assert_eq!(h.ok("edit_board", edit(ops)).await["warnings"], json!([]));
}
