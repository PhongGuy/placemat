//! A board of filled shapes, one edit that leaves it unsaved, and the window title that says so.

use placemat_core::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Point, Seed, Size, ZKey, write,
};
use serde_json::{Value, json};

use super::{Pilot, find_node, leaves, rect};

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
pub fn shapes(ids: &[&str]) -> String {
    let mut b = Board::new();
    for (k, i) in ids.iter().enumerate() {
        let x = i32::try_from(k).unwrap() * 400;
        b.insert(filled(i, &format!("a{}", k + 1), x, 0)).unwrap();
    }
    write(&b).unwrap()
}

/// The window title the tree reports, or "" without one.
pub fn title(tree: &Value) -> String {
    find_node(tree, "window-title")
        .and_then(|n| n["name"].as_str())
        .unwrap_or_default()
        .to_owned()
}

/// Waits up to 10 s for the window title to read `want`.
pub async fn title_is(pilot: &Pilot, want: &str) {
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

/// Selects the first shape and deletes it, leaving the board dirty.
pub async fn dirty(pilot: &Pilot) {
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    let (x, y, w, h) = rect(leaves(&tree)[0]);
    pilot
        .ok(
            "click",
            json!({"target": {"x": x + w / 2.0, "y": y + h / 2.0}}),
        )
        .await;
    pilot.ok("key", json!({"keys": "delete"})).await;
}
