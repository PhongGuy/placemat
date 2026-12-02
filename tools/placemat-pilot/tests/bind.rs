//! Arrow binding through the window: draw between shapes, follow a move, the no-bind key,
//! unbinding by the end handle, a target removed outside the app, and the bind distance and
//! gap on screen.

mod common;

use std::path::{Path, PathBuf};

use common::{Pilot, decode, find_node, launch_with, near, node, rect};
use placemat_core::board::{
    Anchor, Arrow, ArrowEnd, Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind,
    Point, Seed, Size, ZKey, write,
};
use serde_json::{Value, json};
use tempfile::TempDir;

/// The default stroke's ink, #1e1e1e.
const INK: [u8; 3] = [0x1e, 0x1e, 0x1e];

/// The no-bind key as the pilot names it: Cmd on macOS, Ctrl elsewhere.
const NO_BIND: &str = if cfg!(target_os = "macos") {
    "cmd"
} else {
    "ctrl"
};

fn id(s: &str) -> ElementId {
    ElementId::new(s).unwrap()
}

/// A solid #a5d8ff 200 x 100 box at (`x`, 0) with a straight (roughness 0) outline.
fn shape(i: &str, z: &str, x: i32) -> Element {
    let mut b = Boxed::new(Point::new(x, 0), Size::new(200, 100));
    b.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Solid,
    };
    let mut e = Element::new(
        id(i),
        Seed::new(1).unwrap(),
        ZKey::new(z).unwrap(),
        Kind::Rect(b),
    );
    e.stroke.roughness = 0;
    e
}

/// Boxes a at the origin and b at x 600.
fn shapes() -> Board {
    let mut board = Board::new();
    board.insert(shape("a", "a1", 0)).unwrap();
    board.insert(shape("b", "a2", 600)).unwrap();
    board
}

/// `shapes()` and the arrow x bound from the middle of a's right side to the middle of
/// b's left side.
fn linked() -> Board {
    let mut board = shapes();
    let end = |t: &str, ax: u16| ArrowEnd::Bound {
        target: id(t),
        anchor: Anchor::new(ax, 5_000),
    };
    let arrow = Arrow::new(end("a", 10_000), end("b", 0));
    let x = Element::new(
        id("x"),
        Seed::new(2).unwrap(),
        ZKey::new("a3").unwrap(),
        Kind::Arrow(arrow),
    );
    board.insert(x).unwrap();
    board
}

/// Writes `text` as a board, launches headless on it in the light appearance, where the
/// stroke paints as `INK`, and waits for the toolbar.
async fn open(text: &str) -> (Pilot, TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("bind.board");
    std::fs::write(&path, text).unwrap();
    let pilot = Pilot::start().await;
    let mut launch = launch_with("headless", &[&path]);
    launch["appearance"] = json!("light");
    pilot.ok("launch", launch).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["toolbar"]}}))
        .await;
    (pilot, dir, path)
}

async fn tree(pilot: &Pilot) -> Value {
    pilot.ok("tree", json!({})).await
}

fn point(p: (f64, f64)) -> Value {
    json!({"x": p.0, "y": p.1})
}

/// Where world points land in the window.
#[derive(Clone, Copy, Debug)]
struct Cam {
    origin: (f64, f64),
    zoom: f64,
}

impl Cam {
    fn at(self, (x, y): (f64, f64)) -> (f64, f64) {
        (self.origin.0 + x * self.zoom, self.origin.1 + y * self.zoom)
    }
}

/// Selects box a with a click on its leaf centre and reads the camera off its NW and SE
/// handles, which sit 4 px outside (0, 0) and (200, 100). Leaves a selected.
async fn camera(pilot: &Pilot) -> Cam {
    let a = rect(node(&tree(pilot).await, "shape-a"));
    let centre = (a.0 + a.2 / 2.0, a.1 + a.3 / 2.0);
    pilot.ok("click", json!({"target": point(centre)})).await;
    let t = tree(pilot).await;
    let mid = |n: &str| {
        let r = rect(node(&t, n));
        (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0)
    };
    let (nw, se) = (mid("handle-a-nw"), mid("handle-a-se"));
    Cam {
        origin: (nw.0 + 4.0, nw.1 + 4.0),
        zoom: (se.0 - nw.0 - 8.0) / 200.0,
    }
}

