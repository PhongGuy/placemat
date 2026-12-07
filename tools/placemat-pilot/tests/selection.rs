//! The selection outline on a real canvas: a 2 px line in the selection colour just outside
//! a selected box, in light and in dark.

mod common;

use common::{Pilot, decode, launch_with, near, node, rect, segment};
use placemat_core::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Path, Point, Seed, Size, ZKey,
    write,
};
use serde_json::json;

/// The selection colour in each appearance.
const LIGHT: [u8; 3] = [0x09, 0x92, 0x68];
const DARK: [u8; 3] = [0x20, 0xc9, 0x97];
/// The outline is a flat quad border; this admits rounding but no blend with the canvas.
const TOL: u8 = 12;
/// How far out from the box edge the band reaches, in logical pixels.
const BAND: f64 = 6.0;
/// The handle squares sit 4 px outside the box corners and edge midpoints.
const GAP: f64 = 4.0;

fn element(id: &str, z: &str, seed: u32, kind: Kind) -> Element {
    let (id, seed, z) = (
        ElementId::new(id).unwrap(),
        Seed::new(seed).unwrap(),
        ZKey::new(z).unwrap(),
    );
    Element::new(id, seed, z, kind)
}

/// An ellipse at the origin, a filled box `a` to its right and a line under both, kept
/// well clear of the band around `a`; the box sits right so the style panel cannot cover it.
fn board() -> Board {
    let mut a = Boxed::new(Point::new(280, 0), Size::new(200, 100));
    a.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Solid,
    };
    let e = Boxed::new(Point::new(0, 0), Size::new(160, 100));
    let l = Path::new(
        Point::new(0, 220),
        vec![Point::new(0, 0), Point::new(4800, 0)],
    );
    let mut board = Board::new();
    board.insert(element("a", "a1", 1, Kind::Rect(a))).unwrap();
    board
        .insert(element("e", "a2", 2, Kind::Ellipse(e)))
        .unwrap();
    board.insert(element("l", "a3", 3, Kind::Line(l))).unwrap();
    board
}

/// The window position of `a`'s box, from its NW and SE handle leaves.
fn box_of_a(tree: &serde_json::Value) -> (f64, f64, f64, f64) {
    let centre = |id: &str| {
        let b = rect(node(tree, id));
        (b.0 + b.2 / 2.0, b.1 + b.3 / 2.0)
    };
    let (nw, se) = (centre("handle-a-nw"), centre("handle-a-se"));
    (
        nw.0 + GAP,
        nw.1 + GAP,
        se.0 - nw.0 - 2.0 * GAP,
        se.1 - nw.1 - 2.0 * GAP,
    )
}

/// Pixels of `colour` in each edge's band, sampled between the corner and edge-midpoint
/// handles, with the sample's length along the edge.
fn bands(path: &std::path::Path, b: (f64, f64, f64, f64), colour: [u8; 3]) -> Vec<(usize, f64)> {
    let shot = decode(path);
    let (x, y, w, h) = b;
    let (along_w, along_h) = (w * 0.2, h * 0.2);
    let (sx, sy) = (x + w * 0.15, y + h * 0.15);
    [
        ((sx, y - BAND, along_w, BAND), along_w),
        ((sx, y + h, along_w, BAND), along_w),
        ((x - BAND, sy, BAND, along_h), along_h),
        ((x + w, sy, BAND, along_h), along_h),
    ]
    .into_iter()
    .map(|(band, len)| (near(&shot, band, colour, TOL), len))
    .collect()
}

async fn outline_shows(appearance: &str, colour: [u8; 3]) {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("selection.board");
    std::fs::write(&path, write(&board()).unwrap()).unwrap();
    let pilot = Pilot::start().await;
    let mut launch = launch_with("headless", &[&path]);
    launch["appearance"] = json!(appearance);
    pilot.ok("launch", launch).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    let leaf = rect(node(&tree, "shape-a"));
    let before = dir.path().join("before.png");
    pilot.ok("screenshot", json!({"save_to": before})).await;

    let centre = (leaf.0 + leaf.2 / 2.0, leaf.1 + leaf.3 / 2.0);
    pilot
        .ok("click", json!({"target": {"x": centre.0, "y": centre.1}}))
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(
        tree["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| segment(n) == "handle-a-nw"),
        "{appearance}: the click selects a: {tree}"
    );
    let after = dir.path().join("after.png");
    pilot.ok("screenshot", json!({"save_to": after})).await;
    // Lets a reviewer keep the selected frame without driving the app by hand.
    if let Some(keep) = std::env::var_os("PLACEMAT_SELECTION_SHOTS") {
        let keep = std::path::Path::new(&keep).join(format!("{appearance}.png"));
        std::fs::copy(&after, keep).unwrap();
    }

    let b = box_of_a(&tree);
    for (n, _) in bands(&before, b, colour) {
        assert_eq!(n, 0, "{appearance}: no selection colour before selecting");
    }
    for (edge, (n, len)) in bands(&after, b, colour).into_iter().enumerate() {
        eprintln!("{appearance} edge {edge}: {n} px over {len:.0} px of edge");
        assert!(
            n as f64 >= 2.0 * len.floor(),
            "{appearance} edge {edge}: {n} px of {colour:02x?} over {len:.0} px, want a 2 px line"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn light_outlines_a_selected_box_in_a_two_pixel_green_line() {
    outline_shows("light", LIGHT).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn dark_outlines_a_selected_box_in_a_two_pixel_teal_line() {
    outline_shows("dark", DARK).await;
}
