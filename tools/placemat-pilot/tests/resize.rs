//! Resizing through the handles: drag a handle leaf, save, and read the file back.

mod common;

use common::{Pilot, decode, find_node, launch_with, node, rect, segment};
use placemat_core::board::{
    Anchor, Arrow, ArrowEnd, Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Path,
    Point, Seed, Size, ZKey, write,
};
use serde_json::{Value, json};

type Bx = (f64, f64, f64, f64);

fn filled(i: &str, z: &str, x: i32) -> Element {
    let mut b = Boxed::new(Point::new(x, 0), Size::new(200, 100));
    b.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Solid,
    };
    let (id, seed, z) = (
        ElementId::new(i).unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new(z).unwrap(),
    );
    Element::new(id, seed, z, Kind::Rect(b))
}

/// Solid boxes `a` at the origin and `c` at x 600, both 200 x 100, and the line `l` from
/// (0, 300) to (200, 300).
fn resize_board() -> Board {
    let mut board = Board::new();
    board.insert(filled("a", "a1", 0)).unwrap();
    board.insert(filled("c", "a2", 600)).unwrap();
    let line = Path::new(
        Point::new(0, 300),
        vec![Point::new(0, 0), Point::new(2000, 0)],
    );
    let l = Element::new(
        ElementId::new("l").unwrap(),
        Seed::new(2).unwrap(),
        ZKey::new("a3").unwrap(),
        Kind::Line(line),
    );
    board.insert(l).unwrap();
    board
}

async fn open(text: &str) -> (Pilot, tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("resize.board");
    std::fs::write(&path, text).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    (pilot, dir, path)
}

fn centre(b: Bx) -> (f64, f64) {
    (b.0 + b.2 / 2.0, b.1 + b.3 / 2.0)
}

fn at(p: (f64, f64)) -> Value {
    json!({"x": p.0, "y": p.1})
}

fn leaf_centre(tree: &Value, id: &str) -> (f64, f64) {
    centre(rect(node(tree, id)))
}

fn handle_ids(tree: &Value) -> Vec<String> {
    tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| segment(n).to_owned())
        .filter(|s| s.starts_with("handle-"))
        .collect()
}

/// Clicks the window point `p` and returns the tree after it.
async fn click(pilot: &Pilot, p: (f64, f64)) -> Value {
    pilot.ok("click", json!({"target": at(p)})).await;
    pilot.ok("tree", json!({})).await
}

/// Selects shape `id` with a click on its leaf centre and returns the tree after it.
async fn select(pilot: &Pilot, id: &str) -> Value {
    let tree = pilot.ok("tree", json!({})).await;
    click(pilot, leaf_centre(&tree, &format!("shape-{id}"))).await
}

