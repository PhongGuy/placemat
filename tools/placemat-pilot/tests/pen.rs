//! The pen through the window: its button and keys, one stroke saved as one block, Escape
//! mid-stroke, and a looped stroke that stays solid where it crosses, in light and dark.

mod common;

use std::path::{Path, PathBuf};

use common::{Pilot, area, decode, launch_with, leaves, near, node, rect};
use placemat_core::board::{Board, Dash, Kind, read_file, write};
use serde_json::{Value, json};
use tempfile::TempDir;

type Bx = (f64, f64, f64, f64);

const INK: [u8; 3] = [0x1e, 0x1e, 0x1e];
const INK_DARK: [u8; 3] = [0xd3, 0xd3, 0xd3];
/// Generous for antialiasing; the probes sit well inside the ink.
const INK_TOL: u8 = 60;

async fn open(text: &str, appearance: &str) -> (Pilot, TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("pen.board");
    std::fs::write(&path, text).unwrap();
    let pilot = Pilot::start().await;
    let mut launch = launch_with("headless", &[&path]);
    launch["appearance"] = json!(appearance);
    pilot.ok("launch", launch).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["toolbar"]}}))
        .await;
    (pilot, dir, path)
}

async fn tree(pilot: &Pilot) -> Value {
    pilot.ok("tree", json!({})).await
}

/// Clicks empty canvas near its bottom-left corner so the board has focus; the canvas bounds.
async fn focus(pilot: &Pilot) -> Bx {
    let b = rect(node(&tree(pilot).await, "board"));
    pilot
        .ok(
            "click",
            json!({"target": {"x": b.0 + 10.0, "y": b.1 + b.3 - 10.0}}),
        )
        .await;
    b
}

fn pen_on(t: &Value) -> bool {
    node(t, "tool-pen")["checked"].as_bool() == Some(true)
}

fn at(p: (f64, f64)) -> Value {
    json!({"x": p.0, "y": p.1})
}

async fn save(pilot: &Pilot, path: &Path) -> String {
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    std::fs::read_to_string(path).unwrap()
}

