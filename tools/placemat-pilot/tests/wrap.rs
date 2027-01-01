//! A label too long for its shape, typed for real in a rectangle, an ellipse and a diamond: it
//! wraps while typed and once committed, follows a resize, and is saved as it was typed.

mod common;

use std::path::{Path, PathBuf};

use common::text::{centre, edit, editing, launched, saved};
use common::{decode, near, node, rect};
use placemat_core::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Point, Seed, Size, ZKey,
};
use serde_json::json;

const INK: [u8; 3] = [0x1e, 0x1e, 0x1e];
const INK_TOL: u8 = 8;
const LONG: &str = "Validates the token then refreshes the session";

/// An element's id, its key, its left edge and how to make its kind.
type Shape = (&'static str, &'static str, i32, fn(Boxed) -> Kind);

/// r1, e1 and d1, each 240 x 160, 80 apart, and filled so that a click inside selects them.
fn shapes() -> Board {
    let kinds: [Shape; 3] = [
        ("r1", "a1", 0, Kind::Rect),
        ("e1", "a2", 320, Kind::Ellipse),
        ("d1", "a3", 640, Kind::Diamond),
    ];
    let mut board = Board::new();
    for (i, z, x, kind) in kinds {
        let mut b = Boxed::new(Point::new(x, 0), Size::new(240, 160));
        b.fill = Fill::Colour {
            colour: Colour::rgb(0xa5, 0xd8, 0xff),
            style: FillStyle::Solid,
        };
        board
            .insert(Element::new(
                ElementId::new(i).unwrap(),
                Seed::new(1).unwrap(),
                ZKey::new(z).unwrap(),
                kind(b),
            ))
            .unwrap();
    }
    board
}

fn shots(dir: &Path) -> PathBuf {
    std::env::var_os("PLACEMAT_QA_DIR").map_or_else(|| dir.to_owned(), PathBuf::from)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_label_wraps_in_each_shape_while_typed_and_after() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &shapes(), Some("light")).await;
    let tree = pilot.ok("tree", json!({})).await;
    let boxes = ["r1", "e1", "d1"].map(|i| rect(node(&tree, &format!("shape-{i}"))));
    let line = 25.0 * boxes[0].2 / 240.0;
    for i in ["r1", "e1", "d1"] {
        edit(&pilot, &format!("shape-{i}")).await;
        pilot.ok("type", json!({"text": LONG})).await;
        let typing = rect(node(&pilot.ok("tree", json!({})).await, "text-editor"));
        assert!(typing.3 > 1.5 * line, "{i} shows one row: {typing:?}");
        let shot = shots(dir.path()).join(format!("wrap-{i}-typing.png"));
        pilot.ok("screenshot", json!({"save_to": shot})).await;
        eprintln!("SHOT {}", shot.display());
        assert!(near(&decode(&shot), typing, INK, INK_TOL) >= 10, "{i}");
        pilot.ok("key", json!({"keys": "escape"})).await;
        assert!(!editing(&pilot).await, "{i}");
    }
    pilot.ok("wait", json!({"ms": 300})).await;
    let shot = shots(dir.path()).join("wrap-committed.png");
    pilot.ok("screenshot", json!({"save_to": shot})).await;
    eprintln!("SHOT {}", shot.display());
    let img = decode(&shot);
    for (i, b) in ["r1", "e1", "d1"].iter().zip(boxes) {
        // One row would leave these bands, above and below the middle one, empty.
        let (left, middle) = (b.0 + 0.35 * b.2, b.1 + b.3 / 2.0);
        for top in [middle - 1.5 * line, middle + 0.6 * line] {
            let band = (left, top, 0.3 * b.2, 0.9 * line);
            assert!(near(&img, band, INK, INK_TOL) >= 10, "{i} has one row");
        }
    }
    for (a, b) in [(boxes[0], boxes[1]), (boxes[1], boxes[2])] {
        let left = a.0 + a.2 + 12.0;
        let gap = (left, a.1, b.0 - 12.0 - left, a.3);
        assert_eq!(near(&img, gap, INK, INK_TOL), 0, "a label leaves its shape");
    }

    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    let typed = std::fs::read_to_string(&path).unwrap();
    for i in ["r1", "e1", "d1"] {
        assert_eq!(saved(&path, i).as_deref(), Some(LONG));
    }
    pilot.ok("click", json!({"target": centre(boxes[0])})).await;
    let tree = pilot.ok("tree", json!({})).await;
    let from = rect(node(&tree, "handle-r1-se"));
    let (x, y) = (from.0 + from.2 / 2.0, from.1 + from.3 / 2.0);
    let drag = json!({"from": {"x": x, "y": y}, "to": {"x": x - 60.0, "y": y}});
    pilot.ok("drag", drag).await;
    let shot = shots(dir.path()).join("wrap-resized.png");
    pilot.ok("screenshot", json!({"save_to": shot})).await;
    eprintln!("SHOT {}", shot.display());
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_ne!(std::fs::read_to_string(&path).unwrap(), typed);
    assert_eq!(saved(&path, "r1").as_deref(), Some(LONG));
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), typed);
}
