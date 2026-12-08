//! Copy, cut, paste and duplicate through the window, with the in-memory headless clipboard.

mod common;

use common::{Pilot, find_node, launch_with, leaves, node, rect, segment};
use placemat_core::board::{
    Anchor, Arrow, ArrowEnd, Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind,
    Point, Seed, Size, VERSION, ZKey, write,
};
use serde_json::{Value, json};

type Bx = (f64, f64, f64, f64);

const NOT_SHAPES: &str = "The clipboard holds no Placemat shapes";
const READ_ONLY: &str =
    "This board was made by a newer Placemat, so shapes cannot be copied or pasted here";

fn id(s: &str) -> ElementId {
    ElementId::new(s).unwrap()
}

/// A filled rect, so a click at its centre hits it.
fn boxed(i: &str, z: &str, x: i32, y: i32) -> Element {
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

/// Rects a and b apart, arrow x bound from a to b.
fn board() -> Board {
    let mut b = Board::new();
    b.insert(boxed("a", "a1", 0, 0)).unwrap();
    b.insert(boxed("b", "a2", 600, 0)).unwrap();
    let end = |t: &str, ax| ArrowEnd::Bound {
        target: id(t),
        anchor: Anchor::new(ax, 5_000),
    };
    let x = Arrow::new(end("a", 10_000), end("b", 0));
    b.insert(Element::new(
        id("x"),
        Seed::new(2).unwrap(),
        ZKey::new("a3").unwrap(),
        Kind::Arrow(x),
    ))
    .unwrap();
    b
}

/// Every shape leaf as (segment, bounds, selected).
async fn shapes(pilot: &Pilot) -> Vec<(String, Bx, bool)> {
    leaves(&pilot.ok("tree", json!({})).await)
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

fn centre(b: Bx) -> Value {
    json!({"x": b.0 + b.2 / 2.0, "y": b.1 + b.3 / 2.0})
}

async fn opened() -> (Pilot, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("clip.board");
    std::fs::write(&path, write(&board()).unwrap()).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    (pilot, dir)
}

async fn select(pilot: &Pilot, leaf: &str) -> Bx {
    let b = shapes(pilot)
        .await
        .into_iter()
        .find(|(s, _, _)| s == leaf)
        .unwrap()
        .1;
    pilot.ok("click", json!({"target": centre(b)})).await;
    b
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copied_shape_pastes_into_a_new_board_with_a_fresh_id() {
    let (pilot, _dir) = opened().await;
    select(&pilot, "shape-a").await;
    pilot.ok("key", json!({"keys": "ctrl-c"})).await;
    let clip = pilot.ok("clipboard", json!({})).await;
    let text = clip["text"].as_str().unwrap();
    assert!(
        text.starts_with(&format!("placemat-board version={VERSION}\n")),
        "{text}"
    );
    assert!(text.contains("rect \"a\""), "{text}");

    pilot.ok("key", json!({"keys": "ctrl-n"})).await;
    assert!(shapes(&pilot).await.is_empty(), "the new board is empty");
    pilot.ok("key", json!({"keys": "ctrl-v"})).await;
    let once = shapes(&pilot).await;
    assert_eq!(once.len(), 1, "{once:?}");
    assert_ne!(once[0].0, "shape-a", "the paste drew a fresh id");
    assert!(once[0].2, "the pasted shape is selected");

    pilot.ok("key", json!({"keys": "ctrl-v"})).await;
    assert_eq!(shapes(&pilot).await.len(), 2, "a second paste adds another");
}

#[tokio::test(flavor = "multi_thread")]
async fn garbage_on_the_clipboard_pastes_nothing_and_says_so() {
    let (pilot, _dir) = opened().await;
    select(&pilot, "shape-a").await;
    pilot.ok("clipboard", json!({"set": "not a board"})).await;
    pilot.ok("key", json!({"keys": "ctrl-v"})).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-edit-error"]}}))
        .await;
    assert_eq!(node(&tree, "board-edit-error")["name"], NOT_SHAPES);
    assert_eq!(leaves(&tree).len(), 3, "nothing was pasted");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_board_on_the_clipboard_names_its_version() {
    let (pilot, _dir) = opened().await;
    select(&pilot, "shape-a").await;
    let found = VERSION + 1;
    let newer = write(&board()).unwrap().replacen(
        &format!("version={VERSION}"),
        &format!("version={found}"),
        1,
    );
    pilot.ok("clipboard", json!({"set": newer})).await;
    pilot.ok("key", json!({"keys": "ctrl-v"})).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-edit-error"]}}))
        .await;
    let name = node(&tree, "board-edit-error")["name"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(name.contains(&format!("board version {found}")), "{name}");
}

#[tokio::test(flavor = "multi_thread")]
async fn duplicate_lands_one_step_down_and_right_and_is_selected() {
    let (pilot, _dir) = opened().await;
    let a = select(&pilot, "shape-a").await;
    pilot.ok("key", json!({"keys": "ctrl-d"})).await;
    let after = shapes(&pilot).await;
    assert_eq!(after.len(), 4, "{after:?}");
    let copy = after
        .iter()
        .find(|(s, _, sel)| *sel && s != "shape-a")
        .unwrap();
    assert!(
        (copy.1.0 - a.0 - 20.0).abs() <= 2.0,
        "{a:?} -> {:?}",
        copy.1
    );
    assert!(
        (copy.1.1 - a.1 - 20.0).abs() <= 2.0,
        "{a:?} -> {:?}",
        copy.1
    );
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    assert_eq!(
        shapes(&pilot).await.len(),
        3,
        "one undo removes the duplicate"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cut_removes_the_shape_and_paste_brings_back_a_copy() {
    let (pilot, _dir) = opened().await;
    select(&pilot, "shape-b").await;
    pilot.ok("key", json!({"keys": "ctrl-x"})).await;
    let cut = shapes(&pilot).await;
    assert!(cut.iter().all(|(s, _, _)| s != "shape-b"), "{cut:?}");
    assert!(
        cut.iter().any(|(s, _, _)| s == "shape-x"),
        "the arrow stays, its end freed"
    );
    pilot.ok("key", json!({"keys": "ctrl-v"})).await;
    let back = shapes(&pilot).await;
    assert_eq!(back.len(), 3, "{back:?}");
    let tree = pilot.ok("tree", json!({})).await;
    assert!(find_node(&tree, "board-edit-error").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_board_refuses_copy_cut_and_paste_and_says_why() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("newer.board");
    let newer = write(&board()).unwrap().replacen(
        &format!("version={VERSION}"),
        &format!("version={}", VERSION + 1),
        1,
    );
    std::fs::write(&path, &newer).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    select(&pilot, "shape-a").await;
    let selected = |list: Vec<(String, Bx, bool)>| {
        list.into_iter()
            .find(|(s, _, _)| s == "shape-a")
            .is_some_and(|(_, _, sel)| sel)
    };
    assert!(selected(shapes(&pilot).await), "shape-a is selected");
    pilot.ok("clipboard", json!({"set": "keep"})).await;
    pilot.ok("key", json!({"keys": "ctrl-c"})).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-edit-error"]}}))
        .await;
    assert_eq!(node(&tree, "board-edit-error")["name"], READ_ONLY);
    assert_eq!(pilot.ok("clipboard", json!({})).await["text"], "keep");

    dismiss(&pilot).await;
    assert!(selected(shapes(&pilot).await), "shape-a is still selected");
    pilot.ok("key", json!({"keys": "ctrl-x"})).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-edit-error"]}}))
        .await;
    assert_eq!(node(&tree, "board-edit-error")["name"], READ_ONLY);
    assert_eq!(shapes(&pilot).await.len(), 3, "nothing cut");
    assert_eq!(pilot.ok("clipboard", json!({})).await["text"], "keep");

    dismiss(&pilot).await;
    pilot
        .ok("clipboard", json!({"set": write(&board()).unwrap()}))
        .await;
    pilot.ok("key", json!({"keys": "ctrl-v"})).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-edit-error"]}}))
        .await;
    assert_eq!(node(&tree, "board-edit-error")["name"], READ_ONLY);
    assert_eq!(shapes(&pilot).await.len(), 3, "nothing pasted");
}

/// Closes the refusal banner and checks it is gone, so the next refusal shows afresh.
async fn dismiss(pilot: &Pilot) {
    pilot
        .ok(
            "click",
            json!({"target": {"id": ["board-edit-error-dismiss"]}}),
        )
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(find_node(&tree, "board-edit-error").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paste_waits_while_a_drag_is_held() {
    let (pilot, _dir) = opened().await;
    pilot
        .ok("clipboard", json!({"set": write(&board()).unwrap()}))
        .await;
    let b = rect(node(&pilot.ok("tree", json!({})).await, "board"));
    let (x, y) = (b.0 + 20.0, b.1 + b.3 - 20.0);
    pilot
        .ok(
            "drag",
            json!({"from": {"x": x, "y": y}, "to": {"x": x + 30.0, "y": y - 30.0}, "hold": true}),
        )
        .await;
    pilot.ok("key", json!({"keys": "ctrl-v"})).await;
    pilot
        .ok("drag", json!({"to": {"x": x + 40.0, "y": y - 40.0}}))
        .await;
    assert_eq!(
        shapes(&pilot).await.len(),
        3,
        "the held gesture kept the paste out"
    );
}