/// Whether at least three quarters of the logical box `b` is within `INK_TOL` of `ink`.
fn inked(shot: &common::Shot, b: Bx, ink: [u8; 3]) -> bool {
    let all = area(shot, b);
    all > 0 && near(shot, b, ink, INK_TOL) * 4 >= all * 3
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pen_drag_saves_one_freedraw_block_and_resaves_byte_identically() {
    let original = write(&Board::new()).unwrap();
    let (pilot, _dir, path) = open(&original, "light").await;
    let c = focus(&pilot).await;
    pilot.ok("key", json!({"keys": "p"})).await;
    assert!(pen_on(&tree(&pilot).await), "p picks the pen");
    let from = (c.0 + c.2 * 0.3, c.1 + c.3 * 0.4);
    let to = (from.0 + 300.0, from.1 + 120.0);
    pilot
        .ok(
            "drag",
            json!({"from": at(from), "to": at(to), "steps": 100}),
        )
        .await;

    let t = tree(&pilot).await;
    let shapes = leaves(&t);
    assert_eq!(shapes.len(), 1, "one stroke: {t}");
    let name = shapes[0]["name"].as_str().unwrap_or("");
    assert!(name.starts_with("Freedraw "), "{name}");
    assert_ne!(
        shapes[0]["selected"].as_bool(),
        Some(true),
        "the pen leaves its stroke unselected"
    );
    assert!(pen_on(&t), "the pen stays picked");

    let saved = save(&pilot, &path).await;
    let rest = saved
        .strip_prefix(original.as_str())
        .unwrap_or_else(|| panic!("the header moved: {saved}"));
    assert!(rest.starts_with("\nfreedraw \""), "{rest}");
    assert_eq!(rest.matches("\n}").count(), 1, "one block: {rest}");
    let board = read_file(&path).unwrap().board;
    let e = board.elements().next().unwrap();
    let Kind::Freedraw(p) = &e.kind else {
        panic!("not a freedraw: {e:?}");
    };
    assert_eq!(p.points.len(), 2, "a straight drag simplifies to its ends");
    assert_eq!((e.stroke.roughness, e.stroke.dash), (10, Dash::Solid));

    assert_eq!(
        save(&pilot, &path).await,
        saved,
        "a second save is byte-identical"
    );
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    assert!(
        leaves(&tree(&pilot).await).is_empty(),
        "one undo takes the stroke back"
    );
}

// The other scenarios reach the pen by its keys; this one goes through the toolbar button alone.
#[tokio::test(flavor = "multi_thread")]
async fn clicking_the_pencil_button_picks_the_pen_and_a_drag_draws_a_stroke() {
    let (pilot, _dir, _path) = open(&write(&Board::new()).unwrap(), "light").await;
    let c = rect(node(&tree(&pilot).await, "board"));
    assert!(!pen_on(&tree(&pilot).await), "the pen starts unpicked");
    pilot
        .ok("click", json!({"target": {"id": ["tool-pen"]}}))
        .await;
    assert!(pen_on(&tree(&pilot).await), "the button picks the pen");

    let from = (c.0 + c.2 * 0.3, c.1 + c.3 * 0.4);
    pilot
        .ok(
            "drag",
            json!({"from": at(from), "to": at((from.0 + 200.0, from.1 + 80.0)), "steps": 40}),
        )
        .await;
    let t = tree(&pilot).await;
    let shapes = leaves(&t);
    assert_eq!(shapes.len(), 1, "one stroke: {t}");
    let name = shapes[0]["name"].as_str().unwrap_or("");
    assert!(name.starts_with("Freedraw "), "{name}");
    assert!(pen_on(&t), "the pen stays picked");
}

#[tokio::test(flavor = "multi_thread")]
async fn escape_mid_stroke_draws_nothing_and_keeps_the_pen() {
    let (pilot, _dir, _path) = open(&write(&Board::new()).unwrap(), "light").await;
    let c = focus(&pilot).await;
    pilot.ok("key", json!({"keys": "8"})).await;
    let from = (c.0 + c.2 * 0.3, c.1 + c.3 * 0.4);
    pilot
        .ok("drag", json!({"from": at(from), "to": at((from.0 + 200.0, from.1)), "steps": 40, "hold": true}))
        .await;
    pilot.ok("key", json!({"keys": "escape"})).await;
    pilot
        .ok(
            "drag",
            json!({"to": at((from.0 + 200.0, from.1 + 100.0)), "steps": 20}),
        )
        .await;
    let t = tree(&pilot).await;
    assert!(leaves(&t).is_empty(), "Escape dropped the stroke: {t}");
    assert!(pen_on(&t), "Escape mid-stroke keeps the pen");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_pen_button_names_its_keys_and_a_read_only_board_disables_it() {
    let text = common::newer_board(&write(&Board::new()).unwrap());
    let (pilot, _dir, _path) = open(&text, "light").await;
    let t = tree(&pilot).await;
    let n = node(&t, "tool-pen");
    assert!(
        n["name"].as_str().unwrap_or("").ends_with("(P or 8)"),
        "{n}"
    );
    assert_eq!(n["disabled"].as_bool(), Some(true), "{n}");
}

/// Draws an hourglass whose diagonals cross at the canvas middle with the pen at width 4,
/// screenshots the live draft halfway along the first diagonal and the committed stroke, and
/// checks both show ink there, the crossing included. Shots stay in `keep` for review.
async fn hourglass(appearance: &str, ink: [u8; 3], keep: &Path) {
    let (pilot, _dir, _path) = open(&write(&Board::new()).unwrap(), appearance).await;
    let c = focus(&pilot).await;
    let mid = (c.0 + c.2 / 2.0, c.1 + c.3 / 2.0);
    // A small pan hands the camera to the user, so committing the stroke does not refit the view.
    pilot
        .ok(
            "drag",
            json!({"from": at(mid), "to": at((mid.0 + 10.0, mid.1 + 10.0)), "button": "middle"}),
        )
        .await;
    pilot.ok("key", json!({"keys": "p"})).await;
    pilot
        .ok("click", json!({"target": {"id": ["style-width-4"]}}))
        .await;
    let a = (mid.0 - 100.0, mid.1 - 100.0);
    let b = (mid.0 + 100.0, mid.1 + 100.0);
    let c2 = (mid.0 + 100.0, mid.1 - 100.0);
    let d = (mid.0 - 100.0, mid.1 + 100.0);
    pilot
        .ok(
            "drag",
            json!({"from": at(a), "to": at(b), "steps": 50, "hold": true}),
        )
        .await;
    let live = keep.join(format!("pen-{appearance}-live.png"));
    pilot.ok("screenshot", json!({"save_to": live})).await;
    let on_first = (mid.0 - 51.0, mid.1 - 51.0, 2.0, 2.0);
    assert!(
        inked(&decode(&live), on_first, ink),
        "{appearance}: the live draft paints"
    );

    pilot
        .ok("drag", json!({"to": at(c2), "steps": 50, "hold": true}))
        .await;
    pilot.ok("drag", json!({"to": at(d), "steps": 50})).await;
    let done = keep.join(format!("pen-{appearance}-loop.png"));
    pilot.ok("screenshot", json!({"save_to": done})).await;
    let shot = decode(&done);
    assert!(
        inked(&shot, on_first, ink),
        "{appearance}: the committed stroke paints"
    );
    let crossing = (mid.0 - 1.0, mid.1 - 1.0, 2.0, 2.0);
    assert!(
        inked(&shot, crossing, ink),
        "{appearance}: the crossing is ink, not a hole"
    );
    assert_eq!(leaves(&tree(&pilot).await).len(), 1, "one stroke");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_looped_stroke_stays_solid_where_it_crosses_in_light_and_dark() {
    let keep = TempDir::new().unwrap();
    hourglass("light", INK, keep.path()).await;
    hourglass("dark", INK_DARK, keep.path()).await;
}
