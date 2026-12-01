//! Drawing through the window: the toolbar, tool keys, one shape of each kind, Shift, undo.

mod common;

use std::path::PathBuf;

use common::{Pilot, area, decode, launch_args, launch_with, leaves, near, node, rect, segment};
use placemat_core::board::{
    Board, Boxed, Element, ElementId, Kind, Point, Seed, Size, ZKey, read_file, write,
};
use serde_json::{Value, json};
use tempfile::TempDir;

type Bx = (f64, f64, f64, f64);

const TOOL_IDS: [&str; 6] = [
    "tool-select",
    "tool-rect",
    "tool-diamond",
    "tool-ellipse",
    "tool-arrow",
    "tool-line",
];

/// Writes `text` as a board file, launches headless on it and waits for the toolbar.
async fn open_text(text: &str) -> (Pilot, TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("create.board");
    std::fs::write(&path, text).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["toolbar"]}}))
        .await;
    (pilot, dir, path)
}

async fn open(board: &Board) -> (Pilot, TempDir, PathBuf) {
    open_text(&write(board).unwrap()).await
}

/// Clicks empty canvas well below the toolbar so the board has focus for keys.
async fn focus(pilot: &Pilot) {
    let b = canvas(pilot).await;
    pilot
        .ok(
            "click",
            json!({"target": {"x": b.0 + 10.0, "y": b.1 + b.3 - 10.0}}),
        )
        .await;
}

async fn canvas(pilot: &Pilot) -> Bx {
    rect(node(&pilot.ok("tree", json!({})).await, "board"))
}

