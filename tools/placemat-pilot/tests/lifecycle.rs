//! The file lifecycle through the window: New, Save As, the dirty title, the guards, reload
//! after an outside change and the over-cap warning.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use common::dirty::{dirty, shapes, title, title_is};
use common::{Pilot, find_node, fixture, launch_args, launch_with, leaves, node, rect};
use placemat_core::board::{
    Board, Element, ElementId, Kind, LIMITS, Path as BoardPath, Point, Seed, ZKey, load, write,
};
use serde_json::{Value, json};

async fn launched_on(path: &Path) -> Pilot {
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[path])).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    pilot
}

#[tokio::test(flavor = "multi_thread")]
async fn an_opened_board_names_the_window_and_ctrl_s_still_writes_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"]) + "\n").unwrap();
    let pilot = launched_on(&a).await;
    title_is(&pilot, "a.board - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let mut written = String::new();
    for _ in 0..40 {
        written = std::fs::read_to_string(&a).unwrap();
        if written == shapes(&["a", "b"]) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    assert_eq!(
        written,
        shapes(&["a", "b"]),
        "Ctrl+S from MainView wrote the canonical board"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn new_board_from_the_start_screen_saves_under_the_name_given() {
    let dir = tempfile::TempDir::new().unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_args("headless")).await;
    let start = pilot
        .ok("tree", json!({"wait_for": {"id": ["new-board"]}}))
        .await;
    assert_eq!(title(&start), "Placemat");
    pilot
        .ok("click", json!({"target": {"id": ["new-board"]}}))
        .await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    title_is(&pilot, "Untitled - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let answer = pilot
        .ok("pick_file", json!({"paths": [dir.path().join("plan")]}))
        .await;
    assert_eq!(answer["answered"], json!("save"), "{answer}");
    assert_eq!(
        answer["prompt"]["suggested_name"],
        json!("Untitled.board"),
        "{answer}"
    );
    title_is(&pilot, "plan.board - Placemat").await;
    let saved = std::fs::read(dir.path().join("plan.board")).unwrap();
    assert_eq!(load(&saved).unwrap().board.len(), 0);
    assert!(!dir.path().join("plan").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn ctrl_n_makes_a_new_board_without_opening_anything() {
    let dir = tempfile::TempDir::new().unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_args("headless")).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["new-board"]}}))
        .await;
    pilot.ok("key", json!({"keys": "ctrl-n"})).await;
    title_is(&pilot, "Untitled - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-shift-s"})).await;
    let answer = pilot
        .ok("pick_file", json!({"paths": [dir.path().join("x.board")]}))
        .await;
    assert_eq!(answer["answered"], json!("save"), "{answer}");
    title_is(&pilot, "x.board - Placemat").await;
    assert!(dir.path().join("x.board").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn save_as_writes_a_copy_and_the_window_follows_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    title_is(&pilot, "a.board - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-shift-s"})).await;
    let answer = pilot
        .ok("pick_file", json!({"paths": [dir.path().join("b.board")]}))
        .await;
    assert_eq!(
        answer["prompt"]["suggested_name"],
        json!("a.board"),
        "{answer}"
    );
    title_is(&pilot, "b.board - Placemat").await;
    assert_eq!(
        std::fs::read_to_string(dir.path().join("b.board")).unwrap(),
        shapes(&["a", "b"])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_appended_name_that_exists_asks_before_replacing() {
    let dir = tempfile::TempDir::new().unwrap();
    let existing = dir.path().join("plan.board");
    std::fs::write(&existing, shapes(&["k"])).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_args("headless")).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["new-board"]}}))
        .await;
    pilot.ok("key", json!({"keys": "ctrl-n"})).await;
    title_is(&pilot, "Untitled - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    pilot
        .ok("pick_file", json!({"paths": [dir.path().join("plan")]}))
        .await;
    let shown = pilot.ok("dialog", json!({})).await;
    assert_eq!(
        shown["dialog"]["message"],
        json!("Replace plan.board?"),
        "{shown}"
    );
    pilot.ok("dialog", json!({"button": "Cancel"})).await;
    assert_eq!(std::fs::read_to_string(&existing).unwrap(), shapes(&["k"]));
    title_is(&pilot, "Untitled - Placemat").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_marks_the_title_and_undo_clears_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    title_is(&pilot, "a.board - Placemat").await;
    dirty(&pilot).await;
    title_is(&pilot, "*a.board - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    title_is(&pilot, "a.board - Placemat").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn new_on_a_dirty_board_asks_and_only_dont_save_replaces_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    dirty(&pilot).await;
    pilot.ok("key", json!({"keys": "ctrl-n"})).await;
    let shown = pilot.ok("dialog", json!({})).await;
    assert_eq!(
        shown["dialog"]["message"],
        json!("Save changes to a.board?"),
        "{shown}"
    );
    assert_eq!(
        shown["dialog"]["buttons"],
        json!(["Save", "Don't Save", "Cancel"]),
        "{shown}"
    );
    pilot.ok("dialog", json!({"button": "Cancel"})).await;
    title_is(&pilot, "*a.board - Placemat").await;
    assert_eq!(leaves(&pilot.ok("tree", json!({})).await).len(), 1);
    pilot.ok("key", json!({"keys": "ctrl-n"})).await;
    pilot.ok("dialog", json!({"button": "Don't Save"})).await;
    title_is(&pilot, "Untitled - Placemat").await;
    assert_eq!(std::fs::read_to_string(&a).unwrap(), shapes(&["a", "b"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn open_over_a_dirty_board_asks_once_it_loads_and_save_writes_first() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    let b = dir.path().join("b.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    std::fs::write(&b, shapes(&["c"])).unwrap();
    let pilot = launched_on(&a).await;
    dirty(&pilot).await;
    pilot.ok("key", json!({"keys": "ctrl-o"})).await;
    let answer = pilot.ok("pick_file", json!({"paths": [&b]})).await;
    assert_eq!(answer["answered"], json!("open"), "{answer}");
    pilot.ok("dialog", json!({"button": "Save"})).await;
    title_is(&pilot, "b.board - Placemat").await;
    let kept = load(&std::fs::read(&a).unwrap()).unwrap().board;
    assert_eq!(kept.len(), 1, "the edit was saved before b replaced it");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clean_board_is_replaced_without_asking() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a"])).unwrap();
    let pilot = launched_on(&a).await;
    pilot.ok("key", json!({"keys": "ctrl-n"})).await;
    title_is(&pilot, "Untitled - Placemat").await;
    let none = pilot.ok("dialog", json!({})).await;
    assert!(none.get("dialog").is_none(), "{none}");
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_a_dirty_window_is_refused_until_answered() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    dirty(&pilot).await;
    let refused = pilot.ok("close", json!({"mode": "window"})).await;
    assert_eq!(refused["closed"], json!(false), "{refused}");
    let again = pilot.ok("close", json!({"mode": "window"})).await;
    assert_eq!(
        again["closed"],
        json!(false),
        "a second close while asking is ignored: {again}"
    );
    let shown = pilot.ok("dialog", json!({})).await;
    assert_eq!(
        shown["dialog"]["message"],
        json!("Save changes to a.board?"),
        "{shown}"
    );
    pilot.ok("dialog", json!({"button": "Cancel"})).await;
    assert!(find_node(&pilot.ok("tree", json!({})).await, "board").is_some());
    let refused = pilot.ok("close", json!({"mode": "window"})).await;
    assert_eq!(refused["closed"], json!(false), "{refused}");
    pilot.ok("dialog", json!({"button": "Save"})).await;
    let mut kept = 0;
    for _ in 0..40 {
        kept = load(&std::fs::read(&a).unwrap()).unwrap().board.len();
        if kept == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    assert_eq!(kept, 1, "Save wrote the edit before the window went");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clean_window_closes_at_once() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a"])).unwrap();
    let pilot = launched_on(&a).await;
    let closed = pilot.ok("close", json!({"mode": "window"})).await;
    assert_eq!(closed["closed"], json!(true), "{closed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn quit_on_a_dirty_board_asks_first() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    dirty(&pilot).await;
    pilot.ok("key", json!({"keys": "ctrl-q"})).await;
    let shown = pilot.ok("dialog", json!({})).await;
    assert_eq!(
        shown["dialog"]["message"],
        json!("Save changes to a.board?"),
        "{shown}"
    );
    pilot.ok("dialog", json!({"button": "Cancel"})).await;
    assert!(find_node(&pilot.ok("tree", json!({})).await, "board").is_some());
    pilot.ok("key", json!({"keys": "ctrl-q"})).await;
    pilot.ok("dialog", json!({"button": "Don't Save"})).await;
    assert_eq!(std::fs::read_to_string(&a).unwrap(), shapes(&["a", "b"]));
}

/// Replaces `path` the way git does: a new file renamed over it.
fn write_outside(path: &Path, text: &str) {
    let temp = path.with_extension("outside");
    std::fs::write(&temp, text).unwrap();
    std::fs::rename(&temp, path).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clean_board_reloads_after_an_outside_change() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    write_outside(&a, &shapes(&["c"]));
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["shape-c"]}, "timeout_ms": 8000}),
        )
        .await;
    title_is(&pilot, "a.board - Placemat").await;
    assert!(pilot.ok("dialog", json!({})).await.get("dialog").is_none());
}

/// The `placemat` command line, which `make pilot-check-ci` builds beside the timing app.
#[cfg(unix)]
fn placemat_bin() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
    target.join("debug/placemat")
}

/// How long the server gets to answer one edit: it may wait 10 s for its turn and run for 10 s.
#[cfg(unix)]
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// A child process, killed and reaped when dropped, so a failed test leaves none behind.
#[cfg(unix)]
struct Running(Child);

#[cfg(unix)]
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts `command`, sends it `requests` one to a line, and returns the answer to the request
/// with the id 2. Panics when that takes longer than `within`. Its standard error is the test's.
#[cfg(unix)]
fn answer_from(command: &mut Command, requests: &[Value], within: Duration) -> Value {
    use std::io::{BufRead as _, BufReader, Write as _};
    let child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap_or_else(|e| panic!("cannot start {command:?}: {e}"));
    let mut running = Running(child);
    let mut stdin = running.0.stdin.take().unwrap();
    for line in requests {
        writeln!(stdin, "{line}").unwrap();
    }
    // Read on a thread, since a read from a pipe cannot be given a deadline. Killing the child
    // closes the pipe, which ends the thread.
    let lines = BufReader::new(running.0.stdout.take().unwrap()).lines();
    let (tell, answered) = mpsc::channel();
    std::thread::spawn(move || {
        let answer = lines
            .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap())
            .find(|line| line["id"] == 2);
        let _ = tell.send(answer);
    });
    match answered.recv_timeout(within) {
        Ok(Some(answer)) => answer,
        Ok(None) => panic!("the server closed before it answered"),
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("no answer within {within:?}"),
        Err(mpsc::RecvTimeoutError::Disconnected) => panic!("the server wrote no JSON line"),
    }
}

/// One `edit_board` call on `a.board` through `placemat mcp root`, as an AI client makes it:
/// the handshake, the call, and the call's answer line.
#[cfg(unix)]
fn edit_through_mcp(root: &Path, ops: Value) -> Value {
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "pilot", "version": "0"}}});
    let ready = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
        "name": "edit_board", "arguments": {"path": "a.board", "ops": ops}}});
    // `make pilot-check-ci` builds the binary.
    let mut server = Command::new(placemat_bin());
    server.arg("mcp").arg(root);
    answer_from(&mut server, &[hello, ready, call], ANSWER_WITHIN)
}

