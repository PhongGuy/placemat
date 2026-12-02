//! Drawing through the window: the toolbar, tool keys, one shape of each kind, Shift, undo.

mod common;

use std::path::{Path, PathBuf};

use common::{Pilot, area, decode, launch_args, launch_with, leaves, near, node, rect, segment};
use placemat_core::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, LIMITS, Point, Seed, Size,
    ZKey, read_file, write,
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
/// It is solid so a press on its middle grabs it.
fn full_board() -> Board {
    let mut board = Board::new();
    let mut b = Boxed::new(Point::new(0, 0), Size::new(100, 100));
    b.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Solid,
    };
    let e = Element::new(
        ElementId::new("top").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new(&"z".repeat(64)).unwrap(),
        Kind::Rect(b),
    );
    board.insert(e).unwrap();
    board
}

const ORDER: &str = "There is no room to stack another shape on top";

/// Picks the rect tool and drags on the canvas; on a full board this raises the banner.
async fn refuse(pilot: &Pilot, area: Bx) -> Value {
    pilot.ok("key", json!({"keys": "r"})).await;
    let from = (area.0 + area.2 * 0.2, area.1 + area.3 * 0.8);
    pilot
        .ok(
            "drag",
            json!({"from": {"x": from.0, "y": from.1}, "to": {"x": from.0 + 60.0, "y": from.1 - 40.0}}),
        )
        .await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board-edit-error"]}}))
        .await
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
    assert_eq!(node(&tree, "board-edit-error")["name"], ORDER);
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

fn shape_top(list: Vec<(String, Bx, bool)>) -> Bx {
    list.into_iter().find(|s| s.0 == "shape-top").unwrap().1
}

/// Saves with Ctrl+S, waits for the file to differ from `before`, and returns the new text
/// with the left edge of the box `top` in board units.
async fn save_top_x(pilot: &Pilot, path: &Path, before: &str) -> (String, i32) {
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    for _ in 0..40 {
        let text = std::fs::read_to_string(path).unwrap();
        if text != before {
            let board = read_file(path).unwrap().board;
            let top = board.elements().find(|e| e.id.as_str() == "top").unwrap();
            let Kind::Rect(b) = &top.kind else {
                panic!("not a rectangle: {top:?}")
            };
            return (text, b.at.x);
        }
        pilot.ok("wait", json!({"ms": 250})).await;
    }
    panic!("the save never changed the file");
}

#[tokio::test(flavor = "multi_thread")]
async fn undo_and_redo_clear_the_refusal_banner() {
    let (pilot, _dir, path) = open(&full_board()).await;
    focus(&pilot).await;
    let area = canvas(&pilot).await;
    let top = shape_top(now(&pilot).await);
    let c = (top.0 + top.2 / 2.0, top.1 + top.3 / 2.0);
    pilot
        .ok("click", json!({"target": {"x": c.0, "y": c.1}}))
        .await;
    pilot
        .ok(
            "drag",
            json!({"from": {"x": c.0, "y": c.1}, "to": {"x": c.0 + 60.0, "y": c.1}}),
        )
        .await;
    let moved = shape_top(now(&pilot).await);
    assert!((moved.0 - top.0 - 60.0).abs() < 2.0, "{top:?} -> {moved:?}");
    // The banner resizes the canvas and the fit follows it, so later positions come from
    // the saved model rather than the screen.
    let opened = std::fs::read_to_string(&path).unwrap();
    let (after_move, moved_x) = save_top_x(&pilot, &path, &opened).await;
    assert!(moved_x > 0, "the move reached the model: {moved_x}");

    let tree = refuse(&pilot, area).await;
    assert_eq!(node(&tree, "board-edit-error")["name"], ORDER);
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    let undone = pilot.ok("tree", json!({})).await;
    assert!(
        common::find_node(&undone, "board-edit-error").is_none(),
        "undo clears the banner"
    );
    let (after_undo, undone_x) = save_top_x(&pilot, &path, &after_move).await;
    assert_eq!(undone_x, 0, "undo took the move back");

    refuse(&pilot, area).await;
    pilot.ok("key", json!({"keys": "ctrl-shift-z"})).await;
    let redone = pilot.ok("tree", json!({})).await;
    assert!(
        common::find_node(&redone, "board-edit-error").is_none(),
        "redo clears the banner"
    );
    let (_, redone_x) = save_top_x(&pilot, &path, &after_undo).await;
    assert_eq!(redone_x, moved_x, "redo moved the box again");
}

/// A board at the element cap: 10 000 small boxes, all on one paint key.
fn crowded_board() -> Board {
    let mut board = Board::new();
    for i in 0..LIMITS.elements {
        let e = Element::new(
            ElementId::new(&format!("e{i}")).unwrap(),
            Seed::new(1).unwrap(),
            ZKey::new("a1").unwrap(),
            Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(100, 100))),
        );
        board.insert(e).unwrap();
    }
    board
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_board_says_it_holds_as_many_shapes_as_it_can() {
    let (pilot, _dir, _path) = open(&crowded_board()).await;
    focus(&pilot).await;
    let area = canvas(&pilot).await;
    let tree = refuse(&pilot, area).await;
    assert_eq!(
        node(&tree, "board-edit-error")["name"],
        "This board holds as many shapes as it can"
    );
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
    draw(pilot, (640.0, 300.0), (840.0, 420.0), false).await;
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
    draw(&pilot, (640.0, 300.0), (840.0, 420.0), false).await;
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

/// The title bar's vertical middle, in window px: a point inside the window but off the canvas.
async fn title_bar_y(pilot: &Pilot) -> f64 {
    let t = rect(node(&pilot.ok("tree", json!({})).await, "window-title"));
    t.1 + t.3 / 2.0
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drawing_released_over_the_title_bar_is_kept_and_the_tools_still_work() {
    let (pilot, _dir, path) = open(&Board::new()).await;
    focus(&pilot).await;
    let area = canvas(&pilot).await;
    let title_y = title_bar_y(&pilot).await;
    assert!(
        area.1 - title_y >= 15.0,
        "the title bar is above the canvas: {title_y} {area:?}"
    );

    // 100 px wide, released over the title bar: the height/width ratio tells the real release
    // point from one frozen at the canvas edge, whatever the zoom.
    pilot.ok("key", json!({"keys": "r"})).await;
    let from = (area.0 + 900.0, area.1 + 200.0);
    let to = (from.0 + 100.0, title_y);
    pilot
        .ok(
            "drag",
            json!({"from": {"x": from.0, "y": from.1}, "to": {"x": to.0, "y": to.1}}),
        )
        .await;
    assert_eq!(
        checked(&pilot).await,
        "tool-select",
        "the release committed the drawing"
    );
    let after = now(&pilot).await;
    assert_eq!(after.len(), 1, "the drawing is kept: {after:?}");

    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let saved = read_file(&path).unwrap().board;
    let id = after[0].0.strip_prefix("shape-").unwrap();
    let drawn = saved.elements().find(|e| e.id.as_str() == id).unwrap();
    let Kind::Rect(b) = &drawn.kind else {
        panic!("not a rectangle: {drawn:?}")
    };
    let ratio = f64::from(b.size.h) / f64::from(b.size.w);
    let want = (from.1 - title_y) / 100.0;
    assert!(
        (ratio - want).abs() < 0.05,
        "h/w {ratio}, want {want}: {:?}",
        b.size
    );

    pilot.ok("key", json!({"keys": "o"})).await;
    assert_eq!(
        checked(&pilot).await,
        "tool-ellipse",
        "a tool key works afterwards"
    );
    draw(
        &pilot,
        (area.0 + 700.0, area.1 + 250.0),
        (area.0 + 820.0, area.1 + 330.0),
        false,
    )
    .await;
}

/// A solid 100x100 box, so a press anywhere on it grabs it.
fn solid(i: &str, z: &str, x: i32, y: i32) -> Element {
    let mut b = Boxed::new(Point::new(x, y), Size::new(100, 100));
    b.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Solid,
    };
    Element::new(
        ElementId::new(i).unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new(z).unwrap(),
        Kind::Rect(b),
    )
}

/// Boxes at two far corners keep the fitted zoom low, so `mid` sits small in the middle.
fn spread_board() -> Board {
    let mut board = Board::new();
    board.insert(solid("nw", "a1", -400, -400)).unwrap();
    board.insert(solid("mid", "a2", 0, 0)).unwrap();
    board.insert(solid("se", "a3", 400, 400)).unwrap();
    board
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pan_and_a_move_released_over_the_title_bar_both_end() {
    let (pilot, _dir, path) = open(&spread_board()).await;
    focus(&pilot).await;
    let area = canvas(&pilot).await;
    let title_y = title_bar_y(&pilot).await;
    let leaf = |list: &[(String, Bx, bool)], id: &str| -> Bx {
        let seg = format!("shape-{id}");
        list.iter()
            .find(|(i, _, _)| *i == seg)
            .map(|(_, r, _)| *r)
            .unwrap()
    };
    let before = now(&pilot).await;
    let (nw, se) = (leaf(&before, "nw"), leaf(&before, "se"));
    // Screen px per board unit, from the 800-unit gap between the corner boxes' centres.
    let zoom = ((se.0 + se.2 / 2.0) - (nw.0 + nw.2 / 2.0)) / 800.0;

    // A middle-button pan from the canvas's left edge (clear of the centred toolbar), released
    // over the title bar, pans the whole way and ends. The low box stays fully in view.
    let grab = (area.0 + 20.0, area.1 + 60.0);
    let dy = grab.1 - title_y;
    pilot
        .ok(
            "drag",
            json!({"from": {"x": grab.0, "y": grab.1}, "to": {"x": grab.0, "y": title_y},
                   "button": "middle"}),
        )
        .await;
    pilot.ok("key", json!({"keys": "r"})).await;
    assert_eq!(
        checked(&pilot).await,
        "tool-rect",
        "a tool key works after the pan"
    );
    pilot.ok("key", json!({"keys": "escape"})).await;
    let panned = now(&pilot).await;
    let se2 = leaf(&panned, "se");
    assert!(
        (se2.1 - (se.1 - dy)).abs() < 3.0,
        "se {se:?} -> {se2:?}, pan {dy}"
    );

    // Select `mid`, then drag it by its middle up over the title bar: it lands at the release.
    let m = leaf(&panned, "mid");
    let grip = (m.0 + m.2 / 2.0, m.1 + m.3 / 2.0);
    pilot
        .ok("click", json!({"target": {"x": grip.0, "y": grip.1}}))
        .await;
    pilot
        .ok(
            "drag",
            json!({"from": {"x": grip.0, "y": grip.1}, "to": {"x": grip.0, "y": title_y}}),
        )
        .await;
    pilot.ok("key", json!({"keys": "o"})).await;
    assert_eq!(
        checked(&pilot).await,
        "tool-ellipse",
        "a tool key works after the move"
    );
    pilot.ok("key", json!({"keys": "escape"})).await;

    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let saved = read_file(&path).unwrap().board;
    let moved = saved.elements().find(|e| e.id.as_str() == "mid").unwrap();
    let Kind::Rect(b) = &moved.kind else {
        panic!("not a rectangle: {moved:?}")
    };
    let want = -(grip.1 - title_y) / zoom;
    assert!(
        (f64::from(b.at.y) - want).abs() <= 6.0,
        "mid saved at y {}, want {want} (zoom {zoom})",
        b.at.y
    );
}