/// The one checked tool toggle.
async fn checked(pilot: &Pilot) -> String {
    let tree = pilot.ok("tree", json!({})).await;
    let on: Vec<&str> = TOOL_IDS
        .into_iter()
        .filter(|id| node(&tree, id)["checked"].as_bool() == Some(true))
        .collect();
    assert_eq!(on.len(), 1, "exactly one tool is active: {on:?}");
    on[0].to_owned()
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

async fn now(pilot: &Pilot) -> Vec<(String, Bx, bool)> {
    shapes(&pilot.ok("tree", json!({})).await)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_toolbar_shows_the_active_tool_and_names_its_keys() {
    let (pilot, _dir, _path) = open(&Board::new()).await;
    let tree = pilot.ok("tree", json!({})).await;
    for (id, keys) in TOOL_IDS.into_iter().zip([
        "(V or 1)", "(R or 2)", "(D or 3)", "(O or 4)", "(A or 5)", "(L or 6)",
    ]) {
        let n = node(&tree, id);
        assert!(
            n["name"].as_str().unwrap_or("").ends_with(keys),
            "{id}: {n}"
        );
    }
    assert_eq!(checked(&pilot).await, "tool-select");

    focus(&pilot).await;
    pilot.ok("key", json!({"keys": "r"})).await;
    assert_eq!(checked(&pilot).await, "tool-rect");
    pilot
        .ok("click", json!({"target": {"id": ["tool-ellipse"]}}))
        .await;
    assert_eq!(checked(&pilot).await, "tool-ellipse");
    assert!(
        now(&pilot).await.is_empty(),
        "a toolbar click draws nothing"
    );
    pilot.ok("key", json!({"keys": "6"})).await;
    assert_eq!(
        checked(&pilot).await,
        "tool-line",
        "keys still work after a toolbar click"
    );
    pilot.ok("key", json!({"keys": "escape"})).await;
    assert_eq!(checked(&pilot).await, "tool-select");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_board_disables_the_creation_tools() {
    let text = write(&Board::new())
        .unwrap()
        .replacen("version=0", "version=1", 1);
    let (pilot, _dir, _path) = open_text(&text).await;
    let tree = pilot.ok("tree", json!({})).await;
    assert_ne!(node(&tree, "tool-select")["disabled"].as_bool(), Some(true));
    for id in &TOOL_IDS[1..] {
        assert_eq!(node(&tree, id)["disabled"].as_bool(), Some(true), "{id}");
    }
}

fn selected(list: &[(String, Bx, bool)]) -> Vec<&str> {
    list.iter()
        .filter(|(_, _, s)| *s)
        .map(|(i, _, _)| i.as_str())
        .collect()
}

/// Drags from `from` to `to` (Shift held when asked) and returns the one new leaf, after
/// checking it alone is selected and the select tool is active again.
async fn draw(pilot: &Pilot, from: (f64, f64), to: (f64, f64), shift: bool) -> (String, Bx) {
    let before = now(pilot).await;
    let mut args = json!({"from": {"x": from.0, "y": from.1}, "to": {"x": to.0, "y": to.1}});
    if shift {
        args["modifiers"] = json!(["shift"]);
    }
    pilot.ok("drag", args).await;
    let after = now(pilot).await;
    let fresh: Vec<&(String, Bx, bool)> = after
        .iter()
        .filter(|(i, _, _)| !before.iter().any(|(j, _, _)| j == i))
        .collect();
    assert_eq!(fresh.len(), 1, "one new shape: {after:?}");
    assert_eq!(
        selected(&after),
        [fresh[0].0.as_str()],
        "only the new shape is selected"
    );
    assert_eq!(
        checked(pilot).await,
        "tool-select",
        "the tool returns to select"
    );
    (fresh[0].0.clone(), fresh[0].1)
}

#[tokio::test(flavor = "multi_thread")]
async fn one_shape_of_each_kind_by_letter_digit_and_toolbar() {
    let (pilot, _dir, _path) = open(&Board::new()).await;
    focus(&pilot).await;
    let area = canvas(&pilot).await;
    let picks: [(&str, Value); 5] = [
        ("key", json!({"keys": "r"})),
        ("key", json!({"keys": "3"})),
        ("click", json!({"target": {"id": ["tool-ellipse"]}})),
        ("key", json!({"keys": "a"})),
        ("key", json!({"keys": "6"})),
    ];
    let mut made = Vec::new();
    for (i, (tool, args)) in picks.into_iter().enumerate() {
        pilot.ok(tool, args).await;
        let x = area.0 + area.2 * (0.1 + 0.16 * i as f64);
        let y = area.1 + area.3 * 0.6;
        let (leaf, _) = draw(&pilot, (x, y), (x + 60.0, y + 50.0), false).await;
        assert!(!made.contains(&leaf), "{leaf} drawn twice");
        made.push(leaf);
    }
    assert_eq!(now(&pilot).await.len(), 5);

    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    assert_eq!(now(&pilot).await.len(), 4, "undo takes back the last shape");
}

#[tokio::test(flavor = "multi_thread")]
async fn shift_draws_a_square() {
    let (pilot, _dir, path) = open(&Board::new()).await;
    focus(&pilot).await;
    let area = canvas(&pilot).await;
    pilot.ok("key", json!({"keys": "r"})).await;
    let from = (area.0 + area.2 * 0.3, area.1 + area.3 * 0.5);
    let (leaf, _) = draw(&pilot, from, (from.0 + 120.0, from.1 + 40.0), true).await;
    // The leaf's bounds include the rough stroke's seeded wobble; the model holds the size.
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let saved = read_file(&path).unwrap().board;
    let id = leaf.strip_prefix("shape-").unwrap();
    let drawn = saved.elements().find(|e| e.id.as_str() == id).unwrap();
    let Kind::Rect(b) = &drawn.kind else {
        panic!("not a rectangle: {drawn:?}")
    };
    assert_eq!(b.size.w, b.size.h, "square model, got {:?}", b.size);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drawn_shape_is_saved_to_the_file() {
    let (pilot, _dir, path) = open(&Board::new()).await;
    focus(&pilot).await;
    let area = canvas(&pilot).await;
    pilot.ok("key", json!({"keys": "o"})).await;
    let from = (area.0 + area.2 * 0.3, area.1 + area.3 * 0.5);
    draw(&pilot, from, (from.0 + 80.0, from.1 + 60.0), false).await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("ellipse \""), "{saved}");
    assert!(saved.contains("z \"a1\""), "{saved}");
}

/// One small box holding the highest paint key there is, so no new key fits after it.
fn full_board() -> Board {
    let mut board = Board::new();
    let e = Element::new(
        ElementId::new("top").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new(&"z".repeat(64)).unwrap(),
        Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(100, 100))),
    );
    board.insert(e).unwrap();
    board
}

#[tokio::test(flavor = "multi_thread")]
async fn a_board_with_no_room_says_why_and_the_banner_dismisses() {
    let (pilot, _dir, _path) = open(&full_board()).await;
    focus(&pilot).await;
    let area = canvas(&pilot).await;
    pilot.ok("key", json!({"keys": "r"})).await;
    let from = (area.0 + area.2 * 0.2, area.1 + area.3 * 0.8);
    pilot
        .ok(
            "drag",
            json!({"from": {"x": from.0, "y": from.1}, "to": {"x": from.0 + 60.0, "y": from.1 - 40.0}}),
        )
        .await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-edit-error"]}}))
        .await;
    assert_eq!(shapes(&tree).len(), 1, "nothing was added");
    pilot
        .ok(
            "click",
            json!({"target": {"id": ["board-edit-error-dismiss"]}}),
        )
        .await;
    let after = pilot.ok("tree", json!({})).await;
    assert!(common::find_node(&after, "board-edit-error").is_none());
}

/// With no click on the canvas first, `r` picks the rectangle and a drag draws one.
async fn keys_reach_the_board(pilot: &Pilot) {
    assert_eq!(checked(pilot).await, "tool-select");
    pilot.ok("key", json!({"keys": "r"})).await;
    assert_eq!(
        checked(pilot).await,
        "tool-rect",
        "the shown board has focus"
    );
    draw(pilot, (150.0, 200.0), (350.0, 320.0), false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_reach_a_new_board_before_any_click() {
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_args("headless")).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["new-board"]}}))
        .await;
    pilot
        .ok("click", json!({"target": {"id": ["new-board"]}}))
        .await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["toolbar"]}}))
        .await;
    keys_reach_the_board(&pilot).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_reach_a_board_opened_from_the_command_line() {
    let (pilot, _dir, _path) = open(&Board::new()).await;
    keys_reach_the_board(&pilot).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_reach_the_new_board_that_replaced_a_dirty_one() {
    let (pilot, _dir, _path) = open(&Board::new()).await;
    focus(&pilot).await;
    pilot.ok("key", json!({"keys": "r"})).await;
    draw(&pilot, (150.0, 200.0), (350.0, 320.0), false).await;
    pilot.ok("key", json!({"keys": "ctrl-n"})).await;
    pilot.ok("dialog", json!({"button": "Don't Save"})).await;
    let mut left = now(&pilot).await;
    for _ in 0..40 {
        if left.is_empty() {
            break;
        }
        pilot.ok("wait", json!({"ms": 250})).await;
        left = now(&pilot).await;
    }
    assert!(
        left.is_empty(),
        "the new board replaced the drawn one: {left:?}"
    );
    keys_reach_the_board(&pilot).await;
}

/// Opens an empty board headless in `appearance` and checks the checked toggle is filled
/// with `fill`, the theme's primary background, and an unchecked one is not.
async fn the_active_tool_is_filled(appearance: &str, fill: [u8; 3]) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("fill.board");
    std::fs::write(&path, write(&Board::new()).unwrap()).unwrap();
    let pilot = Pilot::start().await;
    let mut launch = launch_with("headless", &[&path]);
    launch["appearance"] = json!(appearance);
    pilot.ok("launch", launch).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["toolbar"]}}))
        .await;
    let shot_path = dir.path().join(format!("toolbar-{appearance}.png"));
    pilot.ok("screenshot", json!({"save_to": shot_path})).await;
    let shot = decode(&shot_path);
    let on = rect(node(&tree, "tool-select"));
    let off = rect(node(&tree, "tool-rect"));
    let filled = near(&shot, on, fill, 4);
    assert!(
        filled * 2 > area(&shot, on),
        "{appearance}: the checked toggle is mostly {fill:?}: {filled} of {}",
        area(&shot, on)
    );
    assert_eq!(
        near(&shot, off, fill, 4),
        0,
        "{appearance}: an unchecked toggle is not filled"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_active_tool_is_filled_in_light_and_dark() {
    the_active_tool_is_filled("light", [0x06, 0x6b, 0x4d]).await;
    the_active_tool_is_filled("dark", [0x20, 0xc9, 0x97]).await;
}