#[cfg(unix)]
#[test]
#[should_panic(expected = "no answer within 200ms")]
fn a_server_that_never_answers_fails_the_call_in_time() {
    // `sleep` reads nothing and writes nothing.
    let within = Duration::from_millis(200);
    answer_from(Command::new("sleep").arg("5"), &[json!({"id": 2})], within);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_clean_board_reloads_after_an_mcp_edit() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    let ops = json!([{"op": "add", "kind": "rect", "id": "c", "x": 800, "y": 0}]);
    let answer = edit_through_mcp(dir.path(), ops);
    assert_ne!(answer["result"]["isError"], true, "{answer}");
    assert!(answer.get("error").is_none(), "{answer}");
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["shape-c"]}, "timeout_ms": 8000}),
        )
        .await;
    title_is(&pilot, "a.board - Placemat").await;
    assert!(pilot.ok("dialog", json!({})).await.get("dialog").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dirty_board_asks_before_reloading() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    dirty(&pilot).await;
    write_outside(&a, &shapes(&["c"]));
    let kept = pilot
        .ok(
            "dialog",
            json!({"button": "Keep my changes", "timeout_ms": 8000}),
        )
        .await;
    assert_eq!(kept["answered"], json!("Keep my changes"), "{kept}");
    title_is(&pilot, "*a.board - Placemat").await;
    // Undo returns to the loaded state, which the outside change made stale; the deleted
    // shape coming back shows the undo landed before the title is read.
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["shape-a"]}, "timeout_ms": 8000}),
        )
        .await;
    title_is(&pilot, "*a.board - Placemat").await;
    assert!(find_node(&pilot.ok("tree", json!({})).await, "shape-c").is_none());
    write_outside(&a, &shapes(&["a", "b", "c"]));
    pilot
        .ok("dialog", json!({"button": "Reload", "timeout_ms": 8000}))
        .await;
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["shape-c"]}, "timeout_ms": 8000}),
        )
        .await;
    title_is(&pilot, "a.board - Placemat").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_outside_change_waits_while_save_as_is_open() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    title_is(&pilot, "a.board - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-shift-s"})).await;
    write_outside(&a, &shapes(&["c"]));
    // Two poll ticks: a reload that ignored the open prompt would land here.
    pilot.ok("wait", json!({"ms": 5000})).await;
    let c = dir.path().join("c.board");
    pilot.ok("pick_file", json!({"paths": [&c]})).await;
    title_is(&pilot, "c.board - Placemat").await;
    assert_eq!(std::fs::read_to_string(&c).unwrap(), shapes(&["a", "b"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_board_says_so_and_saving_writes_it_again() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a"])).unwrap();
    let pilot = launched_on(&a).await;
    std::fs::remove_file(&a).unwrap();
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["board-missing"]}, "timeout_ms": 8000}),
        )
        .await;
    title_is(&pilot, "*a.board - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    title_is(&pilot, "a.board - Placemat").await;
    assert_eq!(std::fs::read_to_string(&a).unwrap(), shapes(&["a"]));
    assert!(find_node(&pilot.ok("tree", json!({})).await, "board-missing").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reload_that_fails_keeps_the_board_and_says_why() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a"])).unwrap();
    let pilot = launched_on(&a).await;
    write_outside(&a, "<<<<<<< HEAD\nnot a board\n");
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["board-reload-error"]}, "timeout_ms": 8000}),
        )
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(
        find_node(&tree, "shape-a").is_some(),
        "the shown board stays: {tree}"
    );
    title_is(&pilot, "*a.board - Placemat").await;
}

