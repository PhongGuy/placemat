//! Editing a board through the window: select, move, delete, undo and save, read back from disk.

mod common;

use common::{Pilot, launch_with, leaves, rect, segment};
use placemat_core::board::{
    Anchor, Arrow, ArrowEnd, Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind,
    Point, Seed, Size, ZKey, write,
};
use serde_json::{Value, json};

type Bx = (f64, f64, f64, f64);

fn id(s: &str) -> ElementId {
    ElementId::new(s).unwrap()
}

fn filled(i: &str, z: &str, x: i32, y: i32) -> Element {
    let mut b = Boxed::new(Point::new(x, y), Size::new(200, 100));
    b.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Solid,
    };
    Element::new(
        id(i),
        Seed::new(1).unwrap(),
        ZKey::new(z).unwrap(),
        Kind::Rect(b),
    )
}

/// a and b overlap at a corner with neither centre covered; arrow x runs from b's right side
/// to c's left side and crosses no centre, so pilot presses every leaf at its centre.
pub fn edit_board() -> Board {
    let mut board = Board::new();
    board.insert(filled("a", "a1", 0, 0)).unwrap();
    board.insert(filled("b", "a2", 150, 50)).unwrap();
    board.insert(filled("c", "a3", 600, 0)).unwrap();
    let end = |t: &str, ax| ArrowEnd::Bound {
        target: id(t),
        anchor: Anchor::new(ax, 5_000),
    };
    let x = Arrow::new(end("b", 10_000), end("c", 0));
    let arrow = Element::new(
        id("x"),
        Seed::new(2).unwrap(),
        ZKey::new("a4").unwrap(),
        Kind::Arrow(x),
    );
    board.insert(arrow).unwrap();
    board
}

/// Every shape leaf: its segment, bounds and whether it is selected.
fn shapes(tree: &Value) -> Vec<(String, Bx, bool)> {
    leaves(tree)
        .into_iter()
        .map(|n| {
            (
                segment(n).to_owned(),
                rect(n),
                n["selected"].as_bool().unwrap_or(false),
            )
        })
        .collect()
}

fn find(list: &[(String, Bx, bool)], leaf: &str) -> Option<Bx> {
    list.iter().find(|(i, _, _)| i == leaf).map(|(_, b, _)| *b)
}

fn selected(list: &[(String, Bx, bool)]) -> Vec<&str> {
    list.iter()
        .filter(|(_, _, s)| *s)
        .map(|(i, _, _)| i.as_str())
        .collect()
}

fn centre(b: Bx) -> Value {
    json!({"x": b.0 + b.2 / 2.0, "y": b.1 + b.3 / 2.0})
}

async fn now(pilot: &Pilot) -> Vec<(String, Bx, bool)> {
    shapes(&pilot.ok("tree", json!({})).await)
}

