//! `edit_board`'s call caps and its deadline, through an in-process client.

use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use placemat_mcp::WriteStep;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::common::{BOX, HANG, Harness, first_check, gate};

fn edit(ops: Value) -> Value {
    json!({"path": "a.board", "ops": ops})
}

fn on_disk(h: &Harness) -> String {
    std::fs::read_to_string(h.root().join("a.board")).unwrap()
}

/// A move of `ids` copies of the box `a` by nothing: it names elements and changes none.
fn still(ids: usize) -> Value {
    json!({"op": "move", "ids": vec!["a"; ids], "dx": 0, "dy": 0})
}

fn too_large(cap: &str) -> Value {
    json!({"code": "too_large", "cap": cap})
}

#[tokio::test]
async fn each_call_cap_answers_too_large_at_one_past_it() {
    let h = Harness::start(&[("a.board", BOX)]).await;
    let unchanged = |ops: Vec<Value>| async {
        let done = h.ok("edit_board", edit(Value::Array(ops))).await;
        assert_eq!(done["changed"], false);
    };
    let refused = |ops: Vec<Value>| h.error("edit_board", edit(Value::Array(ops)));
    // 200 ops a call.
    unchanged(vec![still(1); 200]).await;
    assert_eq!(refused(vec![still(1); 201]).await, too_large("ops"));
    // 500 ids an op, and the answer says which op.
    unchanged(vec![still(500)]).await;
    assert_eq!(
        refused(vec![still(500), still(501)]).await,
        json!({"code": "too_large", "cap": "ids", "index": 1})
    );
    // 2,000 ids a call: every listed id, the id of a place or a label, and each bound end.
    unchanged(vec![still(500); 4]).await;
    let one_more = [
        still(1),
        json!({"op": "place", "id": "a", "x": 0, "y": 0}),
        json!({"op": "label", "id": "a", "text": "x"}),
        json!({"op": "connect", "from": {"id": "a"}, "to": {"x": 900, "y": 900}}),
    ];
    for op in one_more {
        let mut ops = vec![still(500); 4];
        ops.push(op.clone());
        assert_eq!(refused(ops).await, too_large("id_refs"), "{op}");
    }
    // The id a caller gives a new element names nothing on the board, so it is not counted.
    let mut ops = vec![still(500); 4];
    ops.push(json!({"op": "add", "kind": "rect", "id": "new", "x": 0, "y": 900}));
    assert_eq!(
        h.ok("edit_board", edit(Value::Array(ops))).await["changed"],
        true
    );
    assert_eq!(on_disk(&h).matches("rect ").count(), 2);
}

#[tokio::test]
async fn the_text_cap_counts_the_bytes_of_every_label_content_and_text_in_the_call() {
    let h = Harness::start(&[("a.board", BOX)]).await;
    let label = |text: String| json!({"op": "label", "id": "a", "text": text});
    // At the cap the call goes on to the op, which the board's own text limit refuses.
    let at_cap = h
        .error("edit_board", edit(json!([label("x".repeat(65_536))])))
        .await;
    assert_eq!(
        at_cap,
        json!({"code": "invalid_op", "index": 0, "reason": "out_of_range"})
    );
    let over = h
        .error("edit_board", edit(json!([label("x".repeat(65_537))])))
        .await;
    assert_eq!(over, too_large("text"));
    // Bytes, not characters, and summed over the three text fields of every op.
    let wide = h
        .error("edit_board", edit(json!([label("\u{e9}".repeat(32_769))])))
        .await;
    assert_eq!(wide, too_large("text"));
    let third = "x".repeat(21_846);
    let spread = json!([
        {"op": "add", "kind": "rect", "x": 0, "y": 900, "label": third},
        {"op": "add", "kind": "text", "x": 0, "y": 900, "content": third},
        label(third.clone()),
    ]);
    assert_eq!(h.error("edit_board", edit(spread)).await, too_large("text"));
    assert_eq!(on_disk(&h), BOX);
}

#[tokio::test]
async fn the_caps_are_checked_before_the_board_is_looked_for() {
    let h = Harness::start(&[]).await;
    let args = json!({"path": "none.board", "ops": vec![still(1); 201]});
    assert_eq!(h.error("edit_board", args).await, too_large("ops"));
    let args = json!({"path": "none.board", "ops": [still(1)]});
    assert_eq!(h.code("edit_board", args).await, "not_found");
}

