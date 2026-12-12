//! Leaving a text session through the window: save, new, open, close, quit, reload and
//! deactivation each end it first, and a refused commit stops them.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::refusals::CAPS;
use common::text::{boxes, edit, editing, launched, saved};
use common::{Pilot, find_node, node};
use placemat_core::board::write;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn saving_while_editing_saves_the_typed_label() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(None), None).await;
    edit(&pilot, "shape-r1").await;
    pilot.ok("type", json!({"text": "Plan"})).await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(saved(&path, "r1").as_deref(), Some("Plan"));
    assert!(!editing(&pilot).await);
}

/// Launches on two boxes and types "Plan" into r1's label editor.
async fn typing_plan(dir: &Path) -> (Pilot, PathBuf) {
    let (pilot, path) = launched(dir, &boxes(None), None).await;
    edit(&pilot, "shape-r1").await;
    pilot.ok("type", json!({"text": "Plan"})).await;
    (pilot, path)
}

/// The session has ended and the guard asks about the edit it landed; Save writes the label.
async fn ended_then_asked(pilot: &Pilot, path: &Path) {
    assert!(!editing(pilot).await, "the session is still open");
    let shown = pilot.ok("dialog", json!({})).await;
    assert_eq!(
        shown["dialog"]["message"],
        json!("Save changes to t.board?"),
        "{shown}"
    );
    pilot.ok("dialog", json!({"button": "Save"})).await;
    let mut label = None;
    for _ in 0..40 {
        label = saved(path, "r1");
        if label.as_deref() == Some("Plan") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(label.as_deref(), Some("Plan"));
}

#[tokio::test(flavor = "multi_thread")]
async fn new_ends_the_session_before_asking() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = typing_plan(dir.path()).await;
    pilot.ok("key", json!({"keys": "ctrl-n"})).await;
    ended_then_asked(&pilot, &path).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn open_ends_the_session_before_its_dialog() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = typing_plan(dir.path()).await;
    pilot.ok("key", json!({"keys": "ctrl-o"})).await;
    assert!(!editing(&pilot).await, "the session is still open");
    let answer = pilot.ok("pick_file", json!({"paths": [&path]})).await;
    assert_eq!(answer["answered"], json!("open"), "{answer}");
    ended_then_asked(&pilot, &path).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn close_ends_the_session_before_asking() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = typing_plan(dir.path()).await;
    let refused = pilot.ok("close", json!({"mode": "window"})).await;
    assert_eq!(refused["closed"], json!(false), "{refused}");
    ended_then_asked(&pilot, &path).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn quit_ends_the_session_before_asking() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = typing_plan(dir.path()).await;
    pilot.ok("key", json!({"keys": "ctrl-q"})).await;
    ended_then_asked(&pilot, &path).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_commit_stops_saving_replacing_and_closing() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(Some("Old")), None).await;
    let before = std::fs::read(&path).unwrap();
    edit(&pilot, "shape-r1").await;
    pilot.ok("type", json!({"text": "x".repeat(257)})).await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let tree = pilot.ok("tree", json!({})).await;
    assert_eq!(
        node(&tree, "board-edit-error")["name"],
        json!(CAPS),
        "{tree}"
    );
    assert!(find_node(&tree, "text-editor").is_some());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    pilot.ok("key", json!({"keys": "ctrl-n"})).await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(
        find_node(&tree, "shape-r2").is_some(),
        "the board stays: {tree}"
    );
    assert!(find_node(&tree, "text-editor").is_some());
    // Neither Save As nor Open gets as far as its file dialog.
    for keys in ["ctrl-shift-s", "ctrl-o"] {
        pilot.ok("key", json!({"keys": keys})).await;
        let tree = pilot.ok("tree", json!({})).await;
        assert!(
            tree["prompt"].is_null(),
            "{keys} opened a file dialog: {tree}"
        );
        assert!(find_node(&tree, "text-editor").is_some());
    }
    let refused = pilot.ok("close", json!({"mode": "window"})).await;
    assert_eq!(refused["closed"], json!(false), "{refused}");
    assert!(pilot.ok("dialog", json!({})).await.get("dialog").is_none());
    // On a board with edits a file change would ask to reload; a refused commit holds it off.
    pilot.ok("key", json!({"keys": "backspace"})).await;
    pilot.ok("key", json!({"keys": "escape"})).await;
    edit(&pilot, "shape-r1").await;
    pilot.ok("type", json!({"text": "x".repeat(257)})).await;
    changed_and_seen(&pilot, &path).await;
    assert!(pilot.ok("dialog", json!({})).await.get("dialog").is_none());
    // A reload would replace the board's editor and with it the session.
    assert!(editing(&pilot).await, "the board was reloaded");
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_the_window_mid_composition_commits_what_remains() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(None), None).await;
    edit(&pilot, "shape-r1").await;
    pilot.ok("type", json!({"text": "ab"})).await;
    let composing = pilot.ok("compose", json!({"text": "日本"})).await;
    assert_eq!(composing["composing"], json!(true), "{composing}");
    let left = pilot.ok("compose", json!({"end": "deactivate"})).await;
    assert_eq!(left["active"], json!(false), "{left}");
    assert!(!editing(&pilot).await);
    pilot.ok("key", json!({"keys": "r"})).await;
    assert_eq!(
        node(&pilot.ok("tree", json!({})).await, "tool-rect")["checked"],
        json!(true)
    );
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(saved(&path, "r1").as_deref(), Some("ab"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plain_edit_commits_when_the_window_loses_focus() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(None), None).await;
    edit(&pilot, "shape-r1").await;
    pilot.ok("type", json!({"text": "Plan"})).await;
    let left = pilot.ok("compose", json!({"end": "deactivate"})).await;
    assert_eq!(left["active"], json!(false), "{left}");
    assert!(!editing(&pilot).await);
    // The key reactivates the window and reaches the board, which took the focus on commit.
    pilot.ok("key", json!({"keys": "r"})).await;
    assert_eq!(
        node(&pilot.ok("tree", json!({})).await, "tool-rect")["checked"],
        json!(true)
    );
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(saved(&path, "r1").as_deref(), Some("Plan"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_commit_on_leaving_the_window_keeps_the_input() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(None), None).await;
    edit(&pilot, "shape-r1").await;
    pilot.ok("type", json!({"text": "x".repeat(257)})).await;
    let left = pilot.ok("compose", json!({"end": "deactivate"})).await;
    assert_eq!(left["active"], json!(false), "{left}");
    let tree = pilot.ok("tree", json!({})).await;
    assert_eq!(
        node(&tree, "board-edit-error")["name"],
        json!(CAPS),
        "{tree}"
    );
    assert!(find_node(&tree, "text-editor").is_some());
    // The key reactivates the window and lands in the input, which kept the focus.
    pilot.ok("key", json!({"keys": "backspace"})).await;
    pilot.ok("key", json!({"keys": "escape"})).await;
    assert!(!editing(&pilot).await);
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(saved(&path, "r1"), Some("x".repeat(256)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_commit_keeps_the_tool_on_a_toolbar_pick() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(None), None).await;
    edit(&pilot, "shape-r1").await;
    pilot.ok("type", json!({"text": "x".repeat(257)})).await;
    pilot
        .ok("click", json!({"target": {"id": ["tool-rect"]}}))
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert_eq!(node(&tree, "tool-rect")["checked"], json!(false), "{tree}");
    assert_eq!(node(&tree, "tool-select")["checked"], json!(true), "{tree}");
    assert_eq!(node(&tree, "shape-r1")["selected"], json!(true), "{tree}");
    assert!(find_node(&tree, "text-editor").is_some());
    // The input kept the focus, so the fix and the commit both land in it.
    pilot.ok("key", json!({"keys": "backspace"})).await;
    pilot.ok("key", json!({"keys": "escape"})).await;
    assert!(!editing(&pilot).await);
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(saved(&path, "r1"), Some("x".repeat(256)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_change_while_editing_commits_then_asks() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(None), None).await;
    edit(&pilot, "shape-r1").await;
    pilot.ok("type", json!({"text": "Mine"})).await;
    std::fs::write(&path, write(&boxes(Some("Theirs"))).unwrap()).unwrap();
    asked_to_reload(&pilot).await;
    assert!(!editing(&pilot).await);
    pilot
        .ok("dialog", json!({"button": "Keep my changes"}))
        .await;
    assert_eq!(
        node(&pilot.ok("tree", json!({})).await, "shape-r1")["name"],
        json!("Mine")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_change_leaves_a_composition_alone() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(None), None).await;
    edit(&pilot, "shape-r1").await;
    pilot.ok("type", json!({"text": "x".repeat(257)})).await;
    let composing = pilot.ok("compose", json!({"text": "日本"})).await;
    assert_eq!(composing["composing"], json!(true), "{composing}");
    changed_and_seen(&pilot, &path).await;
    // Cancelling removes the marked text only if no poll tick unmarked it. One backspace then
    // brings the label within the cap, so the next tick commits it and asks about the change.
    pilot.ok("compose", json!({"end": "cancel"})).await;
    pilot.ok("key", json!({"keys": "backspace"})).await;
    asked_to_reload(&pilot).await;
    assert!(!editing(&pilot).await, "the label was not committed");
    pilot
        .ok("dialog", json!({"button": "Keep my changes"}))
        .await;
    assert_eq!(
        node(&pilot.ok("tree", json!({})).await, "shape-r1")["name"],
        json!("x".repeat(256)),
        "the composition was cut off"
    );
}

/// Replaces the file with a board labelled "Theirs" and returns once a file poll has read it.
/// The file goes missing until the app notes it, then comes back changed; the note clears on
/// the same tick that reacts to the change.
async fn changed_and_seen(pilot: &Pilot, path: &Path) {
    let board = write(&boxes(Some("Theirs"))).unwrap();
    std::fs::remove_file(path).unwrap();
    let note = json!({"id": ["board-missing"]});
    pilot
        .ok("wait", json!({"target": note, "timeout_ms": 8000}))
        .await;
    std::fs::write(path, board).unwrap();
    pilot
        .ok(
            "wait",
            json!({"target": note, "gone": true, "timeout_ms": 8000}),
        )
        .await;
}

/// Wait up to ten seconds for the "changed on disk" prompt and fail if it never opens.
async fn asked_to_reload(pilot: &common::Pilot) {
    let mut shown = json!(null);
    for _ in 0..40 {
        shown = pilot.ok("dialog", json!({})).await;
        if shown.get("dialog").is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(
        shown["dialog"]["message"],
        json!("t.board changed on disk."),
        "{shown}"
    );
}