/// Picks the arrow tool and drags from `from` to `to` (window px), holding `modifiers`.
async fn arrow(pilot: &Pilot, from: (f64, f64), to: (f64, f64), modifiers: &[&str]) {
    pilot
        .ok("click", json!({"target": {"id": ["tool-arrow"]}}))
        .await;
    let args = json!({"from": point(from), "to": point(to), "modifiers": modifiers});
    pilot.ok("drag", args).await;
}

async fn save(pilot: &Pilot, path: &Path) -> String {
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    std::fs::read_to_string(path).unwrap()
}

/// The (before, after) pairs of lines that differ between two saves of equal length.
fn changed(before: &str, after: &str) -> Vec<(String, String)> {
    assert_eq!(before.lines().count(), after.lines().count(), "{after}");
    before
        .lines()
        .zip(after.lines())
        .filter(|(o, n)| o != n)
        .map(|(o, n)| (o.to_owned(), n.to_owned()))
        .collect()
}

/// The target and anchor of the first saved `key` line (`from` or `to`), such as
/// `    to "b" x=0 y=0.5`; None for a free end or no such line.
fn end_of(text: &str, key: &str) -> Option<(String, f64, f64)> {
    let line = text
        .lines()
        .find(|l| l.trim_start().starts_with(&format!("{key} ")))?;
    let mut words = line.split_whitespace().skip(1);
    let target = words
        .next()?
        .strip_prefix('"')?
        .strip_suffix('"')?
        .to_owned();
    let mut value = |k: &str| -> Option<f64> { words.next()?.strip_prefix(k)?.parse().ok() };
    let x = value("x=")?;
    let y = value("y=")?;
    Some((target, x, y))
}