/// Waits up to 10 s for element `id` to leave the tree.
async fn gone(pilot: &Pilot, id: &str) {
    for _ in 0..40 {
        if find_node(&pilot.ok("tree", json!({})).await, id).is_none() {
            return;
        }
        pilot.ok("wait", json!({"ms": 250})).await;
    }
    panic!("{id} stayed in the tree");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restored_board_drops_the_missing_note_without_input() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a"])).unwrap();
    let pilot = launched_on(&a).await;
    std::fs::remove_file(&a).unwrap();
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["board-missing"]}, "timeout_ms": 8000}),
        )
        .await;
    std::fs::write(&a, shapes(&["a"])).unwrap();
    gone(&pilot, "board-missing").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_file_note_replaces_a_failed_reload_note() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a"])).unwrap();
    let pilot = launched_on(&a).await;
    write_outside(&a, "<<<<<<< HEAD\nnot a board\n");
    title_is(&pilot, "*a.board - Placemat").await;
    std::fs::remove_file(&a).unwrap();
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["board-missing"]}, "timeout_ms": 8000}),
        )
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(find_node(&tree, "board-reload-error").is_none(), "{tree}");
    assert!(find_node(&tree, "board-error").is_none(), "{tree}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_link_moved_outside_the_app_is_not_written_through_without_asking() {
    let dir = tempfile::TempDir::new().unwrap();
    let (one, two, link) = (
        dir.path().join("one.board"),
        dir.path().join("two.board"),
        dir.path().join("link.board"),
    );
    std::fs::write(&one, shapes(&["a"])).unwrap();
    std::fs::write(&two, shapes(&["c"])).unwrap();
    std::os::unix::fs::symlink(&one, &link).unwrap();
    let pilot = launched_on(&link).await;
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&two, &link).unwrap();
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["shape-c"]}, "timeout_ms": 8000}),
        )
        .await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let shown = pilot.ok("dialog", json!({})).await;
    let message = shown["dialog"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        message.starts_with("Save to ") && message.contains("two.board"),
        "{shown}"
    );
    pilot.ok("dialog", json!({"button": "Cancel"})).await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    pilot.ok("dialog", json!({"button": "Save"})).await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let after = pilot.ok("dialog", json!({})).await;
    assert!(
        after.get("dialog").is_none(),
        "a confirmed target is not asked again: {after}"
    );
    assert_eq!(std::fs::read_to_string(&one).unwrap(), shapes(&["a"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn saving_a_board_over_the_team_cap_writes_it_and_warns() {
    let dir = tempfile::TempDir::new().unwrap();
    let big = dir.path().join("big.board");
    std::fs::copy(fixture("perf/grid-10000.board"), &big).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&big])).await;
    pilot
        .ok(
            "tree",
            json!({"wait_for": {"id": ["board"]}, "timeout_ms": 30000}),
        )
        .await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-save-warning"]}}))
        .await;
    let name = node(&tree, "board-save-warning")["name"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(name.starts_with("big.board is 1.9 MiB"), "{name}");
    assert!(std::fs::metadata(&big).unwrap().len() > 1 << 20);
    pilot
        .ok(
            "click",
            json!({"target": {"id": ["board-save-warning-dismiss"]}}),
        )
        .await;
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["board-save-warning"]}, "gone": true}),
        )
        .await;
}

