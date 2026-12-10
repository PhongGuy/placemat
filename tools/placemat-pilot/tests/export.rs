//! Export through the window: ctrl-e writes an SVG that parses, ctrl-shift-e a 2x PNG, an edit
//! made during the dialog stays out of the file, and an empty board says so without a dialog.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Pilot, decode, find_node, launch_with, leaves, rect};
use placemat_core::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Point, Seed, Size, ZKey, write,
};
use resvg::usvg;
use serde_json::json;

fn one_box_file(dir: &Path) -> std::path::PathBuf {
    let mut b = Board::new();
    b.insert(Element::new(
        ElementId::new("a").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(200, 100))),
    ))
    .unwrap();
    let path = dir.join("a.board");
    std::fs::write(&path, write(&b).unwrap()).unwrap();
    path
}

/// The cancel fixture: `CANCEL_BOXES` cross-hatched boxes of `CANCEL_SIDE` units, sized in
/// docs/research/2026-12-10-png-export-cancel.md so a 2x export far outlasts the click.
const CANCEL_BOXES: usize = 16; // see the research note
const CANCEL_SIDE: i32 = 1000; // see the research note
/// How long a stop may take: two boxes' render plus slack for a loaded machine.
const STOP_WITHIN: Duration = Duration::from_secs(15);

/// `n` cross-hatched boxes stacked at the origin with hairline strokes, each a slow batch.
fn hatched_file(dir: &Path, n: usize) -> PathBuf {
    let mut b = Board::new();
    for i in 0..n {
        let mut body = Boxed::new(Point::new(0, 0), Size::new(CANCEL_SIDE, CANCEL_SIDE));
        body.fill = Fill::Colour {
            colour: Colour::rgb(0xa5, 0xd8, 0xff),
            style: FillStyle::CrossHatch,
        };
        let mut e = Element::new(
            ElementId::new(&format!("h{i:03}")).unwrap(),
            Seed::new(u32::try_from(i).unwrap() + 1).unwrap(),
            b.next_z().unwrap(),
            Kind::Rect(body),
        );
        e.stroke.width = 1;
        b.insert(e).unwrap();
    }
    let path = dir.join("a.board");
    std::fs::write(&path, write(&b).unwrap()).unwrap();
    path
}

async fn launched(path: &Path) -> Pilot {
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[path])).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    pilot
}

/// Waits up to 10 s for `path` to hold bytes.
async fn written(pilot: &Pilot, path: &Path) -> Vec<u8> {
    for _ in 0..40 {
        if let Ok(b) = std::fs::read(path)
            && !b.is_empty()
        {
            return b;
        }
        pilot.ok("wait", json!({"ms": 250})).await;
    }
    panic!("{} was never written", path.display());
}

/// Waits up to 10 s for element `id` to leave the tree.
async fn gone(pilot: &Pilot, id: &str) {
    for _ in 0..40 {
        if find_node(&pilot.ok("tree", json!({})).await, id).is_none() {
            return;
        }
        pilot.ok("wait", json!({"ms": 250})).await;
    }
    panic!("{id} stayed in the tree");
}

#[tokio::test(flavor = "multi_thread")]
async fn ctrl_e_exports_an_svg_that_parses() {
    let dir = tempfile::TempDir::new().unwrap();
    let pilot = launched(&one_box_file(dir.path())).await;
    pilot.ok("key", json!({"keys": "ctrl-e"})).await;
    let out = dir.path().join("a.svg");
    let answer = pilot.ok("pick_file", json!({"paths": [&out]})).await;
    assert_eq!(
        answer["prompt"]["suggested_name"],
        json!("a.svg"),
        "{answer}"
    );
    let bytes = written(&pilot, &out).await;
    let tree = usvg::Tree::from_data(&bytes, &usvg::Options::default()).unwrap();
    assert!(tree.root().has_children());
}

#[tokio::test(flavor = "multi_thread")]
async fn ctrl_shift_e_exports_a_png_at_twice_the_view_box() {
    let dir = tempfile::TempDir::new().unwrap();
    let pilot = launched(&one_box_file(dir.path())).await;
    pilot.ok("key", json!({"keys": "ctrl-shift-e"})).await;
    let out = dir.path().join("a.png");
    let answer = pilot.ok("pick_file", json!({"paths": [&out]})).await;
    assert_eq!(
        answer["prompt"]["suggested_name"],
        json!("a.png"),
        "{answer}"
    );
    written(&pilot, &out).await;
    gone(&pilot, "board-export-progress").await;
    let shot = decode(&out);
    assert!(
        shot.width >= 464 && shot.height >= 264,
        "{}x{}",
        shot.width,
        shot.height
    );
}

