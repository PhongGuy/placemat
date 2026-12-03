//! The text scenarios' shared pieces: a board of two filled boxes, launching on it, opening the
//! editor on a leaf, and reading a saved label back.

use std::path::{Path, PathBuf};

use placemat_core::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Point, Seed, Size, ZKey, load,
    write,
};
use placemat_core::edit::editable_text;
use serde_json::{Value, json};

use super::{Pilot, find_node, launch_with, node, rect};

fn filled(i: &str, z: &str, x: i32, w: i32, h: i32, label: Option<&str>) -> Element {
    let mut b = Boxed::new(Point::new(x, 0), Size::new(w, h));
    b.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Solid,
    };
    b.label = label.map(str::to_owned);
    Element::new(
        ElementId::new(i).unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new(z).unwrap(),
        Kind::Rect(b),
    )
}

/// r1: a 300 x 150 box at (0, 0) labelled `label`; r2: a 200 x 100 box at (500, 0).
pub fn boxes(label: Option<&str>) -> Board {
    let mut board = Board::new();
    board
        .insert(filled("r1", "a1", 0, 300, 150, label))
        .unwrap();
    board
        .insert(filled("r2", "a2", 500, 200, 100, None))
        .unwrap();
    board
}

/// Writes `board` to `dir/t.board` and launches headless on it in `appearance`.
pub async fn launched(dir: &Path, board: &Board, appearance: Option<&str>) -> (Pilot, PathBuf) {
    let path = dir.join("t.board");
    std::fs::write(&path, write(board).unwrap()).unwrap();
    let pilot = Pilot::start().await;
    let mut launch = launch_with("headless", &[&path]);
    if let Some(a) = appearance {
        launch["appearance"] = json!(a);
    }
    pilot.ok("launch", launch).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    (pilot, path)
}

pub fn centre(b: (f64, f64, f64, f64)) -> Value {
    json!({"x": b.0 + b.2 / 2.0, "y": b.1 + b.3 / 2.0})
}

/// Double-clicks the middle of `leaf` and waits for the editor.
pub async fn edit(pilot: &Pilot, leaf: &str) {
    let tree = pilot.ok("tree", json!({})).await;
    pilot
        .ok(
            "click",
            json!({"target": centre(rect(node(&tree, leaf))), "count": 2}),
        )
        .await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["text-editor"]}}))
        .await;
}

pub async fn editing(pilot: &Pilot) -> bool {
    find_node(&pilot.ok("tree", json!({})).await, "text-editor").is_some()
}

/// A canvas point `dx` right of the middle, below both boxes.
pub async fn empty_spot(pilot: &Pilot, dx: f64) -> Value {
    let b = rect(node(&pilot.ok("tree", json!({})).await, "board"));
    json!({"x": b.0 + b.2 / 2.0 + dx, "y": b.1 + b.3 - 40.0})
}

/// The saved content or label of `id`, "" for a box with none.
pub fn saved(path: &Path, id: &str) -> Option<String> {
    let board = load(&std::fs::read(path).unwrap()).unwrap().board;
    board
        .get(&ElementId::new(id).unwrap())
        .and_then(editable_text)
        .map(str::to_owned)
}