/// A freedraw stroke of `n` points along one diagonal, so its box centre lies on the stroke.
fn scribble(i: &str, z: &str, x: i32, n: i32) -> Element {
    let points = (0..n).map(|k| Point::new(k * 2, k)).collect();
    Element::new(
        ElementId::new(i).unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new(z).unwrap(),
        Kind::Freedraw(BoardPath::new(Point::new(x, 0), points)),
    )
}

/// The bytes one element adds to a board's written text.
fn write_one_len(e: &Element) -> usize {
    let mut b = Board::new();
    b.insert(e.clone()).unwrap();
    write(&b).unwrap().len() - write(&Board::new()).unwrap().len()
}

/// Twelve strokes whose text lands just over the team cap and under it less any one stroke.
fn just_over_cap() -> String {
    let build = |last: i32| {
        let mut b = Board::new();
        // Z keys a1..a9 then aA..aC, since a key may not end in 0.
        for (k, z) in "123456789ABC".chars().enumerate() {
            let k = i32::try_from(k).unwrap();
            let n = if k == 11 { last } else { 8000 };
            b.insert(scribble(&format!("s{k:02}"), &format!("a{z}"), k * 2000, n))
                .unwrap();
        }
        write(&b).unwrap()
    };
    // Grow the last stroke until the text passes the cap.
    let mut last = 1;
    let mut text = build(last);
    while text.len() <= LIMITS.team_bytes {
        last += 50;
        text = build(last);
    }
    println!("last stroke holds {last} points");
    text
}