/// The window position of world (0, 0) and the zoom, read off box `a`'s NW and SE handle
/// leaves, which sit 4 px outside its corners (0, 0) and (200, 100).
fn camera_of_a(tree: &Value) -> ((f64, f64), f64) {
    let nw = leaf_centre(tree, "handle-a-nw");
    let se = leaf_centre(tree, "handle-a-se");
    ((nw.0 + 4.0, nw.1 + 4.0), (se.0 - nw.0 - 8.0) / 200.0)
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

/// The numbers after `key` on a saved line such as `    size 260 140`.
fn numbers(line: &str, key: &str) -> Vec<f64> {
    line.trim()
        .strip_prefix(key)
        .unwrap_or_else(|| panic!("not a {key} line: {line}"))
        .split_whitespace()
        .map(|v| v.parse().unwrap())
        .collect()
}

async fn save(pilot: &Pilot, path: &std::path::Path) -> String {
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    std::fs::read_to_string(path).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn dragging_the_south_east_handle_changes_only_the_size_line() {
    let original = write(&resize_board()).unwrap();
    let (pilot, _dir, path) = open(&original).await;
    let tree = select(&pilot, "a").await;
    assert!(
        find_node(&tree, "handle-a-se").is_some(),
        "a selected box shows its handles: {:?}",
        handle_ids(&tree)
    );
    let (_, zoom) = camera_of_a(&tree);
    let from = leaf_centre(&tree, "handle-a-se");
    let to = (from.0 + 60.0, from.1 + 40.0);
    pilot
        .ok("drag", json!({"from": at(from), "to": at(to)}))
        .await;
    let moved = leaf_centre(&pilot.ok("tree", json!({})).await, "handle-a-se");
    assert!(
        (moved.0 - to.0).abs() < 2.0 && (moved.1 - to.1).abs() < 2.0,
        "the handle follows: {from:?} -> {moved:?}"
    );
    let diff = changed(&original, &save(&pilot, &path).await);
    assert_eq!(diff.len(), 1, "{diff:?}");
    assert_eq!(diff[0].0, "    size 200 100");
    let size = numbers(&diff[0].1, "size");
    let want = [200.0 + 60.0 / zoom, 100.0 + 40.0 / zoom];
    assert!(
        size.iter().zip(want).all(|(g, w)| (g - w).abs() <= 2.0),
        "{} at zoom {zoom}",
        diff[0].1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shift_corner_drag_keeps_the_ratio() {
    let original = write(&resize_board()).unwrap();
    let (pilot, _dir, path) = open(&original).await;
    let tree = select(&pilot, "a").await;
    assert!(
        find_node(&tree, "handle-a-se").is_some(),
        "{:?}",
        handle_ids(&tree)
    );
    let (_, zoom) = camera_of_a(&tree);
    let from = leaf_centre(&tree, "handle-a-se");
    let args = json!({
        "from": at(from),
        "to": at((from.0 + 60.0, from.1 + 10.0)),
        "modifiers": ["shift"],
    });
    pilot.ok("drag", args).await;
    let diff = changed(&original, &save(&pilot, &path).await);
    assert_eq!(diff.len(), 1, "{diff:?}");
    let size = numbers(&diff[0].1, "size");
    let (w, h) = (size[0], size[1]);
    assert!((w - 2.0 * h).abs() <= 1.0, "2:1 kept: {w} x {h}");
    // Unshifted, h would be near 100 + 10 / zoom; the ratio pulls it to 100 + 30 / zoom.
    assert!(
        h >= 100.0 + 20.0 / zoom,
        "the larger scale wins: {w} x {h} at zoom {zoom}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn dragging_a_line_end_changes_only_its_points_line() {
    let original = write(&resize_board()).unwrap();
    let (pilot, _dir, path) = open(&original).await;
    let tree = select(&pilot, "a").await;
    assert!(
        find_node(&tree, "handle-a-nw").is_some(),
        "{:?}",
        handle_ids(&tree)
    );
    let (origin, zoom) = camera_of_a(&tree);
    // The line's geometric midpoint, world (100, 300), selects it.
    let tree = click(&pilot, (origin.0 + 100.0 * zoom, origin.1 + 300.0 * zoom)).await;
    assert!(
        find_node(&tree, "handle-l-end").is_some(),
        "a selected line shows its end handles: {:?}",
        handle_ids(&tree)
    );
    let from = leaf_centre(&tree, "handle-l-end");
    pilot
        .ok(
            "drag",
            json!({"from": at(from), "to": at((from.0, from.1 + 40.0))}),
        )
        .await;
    let diff = changed(&original, &save(&pilot, &path).await);
    assert_eq!(diff.len(), 1, "{diff:?}");
    assert_eq!(diff[0].0, "    points 0 0 200 0");
    let p = numbers(&diff[0].1, "points");
    assert_eq!(p[..3], [0.0, 0.0, 200.0], "{}", diff[0].1);
    assert!(
        (p[3] - 40.0 / zoom).abs() <= 1.0,
        "{} at zoom {zoom}",
        diff[0].1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_board_shows_no_handles() {
    let text = write(&resize_board()).unwrap();
    // The same click on a writable board shows handles, so their absence below means read-only.
    let (pilot, _dir, _path) = open(&text).await;
    let writable = select(&pilot, "a").await;
    assert!(
        !handle_ids(&writable).is_empty(),
        "a writable board shows handles"
    );
    drop(pilot);
    let (pilot, _dir, _path) = open(&common::newer_board(&text)).await;
    let read_only = select(&pilot, "a").await;
    assert_eq!(handle_ids(&read_only), Vec::<String>::new());
    // A drag from where the SE handle would sit, the outline gap past the shape's corner,
    // leaves the shape as it was.
    let before = rect(node(&read_only, "shape-a"));
    let from = (before.0 + before.2 + 4.0, before.1 + before.3 + 4.0);
    let to = (from.0 + 60.0, from.1 + 40.0);
    pilot
        .ok("drag", json!({"from": at(from), "to": at(to)}))
        .await;
    let after = rect(node(&pilot.ok("tree", json!({})).await, "shape-a"));
    assert_eq!(after, before, "a read-only board does not resize");
}

#[tokio::test(flavor = "multi_thread")]
async fn escape_mid_resize_leaves_the_board_unchanged() {
    let original = write(&resize_board()).unwrap();
    let (pilot, _dir, path) = open(&original).await;
    let bytes = std::fs::read(&path).unwrap();
    let tree = select(&pilot, "a").await;
    assert!(
        find_node(&tree, "handle-a-se").is_some(),
        "{:?}",
        handle_ids(&tree)
    );
    let from = leaf_centre(&tree, "handle-a-se");
    let to = (from.0 + 60.0, from.1 + 40.0);
    // The button stays down after the reply, so the draft is live while Escape arrives.
    let held = pilot
        .ok(
            "drag",
            json!({"from": at(from), "to": at(to), "hold": true}),
        )
        .await;
    assert_eq!(held["held"], json!(true), "{held}");
    let live = leaf_centre(&pilot.ok("tree", json!({})).await, "handle-a-se");
    assert!(
        (live.0 - to.0).abs() < 2.0 && (live.1 - to.1).abs() < 2.0,
        "the held draft follows the pointer: {from:?} -> {live:?}"
    );
    pilot.ok("key", json!({"keys": "escape"})).await;
    // Releasing where the pointer already is must not revive the cancelled gesture.
    pilot.ok("drag", json!({})).await;
    // Escape ends the gesture but keeps the selection, so the handle is back at its corner.
    let back = leaf_centre(&pilot.ok("tree", json!({})).await, "handle-a-se");
    assert!(
        (back.0 - from.0).abs() < 2.0 && (back.1 - from.1).abs() < 2.0,
        "the handle returns: {from:?} -> {back:?}"
    );
    save(&pilot, &path).await;
    assert_eq!(
        std::fs::read(&path).unwrap(),
        bytes,
        "Escape leaves the file byte for byte as it was"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_move_carries_every_handle_with_the_box() {
    let (pilot, _dir, _path) = open(&write(&resize_board()).unwrap()).await;
    let tree = select(&pilot, "a").await;
    let ids = handle_ids(&tree);
    assert_eq!(ids.len(), 8, "a selected box shows eight handles: {ids:?}");
    let from = leaf_centre(&tree, "shape-a");
    let to = (from.0 + 60.0, from.1 + 40.0);
    let held = pilot
        .ok(
            "drag",
            json!({"from": at(from), "to": at(to), "hold": true}),
        )
        .await;
    assert_eq!(held["held"], json!(true), "{held}");
    // Mid-drag, the box has moved, and each handle must have moved by as much.
    let live = pilot.ok("tree", json!({})).await;
    let moved = leaf_centre(&live, "shape-a");
    let by = (moved.0 - from.0, moved.1 - from.1);
    assert!(
        (by.0 - 60.0).abs() < 2.0 && (by.1 - 40.0).abs() < 2.0,
        "the box follows the pointer: {by:?}"
    );
    for id in &ids {
        let (was, now) = (leaf_centre(&tree, id), leaf_centre(&live, id));
        assert!(
            (now.0 - was.0 - by.0).abs() < 1.0 && (now.1 - was.1 - by.1).abs() < 1.0,
            "{id} moves with the box: {was:?} -> {now:?}, box by {by:?}"
        );
    }
    pilot.ok("drag", json!({})).await;
}

/// A labelled, cross-hatched box and an arrow bound to it, held mid-resize and then let go. The
/// arrow lies under the box and touches nothing else, so both frames paint in the same order.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_resize_shows_what_its_release_shows() {
    let mut a = filled("a", "a2", 0);
    if let Kind::Rect(b) = &mut a.kind {
        b.label = Some("Orders".to_owned());
        b.fill = Fill::Colour {
            colour: Colour::rgb(0xa5, 0xd8, 0xff),
            style: FillStyle::CrossHatch,
        };
    }
    let from = ArrowEnd::Bound {
        target: ElementId::new("a").unwrap(),
        anchor: Anchor::new(10_000, 5_000),
    };
    let mut arrow = Arrow::new(from, ArrowEnd::Free(Point::new(700, 300)));
    arrow.label = Some("places".to_owned());
    let b = Element::new(
        ElementId::new("b").unwrap(),
        Seed::new(2).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Arrow(arrow),
    );
    let mut board = Board::new();
    board.insert(a).unwrap();
    board.insert(b).unwrap();
    let (pilot, dir, _path) = open(&write(&board).unwrap()).await;
    let shot = |name: &str| dir.path().join(name);
    let tree = pilot.ok("tree", json!({})).await;
    // Off the middle, where the label is.
    let leaf = rect(node(&tree, "shape-a"));
    let tree = click(&pilot, (leaf.0 + leaf.2 / 5.0, leaf.1 + leaf.3 / 5.0)).await;
    let from = leaf_centre(&tree, "handle-a-se");
    let to = (from.0 + 60.0, from.1 + 80.0);
    let hold = json!({"from": at(from), "to": at(to), "hold": true});
    pilot.ok("drag", hold).await;
    // Only what the board holds has a leaf, so a tool that drags reads the shape once it is let go.
    let tree = pilot.ok("tree", json!({})).await;
    assert!(find_node(&tree, "shape-a").is_none(), "{tree}");
    let held = shot("held.png");
    pilot.ok("screenshot", json!({"save_to": held})).await;
    pilot.ok("drag", json!({})).await;
    let after = shot("released.png");
    pilot.ok("screenshot", json!({"save_to": after})).await;
    if let Ok(keep) = std::env::var("RESIZE_SHOTS") {
        for name in ["held.png", "released.png"] {
            std::fs::copy(shot(name), std::path::Path::new(&keep).join(name)).unwrap();
        }
    }
    // The title bar above the canvas marks the board as changed.
    let (held, after) = (decode(&held), decode(&after));
    let top = rect(node(&tree, "board")).1 as usize;
    let rows = |shot: &common::Shot| -> Vec<Vec<u8>> {
        shot.data
            .chunks(shot.line)
            .skip(top)
            .map(<[u8]>::to_vec)
            .collect()
    };
    let (held, after) = (rows(&held), rows(&after));
    assert_eq!(held.len(), after.len());
    let apart = held.iter().zip(&after).filter(|(a, b)| a != b).count();
    assert_eq!(apart, 0, "rows of the canvas that differ");
}