/// Two filled, separated boxes, so a click lands on the first one's uncovered centre.
fn two_boxes_file(dir: &Path) -> std::path::PathBuf {
    let mut b = Board::new();
    for (k, (i, z)) in [("a", "a1"), ("b", "a2")].into_iter().enumerate() {
        let mut body = Boxed::new(
            Point::new(i32::try_from(k).unwrap() * 400, 0),
            Size::new(200, 100),
        );
        body.fill = Fill::Colour {
            colour: Colour::rgb(0xa5, 0xd8, 0xff),
            style: FillStyle::Solid,
        };
        b.insert(Element::new(
            ElementId::new(i).unwrap(),
            Seed::new(1).unwrap(),
            ZKey::new(z).unwrap(),
            Kind::Rect(body),
        ))
        .unwrap();
    }
    let path = dir.join("a.board");
    std::fs::write(&path, write(&b).unwrap()).unwrap();
    path
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_during_the_dialog_stays_out_of_the_export() {
    let dir = tempfile::TempDir::new().unwrap();
    let pilot = launched(&two_boxes_file(dir.path())).await;
    pilot.ok("key", json!({"keys": "ctrl-e"})).await;
    // The prompt is already pending; delete the first box under it. The export took its snapshot.
    let tree = pilot.ok("tree", json!({})).await;
    let (x, y, w, h) = rect(leaves(&tree)[0]);
    pilot
        .ok(
            "click",
            json!({"target": {"x": x + w / 2.0, "y": y + h / 2.0}}),
        )
        .await;
    pilot.ok("key", json!({"keys": "delete"})).await;
    let after = pilot.ok("tree", json!({})).await;
    assert_eq!(
        leaves(&after).len(),
        1,
        "the delete landed during the dialog"
    );
    let out = dir.path().join("a.svg");
    pilot.ok("pick_file", json!({"paths": [&out]})).await;
    let text = String::from_utf8(written(&pilot, &out).await).unwrap();
    assert_eq!(
        text.lines()
            .filter(|l| l.starts_with("<g transform="))
            .count(),
        2,
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_board_says_so_and_writes_nothing() {
    // A saved empty board, so the dialog would open in this scratch dir.
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("a.board");
    std::fs::write(&path, write(&Board::new()).unwrap()).unwrap();
    let pilot = launched(&path).await;
    pilot.ok("key", json!({"keys": "ctrl-e"})).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-export-note"]}}))
        .await;
    let note = find_node(&tree, "board-export-note").unwrap();
    assert!(
        note["name"].as_str().unwrap_or_default().contains("empty"),
        "{note}"
    );
    assert_eq!(
        note["role"],
        json!("Status"),
        "an empty board only warns: {note}"
    );
    assert!(tree["prompt"].is_null(), "a save dialog opened: {tree}");
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["a.board"], "an export file was written");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_export_note_leaves_when_a_board_replaces_the_shown_one() {
    let dir = tempfile::TempDir::new().unwrap();
    let full = one_box_file(dir.path());
    let pilot = Pilot::start().await;
    pilot.ok("launch", common::launch_args("headless")).await;
    pilot.ok("key", json!({"keys": "ctrl-n"})).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    pilot.ok("key", json!({"keys": "ctrl-e"})).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board-export-note"]}}))
        .await;
    pilot.ok("key", json!({"keys": "ctrl-o"})).await;
    pilot.ok("pick_file", json!({"paths": [&full]})).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["shape-a"]}}))
        .await;
    gone(&pilot, "board-export-note").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement: sizes the cancel fixture; run alone"]
async fn the_cancel_fixture_exports_slowly() {
    let n = std::env::var("CANCEL_BOXES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(CANCEL_BOXES);
    let dir = tempfile::TempDir::new().unwrap();
    let opened = Instant::now();
    let pilot = launched(&hatched_file(dir.path(), n)).await;
    println!(
        "{n} boxes of {CANCEL_SIDE}: shown_s {:.1}",
        opened.elapsed().as_secs_f64()
    );
    pilot.ok("key", json!({"keys": "ctrl-shift-e"})).await;
    let out = dir.path().join("a.png");
    let start = Instant::now();
    pilot.ok("pick_file", json!({"paths": [&out]})).await;
    // `save_bytes` renames into place, so the file appears whole.
    while !out.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(1800),
            "no PNG after 30 minutes"
        );
        pilot.ok("wait", json!({"ms": 500})).await;
    }
    println!(
        "{n} boxes of {CANCEL_SIDE}: png_s {:.1}",
        start.elapsed().as_secs_f64()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_stops_a_long_png_export_and_writes_nothing() {
    let dir = tempfile::TempDir::new().unwrap();
    let pilot = launched(&hatched_file(dir.path(), CANCEL_BOXES)).await;
    pilot.ok("key", json!({"keys": "ctrl-shift-e"})).await;
    pilot
        .ok("pick_file", json!({"paths": [&dir.path().join("a.png")]}))
        .await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-export-cancel"]}}))
        .await;
    let progress = find_node(&tree, "board-export-progress").unwrap();
    let name = progress["name"].as_str().unwrap_or_default();
    assert!(name.starts_with("Exporting a.png"), "{progress}");
    // Headless settling waits out background work, which would let the worker stop unseen.
    let quick = json!({"target": {"id": ["board-export-cancel"]}, "settle_ms": 0});
    pilot.ok("click", quick).await;
    let start = Instant::now();
    let tree = pilot.ok("tree", json!({"settle_ms": 0})).await;
    let stopping =
        find_node(&tree, "board-export-progress").expect("the banner left before it said Stopping");
    assert_eq!(stopping["name"], json!("Stopping\u{2026}"), "{stopping}");
    assert!(
        find_node(&tree, "board-export-cancel").is_none(),
        "Cancel stayed: {tree}"
    );
    while find_node(&pilot.ok("tree", json!({})).await, "board-export-progress").is_some() {
        assert!(
            start.elapsed() < STOP_WITHIN,
            "the export did not stop within {STOP_WITHIN:?}"
        );
        pilot.ok("wait", json!({"ms": 250})).await;
    }
    let tree = pilot.ok("tree", json!({})).await;
    assert!(
        find_node(&tree, "board-export-note").is_none(),
        "a cancel left a note: {tree}"
    );
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["a.board"], "an export file was written");
}