#[tokio::test(flavor = "multi_thread")]
async fn the_over_cap_warning_clears_when_a_save_lands_under_the_cap() {
    let dir = tempfile::TempDir::new().unwrap();
    let big = dir.path().join("big.board");
    let text = just_over_cap();
    std::fs::write(&big, &text).unwrap();
    let size = text.len();
    assert!(size > LIMITS.team_bytes, "{size}");
    let smallest = load(text.as_bytes())
        .unwrap()
        .board
        .elements()
        .map(write_one_len)
        .min()
        .unwrap();
    assert!(size < LIMITS.team_bytes + smallest, "{size} vs {smallest}");
    let started = std::time::Instant::now();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&big])).await;
    pilot
        .ok(
            "tree",
            json!({"wait_for": {"id": ["board"]}, "timeout_ms": 30000}),
        )
        .await;
    println!("loaded in {:?}", started.elapsed());
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board-save-warning"]}}))
        .await;
    // The first visible stroke is clipped at the window edge, so its box centre misses it.
    let tree = pilot.ok("tree", json!({})).await;
    let strokes = leaves(&tree);
    let (x, y, w, h) = rect(strokes[1]);
    assert!(w > 150.0, "second stroke clipped: {w}");
    pilot
        .ok(
            "click",
            json!({"target": {"x": x + w / 2.0, "y": y + h / 2.0}}),
        )
        .await;
    pilot.ok("key", json!({"keys": "delete"})).await;
    title_is(&pilot, "*big.board - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    title_is(&pilot, "big.board - Placemat").await;
    gone(&pilot, "board-save-warning").await;
    let written = std::fs::metadata(&big).unwrap().len();
    assert!(
        usize::try_from(written).unwrap() <= LIMITS.team_bytes,
        "{written}"
    );
}

