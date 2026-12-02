//! Arrow binding through the window: draw between shapes, follow a move, the no-bind key,
//! unbinding by the end handle, a target removed outside the app, and the bind distance and
//! gap on screen.

mod common;

use std::path::{Path, PathBuf};

use common::{Pilot, Shot, WINDOW_W, area, decode, find_node, launch_with, near, node, rect};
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

/// Device pixels inside the logical box `b` whose colour differs between two shots of one
/// window by more than `tol` on any channel.
fn differing(one: &Shot, two: &Shot, b: (f64, f64, f64, f64), tol: u8) -> usize {
    let s = f64::from(one.width) / WINDOW_W;
    let (x0, y0) = ((b.0 * s).max(0.0) as usize, (b.1 * s).max(0.0) as usize);
    let x1 = (((b.0 + b.2) * s) as usize).min(one.width as usize);
    let y1 = (((b.1 + b.3) * s) as usize).min(one.height as usize);
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = y * one.line + x * one.samples;
            let (p, q) = (&one.data[i..i + 3], &two.data[i..i + 3]);
            if p.iter().zip(q).any(|(a, b)| a.abs_diff(*b) > tol) {
                n += 1;
            }
        }
    }
    n
}

/// The clear pixels on the row through window point `from` (which must be on ink), between
/// the end of that ink run and the next ink to the right. Ink is darker than 128 on every
/// channel.
fn clear_run(shot: &Shot, from: (f64, f64)) -> usize {
    let s = f64::from(shot.width) / WINDOW_W;
    let (row, mut col) = ((from.1 * s) as usize, (from.0 * s) as usize);
    let width = shot.width as usize;
    let ink = |c: usize| {
        let i = row * shot.line + c * shot.samples;
        shot.data[i..i + 3].iter().all(|&v| v < 128)
    };
    assert!(ink(col), "the scan starts on the shaft");
    while col < width && ink(col) {
        col += 1;
    }
    let start = col;
    while col < width && !ink(col) {
        col += 1;
    }
    assert!(col < width, "ink ends the run");
    col - start
}

#[tokio::test(flavor = "multi_thread")]
async fn an_end_binds_and_hints_within_fifteen_pixels_and_not_beyond() {
    let (pilot, dir, path) = open(&write(&shapes()).unwrap()).await;
    let cam = camera(&pilot).await;
    pilot.ok("key", json!({"keys": "escape"})).await;
    let b = rect(node(&tree(&pilot).await, "shape-b"));
    // A strip just right of b's box: inside the hint, clear of the arrow drawn from the left.
    let band = (b.0 + b.2 + 1.0, b.1 + b.3 / 4.0, 2.0, b.3 / 2.0);
    let edge = cam.at((600.0, 50.0));
    let (within, beyond) = ((edge.0 - 10.0, edge.1), (edge.0 - 25.0, edge.1));
    let shot = |name: &str| dir.path().join(name);
    pilot
        .ok("screenshot", json!({"save_to": shot("idle.png")}))
        .await;
    pilot
        .ok("click", json!({"target": {"id": ["tool-arrow"]}}))
        .await;
    let args = json!({"from": point(cam.at((190.0, 50.0))), "to": point(within), "hold": true});
    let held = pilot.ok("drag", args).await;
    assert_eq!(held["held"], json!(true), "{held}");
    pilot
        .ok("screenshot", json!({"save_to": shot("within.png")}))
        .await;
    pilot
        .ok("drag", json!({"to": point(beyond), "hold": true}))
        .await;
    pilot
        .ok("screenshot", json!({"save_to": shot("beyond.png")}))
        .await;
    pilot.ok("drag", json!({})).await;
    let idle = decode(&shot("idle.png"));
    let hinted = differing(&idle, &decode(&shot("within.png")), band, 8);
    let n = area(&idle, band);
    assert!(hinted * 2 > n, "10 px from b hints b: {hinted} of {n}");
    assert_eq!(
        differing(&idle, &decode(&shot("beyond.png")), band, 8),
        0,
        "25 px from b hints nothing"
    );
    let saved = save(&pilot, &path).await;
    assert_eq!(
        end_of(&saved, "to"),
        None,
        "released 25 px away, the end is free: {saved}"
    );
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    arrow(&pilot, cam.at((190.0, 50.0)), within, &[]).await;
    let saved = save(&pilot, &path).await;
    let (to, tx, _) = end_of(&saved, "to")
        .unwrap_or_else(|| panic!("released 10 px away, the end binds: {saved}"));
    assert_eq!((to.as_str(), tx), ("b", 0.0), "{saved}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bound_end_stops_a_gap_short_of_the_outline() {
    let (pilot, dir, path) = open(&write(&shapes()).unwrap()).await;
    let cam = camera(&pilot).await;
    pilot
        .ok("click", json!({"target": {"id": ["tool-arrow"]}}))
        .await;
    // A straight shaft, so the row through its middle meets the tip.
    pilot
        .ok("click", json!({"target": {"id": ["style-roughness-0"]}}))
        .await;
    let args = json!({"from": point(cam.at((190.0, 50.0))), "to": point(cam.at((610.0, 50.0)))});
    pilot.ok("drag", args).await;
    // Deselect, so the end handle square does not cover the gap.
    pilot.ok("key", json!({"keys": "escape"})).await;
    let shot_path = dir.path().join("gap.png");
    pilot.ok("screenshot", json!({"save_to": shot_path})).await;
    let saved = save(&pilot, &path).await;
    assert!(
        end_of(&saved, "to").is_some(),
        "the end bound to b: {saved}"
    );
    let run = clear_run(&decode(&shot_path), cam.at((400.0, 50.0)));
    // 4 + width / 20 world units at the default width of 20 tenths.
    let gap = 5.0 * cam.zoom;
    eprintln!(
        "gap at zoom {:.3}: {run} px clear between the tip and b's outline, gap {gap:.1} px",
        cam.zoom
    );
    assert!(run as f64 >= cam.zoom, "a visible gap: {run} px");
    assert!(run as f64 <= gap + 3.0, "no wider than the gap: {run} px");
}