/// Replaces `path` the way git does: a new file renamed over it.
fn write_outside(path: &Path, text: &str) {
    let temp = path.with_extension("outside");
    std::fs::write(&temp, text).unwrap();
    std::fs::rename(&temp, path).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_arrow_drawn_from_a_to_b_saves_both_bindings() {
    let (pilot, _dir, path) = open(&write(&shapes()).unwrap()).await;
    let cam = camera(&pilot).await;
    arrow(&pilot, cam.at((190.0, 50.0)), cam.at((610.0, 50.0)), &[]).await;
    let saved = save(&pilot, &path).await;
    let (from, fx, fy) = end_of(&saved, "from").unwrap_or_else(|| panic!("bound start: {saved}"));
    let (to, tx, ty) = end_of(&saved, "to").unwrap_or_else(|| panic!("bound end: {saved}"));
    assert_eq!(
        (from.as_str(), fx, to.as_str(), tx),
        ("a", 1.0, "b", 0.0),
        "{saved}"
    );
    assert!(
        (fy - 0.5).abs() < 0.02 && (ty - 0.5).abs() < 0.02,
        "{saved}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_a_changes_only_its_at_line_and_the_arrow_follows_while_dragging() {
    let original = write(&linked()).unwrap();
    let (pilot, dir, path) = open(&original).await;
    let cam = camera(&pilot).await;
    let from = cam.at((100.0, 50.0));
    let to = (from.0, from.1 + 150.0);
    let held = pilot
        .ok(
            "drag",
            json!({"from": point(from), "to": point(to), "hold": true}),
        )
        .await;
    assert_eq!(held["held"], json!(true), "{held}");
    let shot_path = dir.path().join("moving.png");
    pilot.ok("screenshot", json!({"save_to": shot_path})).await;
    pilot.ok("drag", json!({})).await;
    let shot = decode(&shot_path);
    // a moves down 150 px, so the shaft's middle at world x 400 drops by half that.
    let dy = 150.0 / cam.zoom;
    let around = |p: (f64, f64)| (p.0 - 8.0, p.1 - 8.0, 16.0, 16.0);
    let now = near(&shot, around(cam.at((400.0, 50.0 + dy / 2.0))), INK, 60);
    let then = near(&shot, around(cam.at((400.0, 50.0))), INK, 60);
    assert!(now > 0, "the arrow follows a while the drag is held");
    assert_eq!(then, 0, "the arrow's old path is hidden while it follows");
    let diff = changed(&original, &save(&pilot, &path).await);
    assert_eq!(diff.len(), 1, "{diff:?}");
    assert_eq!(diff[0].0, "    at 0 0");
    assert!(diff[0].1.starts_with("    at 0 "), "{diff:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_bind_drag_draws_a_free_arrow() {
    let (pilot, _dir, path) = open(&write(&shapes()).unwrap()).await;
    let cam = camera(&pilot).await;
    arrow(
        &pilot,
        cam.at((190.0, 50.0)),
        cam.at((610.0, 50.0)),
        &[NO_BIND],
    )
    .await;
    let saved = save(&pilot, &path).await;
    assert!(
        saved.contains("\n    from ") && saved.contains("\n    to "),
        "an arrow: {saved}"
    );
    assert_eq!(end_of(&saved, "from"), None, "{saved}");
    assert_eq!(end_of(&saved, "to"), None, "{saved}");
}

#[tokio::test(flavor = "multi_thread")]
async fn dragging_the_end_handle_off_b_frees_only_that_end() {
    let original = write(&linked()).unwrap();
    let (pilot, _dir, path) = open(&original).await;
    let cam = camera(&pilot).await;
    pilot
        .ok("click", json!({"target": point(cam.at((400.0, 50.0)))}))
        .await;
    let t = tree(&pilot).await;
    let handle = rect(
        find_node(&t, "handle-x-end").unwrap_or_else(|| panic!("a bound end has a handle: {t}")),
    );
    let from = (handle.0 + handle.2 / 2.0, handle.1 + handle.3 / 2.0);
    pilot
        .ok(
            "drag",
            json!({"from": point(from), "to": point(cam.at((400.0, 180.0)))}),
        )
        .await;
    let diff = changed(&original, &save(&pilot, &path).await);
    assert_eq!(diff.len(), 1, "{diff:?}");
    assert_eq!(diff[0].0, "    to \"b\" x=0 y=0.5");
    let free: Vec<f64> = diff[0]
        .1
        .trim()
        .strip_prefix("to ")
        .unwrap_or_else(|| panic!("not a to line: {diff:?}"))
        .split_whitespace()
        .map(|v| v.parse().unwrap_or_else(|_| panic!("not free: {diff:?}")))
        .collect();
    assert!(
        free.len() == 2 && (free[0] - 400.0).abs() <= 2.0 && (free[1] - 180.0).abs() <= 2.0,
        "freed where it was dropped: {diff:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_removed_outside_the_app_frees_the_end_with_a_warning() {
    let text = write(&linked()).unwrap();
    let (pilot, _dir, path) = open(&text).await;
    let without_b = text
        .split("\n\n")
        .filter(|block| !block.starts_with("rect \"b\""))
        .collect::<Vec<_>>()
        .join("\n\n");
    assert!(!without_b.contains("rect \"b\"") && without_b.contains("arrow \"x\""));
    write_outside(&path, &without_b);
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["board-warnings"]}, "timeout_ms": 8000}),
        )
        .await;
    let t = tree(&pilot).await;
    let listed = node(&t, "board-warnings")["name"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(listed.contains("bound to missing b"), "{listed}");
    assert!(find_node(&t, "shape-b").is_none(), "{t}");
    assert!(find_node(&t, "shape-x").is_some(), "{t}");
}