// Both scenarios rely on chmod binding, which root defeats, as for the save scenarios in edit.rs.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_cannot_be_checked_is_asked_about_and_saved_anyway() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    dirty(&pilot).await;
    title_is(&pilot, "*a.board - Placemat").await;

    /// Gives the file its mode back even when an assertion panics.
    struct Readable<'a>(&'a Path);
    impl Drop for Readable<'_> {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o600));
        }
    }
    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o000)).unwrap();
    let restore = Readable(&a);
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let shown = pilot.ok("dialog", json!({})).await;
    assert_eq!(
        shown["dialog"]["message"],
        json!("a.board could not be checked for outside changes."),
        "{shown}"
    );
    assert_eq!(
        shown["dialog"]["buttons"],
        json!(["Cancel", "Save Anyway"]),
        "{shown}"
    );
    pilot.ok("dialog", json!({"button": "Save Anyway"})).await;
    title_is(&pilot, "a.board - Placemat").await;
    drop(restore);
    let saved = load(&std::fs::read(&a).unwrap()).unwrap().board;
    assert_eq!(saved.len(), 1, "Save Anyway wrote the edit");
}

/// Waits up to 10 s for the app to ask `want`. An answered prompt is gone at once, so the same
/// words read again are a new prompt.
async fn asks(pilot: &Pilot, want: &str) {
    let mut last = Value::Null;
    for _ in 0..40 {
        last = pilot.ok("dialog", json!({})).await;
        if last["dialog"]["message"] == json!(want) {
            return;
        }
        pilot.ok("wait", json!({"ms": 250})).await;
    }
    panic!("the app never asked {want:?}, last: {last}");
}

fn shape_count(path: &Path) -> usize {
    load(&std::fs::read(path).unwrap()).unwrap().board.len()
}

const CHANGED: &str = "a.board changed on disk since you opened it.";