#[tokio::test(flavor = "multi_thread")]
async fn select_move_delete_undo_and_save_change_exactly_one_line() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("edit.board");
    let original = write(&edit_board()).unwrap();
    std::fs::write(&path, &original).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    let start = shapes(
        &pilot
            .ok("tree", json!({"wait_for": {"id": ["board"]}}))
            .await,
    );
    assert!(selected(&start).is_empty());
    let a = find(&start, "shape-a").unwrap();

    pilot.ok("click", json!({"target": centre(a)})).await;
    assert_eq!(selected(&now(&pilot).await), ["shape-a"]);

    let from = centre(a);
    let to = json!({"x": from["x"].as_f64().unwrap() + 60.0, "y": from["y"]});
    pilot.ok("drag", json!({"from": from, "to": to})).await;
    let moved = now(&pilot).await;
    let a2 = find(&moved, "shape-a").unwrap();
    assert!((a2.0 - a.0 - 60.0).abs() < 2.0, "{a:?} -> {a2:?}");
    assert!((a2.1 - a.1).abs() < 0.5, "{a:?} -> {a2:?}");

    let b = find(&moved, "shape-b").unwrap();
    pilot.ok("click", json!({"target": centre(b)})).await;
    assert_eq!(selected(&now(&pilot).await), ["shape-b"]);
    pilot.ok("key", json!({"keys": "delete"})).await;
    let gone = now(&pilot).await;
    assert!(find(&gone, "shape-b").is_none());
    assert!(
        find(&gone, "shape-x").is_some(),
        "the arrow stays, its end freed"
    );

    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    let back = now(&pilot).await;
    assert!(find(&back, "shape-b").is_some());
    assert_eq!(selected(&back), ["shape-b"]);

    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let saved = std::fs::read_to_string(&path).unwrap();
    assert_eq!(original.lines().count(), saved.lines().count());
    let changed: Vec<(&str, &str)> = original
        .lines()
        .zip(saved.lines())
        .filter(|(o, n)| o != n)
        .collect();
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert_eq!(changed[0].0, "    at 0 0");
    // The leaf spans a's 200 world units plus its stroke, so this zoom is close, not exact.
    let zoom = a.2 / 200.0;
    let dx: i32 = changed[0]
        .1
        .strip_prefix("    at ")
        .and_then(|r| r.strip_suffix(" 0"))
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        (f64::from(dx) - 60.0 / zoom).abs() <= 3.0,
        "{} at zoom {zoom}",
        changed[0].1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn escape_clears_the_selection_and_redo_replays_a_delete() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("edit.board");
    std::fs::write(&path, write(&edit_board()).unwrap()).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    let start = shapes(
        &pilot
            .ok("tree", json!({"wait_for": {"id": ["board"]}}))
            .await,
    );
    let c = find(&start, "shape-c").unwrap();
    pilot.ok("click", json!({"target": centre(c)})).await;
    pilot.ok("key", json!({"keys": "escape"})).await;
    assert!(selected(&now(&pilot).await).is_empty());
    pilot.ok("click", json!({"target": centre(c)})).await;
    pilot.ok("key", json!({"keys": "backspace"})).await;
    assert!(find(&now(&pilot).await, "shape-c").is_none());
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    assert!(find(&now(&pilot).await, "shape-c").is_some());
    pilot.ok("key", json!({"keys": "ctrl-shift-z"})).await;
    assert!(find(&now(&pilot).await, "shape-c").is_none());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_save_that_cannot_write_shows_why_and_keeps_the_file() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("edit.board");
    let original = write(&edit_board()).unwrap();
    std::fs::write(&path, &original).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    let start = shapes(
        &pilot
            .ok("tree", json!({"wait_for": {"id": ["board"]}}))
            .await,
    );
    let a = find(&start, "shape-a").unwrap();
    let from = centre(a);
    pilot.ok("click", json!({"target": from.clone()})).await;
    let to = json!({"x": from["x"].as_f64().unwrap() + 40.0, "y": from["y"]});
    pilot.ok("drag", json!({"from": from, "to": to})).await;

    let restore = common::read_only_dir(dir.path());
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-save-error"]}}))
        .await;
    drop(restore);
    assert!(common::find_node(&tree, "board-save-error").is_some());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 1, "no temp file left: {names:?}");

    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let saved = pilot.ok("tree", json!({})).await;
    assert!(
        common::find_node(&saved, "board-save-error").is_none(),
        "a good save clears it"
    );
    assert_ne!(std::fs::read_to_string(&path).unwrap(), original);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_dismiss_button_hides_a_failed_save_and_leaves_the_file() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("edit.board");
    let original = write(&edit_board()).unwrap();
    std::fs::write(&path, &original).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    let start = shapes(
        &pilot
            .ok("tree", json!({"wait_for": {"id": ["board"]}}))
            .await,
    );
    let from = centre(find(&start, "shape-a").unwrap());
    pilot.ok("click", json!({"target": from.clone()})).await;
    let to = json!({"x": from["x"].as_f64().unwrap() + 40.0, "y": from["y"]});
    pilot.ok("drag", json!({"from": from, "to": to})).await;

    let _restore = common::read_only_dir(dir.path());
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board-save-error"]}}))
        .await;

    pilot
        .ok(
            "click",
            json!({"target": {"id": ["board-save-error-dismiss"]}}),
        )
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(
        common::find_node(&tree, "board-save-error").is_none(),
        "dismiss hides it"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}

#[tokio::test(flavor = "multi_thread")]
async fn escape_mid_drag_puts_the_box_back_and_records_nothing() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("edit.board");
    let original = write(&edit_board()).unwrap();
    std::fs::write(&path, &original).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    let start = shapes(
        &pilot
            .ok("tree", json!({"wait_for": {"id": ["board"]}}))
            .await,
    );
    let a = find(&start, "shape-a").unwrap();
    let from = centre(a);
    pilot.ok("click", json!({"target": from.clone()})).await;
    let to = json!({"x": from["x"].as_f64().unwrap() + 60.0, "y": from["y"]});
    let held = pilot
        .ok("drag", json!({"from": from, "to": to, "hold": true}))
        .await;
    assert_eq!(held["held"], json!(true), "{held}");
    let dragged = find(&now(&pilot).await, "shape-a").unwrap();
    assert!(
        (dragged.0 - a.0 - 60.0).abs() < 2.0,
        "the preview follows: {dragged:?}"
    );

    pilot.ok("key", json!({"keys": "escape"})).await;
    pilot.ok("drag", json!({})).await;
    let after = now(&pilot).await;
    assert_eq!(
        find(&after, "shape-a"),
        Some(a),
        "the box is back where it started"
    );
    let tree = pilot.ok("tree", json!({})).await;
    let title = common::node(&tree, "window-title")["name"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(title, "edit.board - Placemat", "no unsaved edit in history");
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    assert_eq!(
        find(&now(&pilot).await, "shape-a"),
        Some(a),
        "undo has nothing to take back"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        original,
        "nothing saved"
    );
}
