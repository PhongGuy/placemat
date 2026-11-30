//! The file lifecycle through the window: New, Save As, the dirty title, the guards, reload
//! after an outside change and the over-cap warning.

mod common;

use std::path::Path;

use common::{Pilot, find_node, launch_with};
use placemat_core::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Point, Seed, Size, ZKey, write,
};
use serde_json::{Value, json};

fn filled(i: &str, z: &str, x: i32, y: i32) -> Element {
    let mut b = Boxed::new(Point::new(x, y), Size::new(200, 100));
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

/// A board of filled, separated shapes, so pilot presses each leaf at its uncovered centre.
fn shapes(ids: &[&str]) -> String {
    let mut b = Board::new();
    for (k, i) in ids.iter().enumerate() {
        let x = i32::try_from(k).unwrap() * 400;
        b.insert(filled(i, &format!("a{}", k + 1), x, 0)).unwrap();
    }
    write(&b).unwrap()
}

fn title(tree: &Value) -> String {
    find_node(tree, "window-title")
        .and_then(|n| n["name"].as_str())
        .unwrap_or_default()
        .to_owned()
}

/// Waits up to 10 s for the window title to read `want`.
async fn title_is(pilot: &Pilot, want: &str) {
    let mut last = String::new();
    for _ in 0..40 {
        last = title(&pilot.ok("tree", json!({})).await);
        if last == want {
            return;
        }
        pilot.ok("wait", json!({"ms": 250})).await;
    }
    panic!("title stayed {last:?}, wanted {want:?}");
}

async fn launched_on(path: &Path) -> Pilot {
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[path])).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    pilot
}

#[tokio::test(flavor = "multi_thread")]
async fn an_opened_board_names_the_window_and_ctrl_s_still_writes_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let a = dir.path().join("a.board");
    std::fs::write(&a, shapes(&["a", "b"]) + "\n").unwrap();
    let pilot = launched_on(&a).await;
    title_is(&pilot, "a.board - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let mut written = String::new();
    for _ in 0..40 {
        written = std::fs::read_to_string(&a).unwrap();
        if written == shapes(&["a", "b"]) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    assert_eq!(
        written,
        shapes(&["a", "b"]),
        "Ctrl+S from MainView wrote the canonical board"
    );
}