fn moved() -> Value {
    json!([{"op": "move", "ids": ["a"], "dx": 10, "dy": 0}])
}

#[tokio::test]
async fn a_board_whose_name_leaves_no_room_for_the_temporary_file_is_invalid_path() {
    // The temporary file's name is 14 bytes longer than the board's, and a name holds 255.
    let name = |bytes: usize| format!("{}.board", "n".repeat(bytes - 6));
    let (fits, too_long) = (name(241), name(242));
    assert_eq!((fits.len(), too_long.len()), (241, 242));
    let h = Harness::start(&[(fits.as_str(), BOX), (too_long.as_str(), BOX)]).await;
    let done = h
        .ok("edit_board", json!({"path": fits, "ops": moved()}))
        .await;
    assert_eq!(done["changed"], true);
    assert_eq!(
        h.error("edit_board", json!({"path": too_long, "ops": moved()}))
            .await,
        json!({"code": "invalid_path"})
    );
    // Nothing was written, and neither call left a temporary file.
    assert_eq!(
        std::fs::read_to_string(h.root().join(&too_long)).unwrap(),
        BOX
    );
    assert_eq!(std::fs::read_dir(h.root()).unwrap().count(), 2);
}

type Hook = Box<dyn Fn(WriteStep) -> Option<i32> + Send + Sync>;

/// A step hook that reports each time `step` is reached, then holds it until the sender is
/// dropped.
fn held_at(step: WriteStep) -> (Hook, Sender<()>, UnboundedReceiver<()>) {
    let (hold, release, heard) = gate();
    let hook: Hook = Box::new(move |at| {
        if at == step {
            hold();
        }
        None
    });
    (hook, release, heard)
}

/// The box's `x` after one more edit, which waits for the write slot and moves nothing.
async fn x_after_the_slot_is_free(h: &Harness) -> Value {
    h.ok("edit_board", edit(json!([still(1)]))).await;
    let read = h.ok("read_board", json!({"path": "a.board"})).await;
    read["elements"][0]["x"].clone()
}

#[tokio::test]
async fn a_deadline_that_has_passed_writes_nothing() {
    let h = Harness::start_with(&[("a.board", BOX)], |o| o.write_deadline(Duration::ZERO)).await;
    assert_eq!(h.code("edit_board", edit(moved())).await, "timed_out");
    // The worker saw the deadline at its first op; give it a moment to end, then look.
    let waited = Instant::now();
    while waited.elapsed() < Duration::from_millis(300) {
        assert_eq!(on_disk(&h), BOX);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let names: Vec<_> = std::fs::read_dir(h.root()).unwrap().collect();
    assert_eq!(names.len(), 1, "a temporary file was left: {names:?}");
}

#[tokio::test]
async fn a_deadline_that_passes_at_the_rename_answers_timed_out_and_the_edit_still_lands() {
    let (hook, release, mut heard) = held_at(WriteStep::Rename);
    let h = Harness::start_with(&[("a.board", BOX)], |o| {
        o.write_deadline(Duration::from_millis(500))
            .write_step_hook(hook)
    })
    .await;
    assert_eq!(h.code("edit_board", edit(moved())).await, "timed_out");
    first_check(&mut heard).await;
    assert_eq!(on_disk(&h), BOX);
    // Past the rename check nothing asks the deadline again, so the board is replaced. The
    // next edit has a deadline of its own, which it meets once the held one lets go.
    drop(release);
    assert_eq!(x_after_the_slot_is_free(&h).await, 10);
}

#[tokio::test]
async fn a_cancel_before_the_rename_check_leaves_the_board_and_no_temporary_file() {
    let (hook, release, mut heard) = held_at(WriteStep::TempSync);
    let h = Harness::start_with(&[("a.board", BOX)], |o| o.write_step_hook(hook)).await;
    let call = h.start_call("edit_board", edit(moved())).await;
    first_check(&mut heard).await;
    call.cancel(None).await.unwrap();
    // The server reads its messages in order, so an answer to a later call means it has seen
    // the cancel; only then is the held step let go.
    h.ok("list_boards", json!({})).await;
    drop(release);
    assert_eq!(
        x_after_the_slot_is_free(&h).await,
        0,
        "a cancelled edit landed"
    );
    let left = tokio::time::timeout(HANG, async {
        loop {
            let names: Vec<_> = std::fs::read_dir(h.root()).unwrap().collect();
            if names.len() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    left.await.expect("a temporary file was left");
}