#[tokio::test(flavor = "multi_thread")]
async fn a_change_made_while_overwrite_is_open_is_asked_about_again() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    dirty(&pilot).await;
    title_is(&pilot, "*a.board - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-n"})).await;
    asks(&pilot, "Save changes to a.board?").await;
    write_outside(&a, &shapes(&["c"]));
    pilot.ok("dialog", json!({"button": "Save"})).await;
    asks(&pilot, CHANGED).await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(
        find_node(&tree, "board-save-error").is_none(),
        "a question is not a failure: {tree}"
    );
    let second = shapes(&["d", "e", "f"]);
    write_outside(&a, &second);
    pilot.ok("dialog", json!({"button": "Overwrite"})).await;
    asks(&pilot, CHANGED).await;
    assert_eq!(std::fs::read_to_string(&a).unwrap(), second);
    pilot.ok("dialog", json!({"button": "Overwrite"})).await;
    title_is(&pilot, "Untitled - Placemat").await;
    assert_eq!(shape_count(&a), 1, "the edit was saved before New ran");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_at_a_second_overwrite_prompt_keeps_the_window_and_the_file() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    dirty(&pilot).await;
    title_is(&pilot, "*a.board - Placemat").await;
    let refused = pilot.ok("close", json!({"mode": "window"})).await;
    assert_eq!(refused["closed"], json!(false), "{refused}");
    asks(&pilot, "Save changes to a.board?").await;
    write_outside(&a, &shapes(&["c"]));
    pilot.ok("dialog", json!({"button": "Save"})).await;
    asks(&pilot, CHANGED).await;
    let second = shapes(&["d", "e", "f"]);
    write_outside(&a, &second);
    pilot.ok("dialog", json!({"button": "Overwrite"})).await;
    asks(&pilot, CHANGED).await;
    pilot.ok("dialog", json!({"button": "Cancel"})).await;
    // The poll asking about the change shows the window, its board and its file are all still
    // there, and still unsaved.
    asks(&pilot, "a.board changed on disk.").await;
    assert_eq!(std::fs::read_to_string(&a).unwrap(), second);
    pilot.ok("dialog", json!({"button": "Reload"})).await;
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["shape-d"]}, "timeout_ms": 8000}),
        )
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_after_a_failed_reload_asks_before_replacing_the_file() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a"])).unwrap();
    let pilot = launched_on(&a).await;
    let conflicted = "<<<<<<< HEAD\nnot a board\n";
    write_outside(&a, conflicted);
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["board-reload-error"]}, "timeout_ms": 8000}),
        )
        .await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    asks(&pilot, CHANGED).await;
    assert_eq!(std::fs::read_to_string(&a).unwrap(), conflicted);
    pilot.ok("dialog", json!({"button": "Cancel"})).await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    asks(&pilot, CHANGED).await;
    assert_eq!(std::fs::read_to_string(&a).unwrap(), conflicted);
    pilot.ok("dialog", json!({"button": "Overwrite"})).await;
    title_is(&pilot, "a.board - Placemat").await;
    assert_eq!(std::fs::read_to_string(&a).unwrap(), shapes(&["a"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_after_keeping_my_changes_does_not_ask_again() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"])).unwrap();
    let pilot = launched_on(&a).await;
    dirty(&pilot).await;
    write_outside(&a, &shapes(&["c"]));
    pilot
        .ok(
            "dialog",
            json!({"button": "Keep my changes", "timeout_ms": 8000}),
        )
        .await;
    title_is(&pilot, "*a.board - Placemat").await;
    // The star goes only when the save landed, so no question was in the way.
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    title_is(&pilot, "a.board - Placemat").await;
    let saved = std::fs::read_to_string(&a).unwrap();
    assert!(!saved.contains("\"c\""), "{saved}");
}

#[cfg(unix)]
const LINK_CHANGED: &str = "link.board changed on disk since you opened it.";

/// `one.board` (two shapes), `two.board` (three) and `link.board` leading to the first, as
/// resolved paths, since prompts name the resolved file.
#[cfg(unix)]
fn linked_boards(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let root = std::fs::canonicalize(dir).unwrap();
    let (one, two) = (root.join("one.board"), root.join("two.board"));
    let link = root.join("link.board");
    std::fs::write(&one, shapes(&["a", "b"])).unwrap();
    std::fs::write(&two, shapes(&["c", "d", "e"])).unwrap();
    std::os::unix::fs::symlink(&one, &link).unwrap();
    (one, two, link)
}

/// Points `link` at `to` in one step, so the poll never sees it missing.
#[cfg(unix)]
fn repoint(link: &Path, to: &Path) {
    let fresh = link.with_extension("fresh");
    std::os::unix::fs::symlink(to, &fresh).unwrap();
    std::fs::rename(&fresh, link).unwrap();
}

// Relies on chmod binding, which root defeats.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_link_moved_while_save_anyway_is_open_is_asked_about_and_so_is_a_change_there() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::TempDir::new().unwrap();
    let (one, two, link) = linked_boards(dir.path());
    let pilot = launched_on(&link).await;
    dirty(&pilot).await;
    title_is(&pilot, "*link.board - Placemat").await;
    std::fs::set_permissions(&one, std::fs::Permissions::from_mode(0o000)).unwrap();
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    asks(
        &pilot,
        "link.board could not be checked for outside changes.",
    )
    .await;
    repoint(&link, &two);
    pilot.ok("dialog", json!({"button": "Save Anyway"})).await;
    asks(&pilot, &format!("Save to {}?", two.display())).await;
    assert_eq!(shape_count(&two), 3, "nothing is written before the answer");
    let meanwhile = shapes(&["f", "g", "h", "i"]);
    write_outside(&two, &meanwhile);
    pilot.ok("dialog", json!({"button": "Save"})).await;
    asks(&pilot, LINK_CHANGED).await;
    assert_eq!(std::fs::read_to_string(&two).unwrap(), meanwhile);
    pilot.ok("dialog", json!({"button": "Overwrite"})).await;
    title_is(&pilot, "link.board - Placemat").await;
    assert_eq!(shape_count(&two), 1);
    std::fs::set_permissions(&one, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(shape_count(&one), 2, "the old file is left alone");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn kept_changes_ask_about_the_new_file_and_about_a_change_to_it_meanwhile() {
    let dir = tempfile::TempDir::new().unwrap();
    let (one, two, link) = linked_boards(dir.path());
    let pilot = launched_on(&link).await;
    dirty(&pilot).await;
    title_is(&pilot, "*link.board - Placemat").await;
    repoint(&link, &two);
    asks(&pilot, "link.board changed on disk.").await;
    pilot
        .ok("dialog", json!({"button": "Keep my changes"}))
        .await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    asks(&pilot, &format!("Save to {}?", two.display())).await;
    let meanwhile = shapes(&["f", "g", "h", "i"]);
    write_outside(&two, &meanwhile);
    pilot.ok("dialog", json!({"button": "Save"})).await;
    asks(&pilot, LINK_CHANGED).await;
    assert_eq!(std::fs::read_to_string(&two).unwrap(), meanwhile);
    pilot.ok("dialog", json!({"button": "Overwrite"})).await;
    title_is(&pilot, "link.board - Placemat").await;
    assert_eq!(shape_count(&two), 1);
    assert_eq!(shape_count(&one), 2, "the old file is left alone");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_save_into_a_read_only_folder_says_so() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a"])).unwrap();
    let pilot = launched_on(&a).await;

    let restore = common::read_only_dir(dir.path());
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-save-error"]}}))
        .await;
    drop(restore);
    let said = node(&tree, "board-save-error")["name"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(
        said,
        "Could not save a.board: it or its folder is read-only."
    );
    assert_eq!(std::fs::read_to_string(&a).unwrap(), shapes(&["a"]));
}

/// Ctrl+S and Save As both name the open board, since the refusal is about it.
const NEWER_REFUSED: &str =
    "Could not save: newer.board was made by a newer Placemat, so it is read-only.";

/// Copies the newer-version fixture into `dir` and opens it.
async fn launched_on_newer(dir: &Path) -> (Pilot, std::path::PathBuf, Vec<u8>) {
    let path = dir.join("newer.board");
    std::fs::copy(fixture("readonly/newer.board"), &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let pilot = launched_on(&path).await;
    (pilot, path, before)
}

async fn save_error(pilot: &Pilot) -> String {
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-save-error"]}}))
        .await;
    node(&tree, "board-save-error")["name"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn ctrl_s_on_a_newer_board_says_why_and_leaves_the_file() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path, before) = launched_on_newer(dir.path()).await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(save_error(&pilot).await, NEWER_REFUSED);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn save_as_on_a_newer_board_says_why_and_writes_nothing() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path, before) = launched_on_newer(dir.path()).await;
    let x = dir.path().join("x.board");
    pilot.ok("key", json!({"keys": "ctrl-shift-s"})).await;
    pilot.ok("pick_file", json!({"paths": [&x]})).await;
    let said = save_error(&pilot).await;
    assert_eq!(said, NEWER_REFUSED);
    assert!(!said.contains("x.board"), "banner gave {said:?}");
    assert!(!x.exists(), "a refused Save As leaves no file");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
