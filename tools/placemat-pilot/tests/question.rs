//! Placemat's own question view through the real app. A headless host queues questions for the
//! `dialog` tool instead, unless `PLACEMAT_PILOT_QUESTION` asks for the app's own.

mod common;

use std::path::Path;

use common::dirty::{dirty, shapes, title_is};
use common::{Pilot, find_node, launch_args, launch_with, node, rect};
use placemat_core::board::load;
use serde_json::{Value, json};

const ANSWERS: [&str; 3] = ["answer-0", "answer-1", "answer-2"];

fn own(mut args: Value) -> Value {
    args["env"] = json!({ "PLACEMAT_PILOT_QUESTION": "own" });
    args
}

/// The tree once `id` is there. A session cannot wait for an id, so this looks again.
async fn polled(pilot: &Pilot, id: &str) -> Value {
    let mut tree = Value::Null;
    for _ in 0..40 {
        tree = pilot.ok("tree", json!({})).await;
        if find_node(&tree, id).is_some() {
            return tree;
        }
        pilot.ok("wait", json!({"ms": 250})).await;
    }
    panic!("{id} never showed: {tree}");
}

/// Waits until the question is answered.
async fn answered(pilot: &Pilot) {
    let mut tree = Value::Null;
    for _ in 0..40 {
        tree = pilot.ok("tree", json!({})).await;
        if find_node(&tree, "question").is_none() {
            return;
        }
        pilot.ok("wait", json!({"ms": 250})).await;
    }
    panic!("the question stayed: {tree}");
}

async fn key(pilot: &Pilot, keys: &str) {
    pilot.ok("key", json!({ "keys": keys })).await;
}

/// Draws a box in the middle of the window's lower half.
async fn draw_box(pilot: &Pilot) {
    key(pilot, "r").await;
    let (from, to) = (
        json!({"x": 500.0, "y": 500.0}),
        json!({"x": 640.0, "y": 600.0}),
    );
    pilot.ok("drag", json!({"from": from, "to": to})).await;
}

/// Saves a screenshot for a person to look at.
async fn shoot(pilot: &Pilot, shot: &str) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{shot}.png"));
    pilot.ok("screenshot", json!({ "save_to": path })).await;
    assert!(std::fs::metadata(&path).unwrap().len() > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_holds_the_window_in_both_appearances() {
    let long = format!("{}.board", "a long name ".repeat(18).trim_end());
    let sizes = [
        ("wide", "mine.board", (1280.0, 800.0)),
        ("small", long.as_str(), (480.0, 320.0)),
    ];
    for appearance in ["light", "dark"] {
        for (size, name, (width, height)) in sizes {
            let pilot = Pilot::start().await;
            let dir = tempfile::TempDir::new().unwrap();
            let file = dir.path().join(name);
            std::fs::write(&file, shapes(&["a", "b"])).unwrap();
            let mut args = own(launch_with("headless", &[&file]));
            args["appearance"] = json!(appearance);
            args["width"] = json!(width);
            args["height"] = json!(height);
            pilot.ok("launch", args).await;
            dirty(&pilot).await;
            title_is(&pilot, &format!("*{name} - Placemat")).await;

            key(&pilot, "ctrl-n").await;
            let tree = polled(&pilot, "question").await;
            let question = node(&tree, "question");
            let asked = format!("Save changes to {name}?");
            assert_eq!(question["name"], json!(asked), "{question}");
            let (x, y, w, h) = rect(question);
            assert!(x >= 0.0 && x + w <= width, "{x} {w}");
            assert!(y >= 0.0 && y + h <= height, "{y} {h}");
            for (id, name) in ANSWERS.into_iter().zip(["Save", "Don't Save", "Cancel"]) {
                let answer = node(&tree, id);
                assert_eq!(answer["name"], json!(name), "{answer}");
                let b = rect(answer);
                assert!(b.0 >= x && b.0 + b.2 <= x + w, "{id} {b:?}");
                assert!(b.1 >= y && b.1 + b.3 <= y + h, "{id} {b:?}");
            }
            shoot(&pilot, &format!("question-{size}-{appearance}")).await;

            // The wheel and the keys of the board do nothing, and Return saves.
            let far = json!({"x": 20.0, "y": height - 20.0});
            pilot
                .ok("scroll", json!({"target": far, "notches": 2}))
                .await;
            key(&pilot, "delete").await;
            key(&pilot, "tab").await;
            shoot(&pilot, &format!("question-{size}-{appearance}-second")).await;
            key(&pilot, "shift-tab").await;
            key(&pilot, "enter").await;
            answered(&pilot).await;
            title_is(&pilot, "Untitled - Placemat").await;
            let saved = load(&std::fs::read(&file).unwrap()).unwrap().board;
            assert_eq!(saved.len(), 1, "not the board as it was asked about");
            pilot.ok("close", json!({})).await;
            pilot.assert_bus_untouched();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_question_kind_fails_the_launch() {
    let pilot = Pilot::start().await;
    let mut args = launch_args("headless");
    args["env"] = json!({ "PLACEMAT_PILOT_QUESTION": "theirs" });
    let refused = pilot.refused("launch", args).await;
    assert!(
        refused.contains("PLACEMAT_PILOT_QUESTION=") && refused.contains("theirs"),
        "{refused}"
    );
}

// The installed app's own start and a real window: what a screen reader is given, and the keys.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a session window; runs in the local make pilot-check"]
async fn a_question_holds_a_session_window() {
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_args("session")).await;
    polled(&pilot, "open-board").await;
    key(&pilot, "ctrl-n").await;
    polled(&pilot, "board-canvas").await;
    draw_box(&pilot).await;

    key(&pilot, "ctrl-n").await;
    let tree = polled(&pilot, "question").await;
    let question = node(&tree, "question");
    assert_eq!(question["name"], json!("Save changes to Untitled?"));
    for (id, name) in ANSWERS.into_iter().zip(["Save", "Don't Save", "Cancel"]) {
        assert_eq!(node(&tree, id)["name"], json!(name));
    }
    shoot(&pilot, "question-session").await;
    key(&pilot, "escape").await;
    answered(&pilot).await;

    // The board is still unsaved, so the question comes again.
    key(&pilot, "ctrl-n").await;
    polled(&pilot, "question").await;
    key(&pilot, "tab").await;
    key(&pilot, "enter").await;
    answered(&pilot).await;

    // Don't Save brought a new board, which nothing is asked about.
    key(&pilot, "ctrl-n").await;
    pilot.ok("wait", json!({"ms": 1000})).await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(find_node(&tree, "question").is_none(), "{tree}");
}
