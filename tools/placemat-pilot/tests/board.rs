//! A board opened from the command line: its canvas, leaves and input.

mod common;

use common::{Pilot, find_node, fixture, launch_with, leaves, meets, node, rect, segment};
use serde_json::{Value, json};

/// The path segments above a leaf, as gpui-pilot v0.9.4 reports them; pinned from a real run.
const LEAF_PREFIX: &[&str] = &[];

#[allow(dead_code)]
#[path = "../../../crates/placemat-core/tests/board/util.rs"]
mod board_util;

type Bx = (f64, f64, f64, f64);

fn boxes(tree: &Value) -> Vec<(String, Bx)> {
    leaves(tree)
        .into_iter()
        .map(|n| (segment(n).to_owned(), rect(n)))
        .collect()
}

fn at(list: &[(String, Bx)], id: &str) -> Option<Bx> {
    list.iter().find(|(i, _)| i == id).map(|(_, b)| *b)
}

fn centre(b: Bx) -> (f64, f64) {
    (b.0 + b.2 / 2.0, b.1 + b.3 / 2.0)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_board_path_opens_the_board_in_place_of_the_placeholder() {
    let pilot = Pilot::start().await;
    let path = fixture("perf/grid-1000.board");
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    assert_eq!(
        tree["settled"],
        json!(true),
        "the app never settled: {tree}"
    );
    node(&tree, "board");
    assert!(find_node(&tree, "placeholder").is_none(), "{tree}");
    pilot.assert_bus_untouched();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_board_keeps_the_board_id_unique() {
    // With no leaves the canvas node is an authored row of its own, so it must not share `board`.
    let pilot = Pilot::start().await;
    let path = fixture("canonical/empty.board");
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    pilot.ok("wait", json!({"target": {"id": ["board"]}})).await;
    pilot
        .ok("wait", json!({"target": {"id": ["board-canvas"]}}))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_that_does_not_open_shows_why_over_the_placeholder() {
    let pilot = Pilot::start().await;
    let dir = tempfile::TempDir::new().unwrap();
    let missing = dir.path().join("missing.board");
    pilot
        .ok("launch", launch_with("headless", &[&missing]))
        .await;
    // Wait for the outcome, so "failed" is never confused with "not loaded yet".
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-error"]}}))
        .await;
    node(&tree, "placeholder");
    assert!(find_node(&tree, "board").is_none(), "{tree}");
    let why = node(&tree, "board-error")["name"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        why.contains("missing.board") && why.contains("cannot read the board"),
        "{why}"
    );
    let mut again = launch_with("headless", &[dir.path()]);
    again["replace"] = json!(true);
    pilot.ok("launch", again).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-error"]}}))
        .await;
    node(&tree, "placeholder");
    assert!(
        find_node(&tree, "board").is_none(),
        "a directory is not a board: {tree}"
    );
    let why = node(&tree, "board-error")["name"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(why.contains("not a regular file"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_canvas_lists_one_leaf_per_visible_shape() {
    let pilot = Pilot::start().await;
    let path = fixture("perf/grid-1000.board");
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    let board = rect(node(&tree, "board"));
    let found = leaves(&tree);
    let loaded = placemat_core::board::read_file(&path).unwrap();
    let order: Vec<String> = loaded
        .board
        .paint_order()
        .map(|e| format!("shape-{}", e.id.as_str()))
        .collect();
    let mut ids: Vec<&str> = found.iter().map(|n| segment(n)).collect();
    let mut order: Vec<&str> = order.iter().map(String::as_str).collect();
    ids.sort_unstable();
    order.sort_unstable();
    assert_eq!(
        ids, order,
        "at fit every shape is a leaf (order is unit-tested in frame.rs)"
    );
    for n in &found {
        let mut want: Vec<Value> = LEAF_PREFIX.iter().map(|s| json!(s)).collect();
        want.push(json!(segment(n)));
        assert_eq!(n["path"], Value::Array(want), "{n}");
        assert!(meets(rect(n), board), "{n} lies off the canvas {board:?}");
    }
    let by = |id: &str| *found.iter().find(|n| segment(n) == id).unwrap();
    assert_eq!(by("shape-g00000")["role"], json!("Group"));
    assert_eq!(by("shape-g00001")["role"], json!("Group"));
    assert_eq!(by("shape-g00002")["role"], json!("Image"));
    assert_eq!(by("shape-g00003")["role"], json!("Image"));
    assert_eq!(by("shape-g00001")["name"], json!("Ellipse g00001"));
    assert_eq!(by("shape-g00999")["name"], json!("Label 999"));
}

/// The canvas and its shape leaves in either backend: headless names the canvas `board` and
/// leaves by path, a session names it `board-canvas` and carries leaf ids as `id`.
fn canvas_and_shapes(tree: &Value) -> (Bx, Vec<(String, Bx)>) {
    let canvas = find_node(tree, "board-canvas").unwrap_or_else(|| node(tree, "board"));
    let shapes = tree["nodes"]
        .as_array()
        .expect("tree nodes")
        .iter()
        .filter_map(|n| {
            let id = n["id"].as_str().unwrap_or_else(|| segment(n));
            id.starts_with("shape-").then(|| (id.to_owned(), rect(n)))
        })
        .collect();
    (rect(canvas), shapes)
}

/// The shapes' union inset from the canvas as left, right, top and bottom.
fn fit_insets(tree: &Value) -> [f64; 4] {
    let (board, all) = canvas_and_shapes(tree);
    assert!(!all.is_empty(), "{tree}");
    let left = all.iter().map(|(_, b)| b.0).fold(f64::INFINITY, f64::min);
    let top = all.iter().map(|(_, b)| b.1).fold(f64::INFINITY, f64::min);
    let right = all
        .iter()
        .map(|(_, b)| b.0 + b.2)
        .fold(f64::NEG_INFINITY, f64::max);
    let bottom = all
        .iter()
        .map(|(_, b)| b.1 + b.3)
        .fold(f64::NEG_INFINITY, f64::max);
    [
        left - board.0,
        board.0 + board.2 - right,
        top - board.1,
        board.1 + board.3 - bottom,
    ]
}

/// Whether the x insets both sit at [`Camera::FIT_MARGIN`] within `tol`.
///
/// [`Camera::FIT_MARGIN`]: placemat_core::scene::Camera::FIT_MARGIN
fn x_at_fit(insets: [f64; 4], tol: f64) -> bool {
    let margin = placemat_core::scene::Camera::FIT_MARGIN;
    (insets[0] - margin).abs() <= tol && (insets[1] - margin).abs() <= tol
}

/// Asserts the shapes' union sits [`Camera::FIT_MARGIN`] inside the canvas, within `tol`, on
/// the limiting x axis (rect.board is wide) and at least that far on y.
///
/// [`Camera::FIT_MARGIN`]: placemat_core::scene::Camera::FIT_MARGIN
fn assert_fit_insets(tree: &Value, tol: f64) {
    let insets = fit_insets(tree);
    let board = canvas_and_shapes(tree).0;
    let margin = placemat_core::scene::Camera::FIT_MARGIN;
    assert!(x_at_fit(insets, tol), "x insets {insets:?} in {board:?}");
    assert!(
        insets[2] >= margin - tol && insets[3] >= margin - tol,
        "y insets {insets:?} in {board:?}"
    );
}

/// Reads the tree with `args` and requires the frame to have settled, so a slow frame after a
/// resize or drag cannot hand back a stale layout.
async fn settled_tree(pilot: &Pilot, args: Value) -> Value {
    let tree = pilot.ok("tree", args).await;
    assert_eq!(tree["settled"], json!(true), "{tree}");
    tree
}

#[tokio::test(flavor = "multi_thread")]
async fn fit_insets_the_board_from_the_canvas_by_the_margin() {
    let pilot = Pilot::start().await;
    let path = fixture("canonical/rect.board");
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    assert_eq!(tree["settled"], json!(true), "{tree}");
    assert_fit_insets(&tree, 0.5);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resize_refits_the_board_until_a_drag_moves_it() {
    let pilot = Pilot::start().await;
    let path = fixture("canonical/rect.board");
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    let first = settled_tree(&pilot, json!({"wait_for": {"id": ["board"]}})).await;
    let resized = pilot
        .ok("resize", json!({"width": 960, "height": 700}))
        .await;
    assert_eq!(resized["window"]["w"], json!(960.0), "{resized}");
    let tree = settled_tree(&pilot, json!({})).await;
    let (before, _) = canvas_and_shapes(&first);
    let (after, _) = canvas_and_shapes(&tree);
    assert!(
        after.2 < before.2,
        "the canvas narrowed: {before:?} -> {after:?}"
    );
    assert_fit_insets(&tree, 0.5);

    // A pan is the user's camera; the next resize must keep it rather than refit. The pan
    // stays under the margin so no leaf is clipped at the canvas edge.
    let (cx, cy) = centre(after);
    pilot
        .ok(
            "drag",
            json!({"from": {"x": cx, "y": cy}, "to": {"x": cx + 20.0, "y": cy + 20.0}, "button": "middle"}),
        )
        .await;
    let panned = canvas_and_shapes(&settled_tree(&pilot, json!({})).await).1;
    pilot
        .ok("resize", json!({"width": 1280, "height": 800}))
        .await;
    let kept = canvas_and_shapes(&settled_tree(&pilot, json!({})).await).1;
    assert_eq!(kept.len(), panned.len(), "{panned:?} -> {kept:?}");
    for (id, b) in &panned {
        let a = at(&kept, id).unwrap_or_else(|| panic!("{id} missing after the resize"));
        assert!(
            (a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.5 && (a.2 - b.2).abs() < 0.5,
            "{id} refitted {b:?} -> {a:?}"
        );
    }
}

/// Launches headless on a scratch copy of rect.board, so an edit never touches the fixture.
async fn open_rect_copy() -> (Pilot, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("rect.board");
    std::fs::copy(fixture("canonical/rect.board"), &path).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    settled_tree(&pilot, json!({"wait_for": {"id": ["toolbar"]}})).await;
    (pilot, dir)
}

/// Draws a rectangle from `from` to `to` with the rectangle tool, focusing the canvas first
/// with a click on its empty bottom-left corner.
async fn draw_rect(pilot: &Pilot, from: (f64, f64), to: (f64, f64)) {
    let canvas = canvas_and_shapes(&settled_tree(pilot, json!({})).await).0;
    pilot
        .ok(
            "click",
            json!({"target": {"x": canvas.0 + 10.0, "y": canvas.1 + canvas.3 - 10.0}}),
        )
        .await;
    pilot.ok("key", json!({"keys": "r"})).await;
    pilot
        .ok(
            "drag",
            json!({"from": {"x": from.0, "y": from.1}, "to": {"x": to.0, "y": to.1}}),
        )
        .await;
}

/// Draws a rectangle in the gap between rect.board's two boxes, inside their union, so the
/// fit is the same with and without it.
async fn draw_between_the_boxes(pilot: &Pilot) {
    let shapes = canvas_and_shapes(&settled_tree(pilot, json!({})).await).1;
    let left = at(&shapes, "shape-3kTq8wZp").unwrap();
    let right = at(&shapes, "shape-7hWc4nRd").unwrap();
    let from = (left.0 + left.2 + 20.0, left.1 + 20.0);
    let to = (right.0 - 20.0, left.1 + left.3 - 20.0);
    draw_rect(pilot, from, to).await;
    let drawn = canvas_and_shapes(&settled_tree(pilot, json!({})).await).1;
    assert_eq!(drawn.len(), shapes.len() + 1, "one new shape: {drawn:?}");
}

/// The shapes after the window grows to 1440 x 900; growing clips no leaf a kept view shows.
async fn shapes_after_resize(pilot: &Pilot) -> Vec<(String, Bx)> {
    let resized = pilot
        .ok("resize", json!({"width": 1440, "height": 900}))
        .await;
    assert_eq!(resized["window"]["w"], json!(1440.0), "{resized}");
    canvas_and_shapes(&settled_tree(pilot, json!({})).await).1
}

/// Asserts every shape sits where it did, within half a pixel: the camera did not move.
fn assert_view_kept(before: &[(String, Bx)], after: &[(String, Bx)]) {
    assert_eq!(after.len(), before.len(), "{before:?} -> {after:?}");
    for (id, b) in before {
        let a = at(after, id).unwrap_or_else(|| panic!("{id} missing after the resize"));
        assert!(
            (a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.5 && (a.2 - b.2).abs() < 0.5,
            "{id} refitted {b:?} -> {a:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resize_keeps_the_view_after_a_shape_is_drawn() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("new.board");
    let text = placemat_core::board::write(&placemat_core::board::Board::new()).unwrap();
    std::fs::write(&path, text).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    let tree = settled_tree(&pilot, json!({"wait_for": {"id": ["toolbar"]}})).await;
    let canvas = canvas_and_shapes(&tree).0;
    let from = (canvas.0 + canvas.2 * 0.3, canvas.1 + canvas.3 * 0.4);
    draw_rect(&pilot, from, (from.0 + 160.0, from.1 + 90.0)).await;
    let drawn = canvas_and_shapes(&settled_tree(&pilot, json!({})).await).1;
    assert_eq!(drawn.len(), 1, "one drawn shape: {drawn:?}");
    assert_view_kept(&drawn, &shapes_after_resize(&pilot).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resize_keeps_the_view_after_a_label_edit() {
    let (pilot, _dir) = open_rect_copy().await;
    common::text::edit(&pilot, "shape-3kTq8wZp").await;
    pilot.ok("type", json!({"text": "Api"})).await;
    pilot.ok("key", json!({"keys": "escape"})).await;
    let tree = settled_tree(&pilot, json!({})).await;
    assert_eq!(
        node(&tree, "shape-3kTq8wZp")["name"],
        json!("Api"),
        "{tree}"
    );
    let edited = canvas_and_shapes(&tree).1;
    assert_view_kept(&edited, &shapes_after_resize(&pilot).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resize_refits_after_a_label_editor_closes_unchanged() {
    let (pilot, _dir) = open_rect_copy().await;
    common::text::edit(&pilot, "shape-3kTq8wZp").await;
    pilot.ok("key", json!({"keys": "escape"})).await;
    assert!(!common::text::editing(&pilot).await, "the editor closed");
    shapes_after_resize(&pilot).await;
    assert_fit_insets(&settled_tree(&pilot, json!({})).await, 0.5);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_fit_key_hands_the_view_back_to_the_fit_after_a_shape_is_drawn() {
    let (pilot, _dir) = open_rect_copy().await;
    draw_between_the_boxes(&pilot).await;
    pilot.ok("key", json!({"keys": "ctrl-0"})).await;
    shapes_after_resize(&pilot).await;
    assert_fit_insets(&settled_tree(&pilot, json!({})).await, 0.5);
}

// The fit key between the draw and the undo hands the camera back, so only the undo can be
// what keeps the view through the resize.
#[tokio::test(flavor = "multi_thread")]
async fn a_resize_keeps_the_view_after_an_undo() {
    let (pilot, _dir) = open_rect_copy().await;
    draw_between_the_boxes(&pilot).await;
    pilot.ok("key", json!({"keys": "ctrl-0"})).await;
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    let undone = canvas_and_shapes(&settled_tree(&pilot, json!({})).await).1;
    assert_eq!(undone.len(), 2, "the drawn shape is gone: {undone:?}");
    assert_view_kept(&undone, &shapes_after_resize(&pilot).await);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a session window; runs in the local make pilot-check"]
async fn a_session_window_fits_the_board_to_its_settled_canvas() {
    let pilot = Pilot::start().await;
    let path = fixture("canonical/rect.board");
    let mut args = launch_with("session", &[&path]);
    args["replace"] = json!(true);
    pilot.ok("launch", args).await;
    let tree = settled_tree(
        &pilot,
        json!({"wait_for": {"id": ["board-canvas"]}, "timeout_ms": 30_000}),
    )
    .await;
    if let Some(dir) = std::env::var_os("PLACEMAT_QA_DIR") {
        let shot = std::path::Path::new(&dir).join("session-fit.png");
        pilot
            .ok("screenshot", json!({"save_to": shot.to_str().unwrap()}))
            .await;
    }
    assert_fit_insets(&tree, 1.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drag_pans_the_canvas_and_the_fit_key_brings_it_back() {
    let pilot = Pilot::start().await;
    pilot
        .ok(
            "launch",
            launch_with("headless", &[&fixture("perf/grid-1000.board")]),
        )
        .await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    let board = rect(node(&tree, "board"));
    let before = boxes(&tree);
    let (cx, cy) = centre(board);
    pilot
        .ok(
            "drag",
            json!({"from": {"x": cx, "y": cy}, "to": {"x": cx, "y": cy + 300.0}, "button": "middle"}),
        )
        .await;
    let after = boxes(&pilot.ok("tree", json!({})).await);
    let bottom = board.1 + board.3;
    for (id, b) in &before {
        let top = b.1 + 300.0;
        match at(&after, id) {
            Some(a) if top + b.3 <= bottom - 1.0 => assert!(
                (a.0 - b.0).abs() < 0.5 && (a.1 - top).abs() < 0.5,
                "{id} moved {b:?} -> {a:?}, not by the drag"
            ),
            Some(_) => assert!(top < bottom + 1.0, "{id} at y {top} is past the canvas"),
            None => assert!(
                top >= bottom - 1.0,
                "{id} at y {top} left a canvas ending at {bottom}"
            ),
        }
    }
    assert!(
        after.len() < before.len(),
        "the drag pushed the bottom rows off"
    );
    assert!(
        after.iter().all(|(i, _)| at(&before, i).is_some()),
        "no shape appeared from nowhere"
    );
    pilot.ok("key", json!({"keys": "ctrl-0"})).await;
    let fitted = boxes(&pilot.ok("tree", json!({})).await);
    assert_eq!(fitted.len(), before.len());
    for (i, b) in &before {
        let a = at(&fitted, i).unwrap_or_else(|| panic!("{i} missing after fit"));
        assert!(
            (a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.5,
            "{i}: {a:?} vs {b:?}"
        );
    }
}

/// Headless drags draw without accessibility; each `tree` then forces one a11y frame, so
/// the leaves it reads must already sit where the pan left the camera.
#[tokio::test(flavor = "multi_thread")]
async fn leaves_and_handles_follow_pans_drawn_without_accessibility() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("rect.board");
    std::fs::copy(fixture("canonical/rect.board"), &path).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    let (cx, cy) = centre(rect(node(&tree, "board")));
    let drag = |dy: f64| json!({"from": {"x": cx, "y": cy}, "to": {"x": cx, "y": cy + dy}, "button": "middle"});
    let before = rect(node(&tree, "shape-7hWc4nRd"));
    pilot.ok("drag", drag(100.0)).await;
    let tree = pilot.ok("tree", json!({})).await;
    let panned = rect(node(&tree, "shape-7hWc4nRd"));
    assert!(
        (panned.0 - before.0).abs() < 0.5 && (panned.1 - before.1 - 100.0).abs() < 0.5,
        "the leaf moved {before:?} -> {panned:?}, not by the 100 px pan"
    );

    let (sx, sy) = centre(panned);
    pilot
        .ok("click", json!({"target": {"x": sx, "y": sy}}))
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    let nw = rect(node(&tree, "handle-7hWc4nRd-nw"));
    pilot.ok("drag", drag(-60.0)).await;
    let tree = pilot.ok("tree", json!({})).await;
    let moved = rect(node(&tree, "handle-7hWc4nRd-nw"));
    assert!(
        (moved.0 - nw.0).abs() < 0.5 && (moved.1 - nw.1 + 60.0).abs() < 0.5,
        "the handle moved {nw:?} -> {moved:?}, not by the 60 px pan"
    );
}

/// Zooms out with the wheel over the canvas until a wide board, which starts at its fit, is
/// clearly off it. The wheel never focuses the canvas, so the window keeps the focus it had.
async fn wheel_off_fit(pilot: &Pilot) {
    let start = fit_insets(&settled_tree(pilot, json!({})).await);
    assert!(
        x_at_fit(start, 0.5),
        "not a wide board at its fit: {start:?}"
    );
    for _ in 0..10 {
        let tree = settled_tree(pilot, json!({})).await;
        if !x_at_fit(fit_insets(&tree), 5.0) {
            return;
        }
        let (cx, cy) = centre(canvas_and_shapes(&tree).0);
        pilot
            .ok(
                "scroll",
                json!({"target": {"x": cx, "y": cy}, "notches": 2}),
            )
            .await;
    }
    panic!("the wheel never moved the board off its fit");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_fit_key_fits_the_board_before_the_canvas_is_clicked() {
    let pilot = Pilot::start().await;
    let path = fixture("canonical/rect.board");
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    settled_tree(&pilot, json!({"wait_for": {"id": ["board"]}})).await;
    wheel_off_fit(&pilot).await;
    pilot.ok("key", json!({"keys": "ctrl-0"})).await;
    assert_fit_insets(&settled_tree(&pilot, json!({})).await, 0.5);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_fit_key_fits_a_replaced_board_once_focus_falls_back_to_the_window() {
    let pilot = Pilot::start().await;
    let path = fixture("canonical/ellipse.board");
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    settled_tree(&pilot, json!({"wait_for": {"id": ["board"]}})).await;
    // The click focuses the first board; the replace drops that focus with it. The wide rect
    // board comes second because the fit check reads the x axis.
    pilot
        .ok("click", json!({"target": {"id": ["board"]}}))
        .await;
    pilot.ok("key", json!({"keys": "ctrl-o"})).await;
    let answer = pilot
        .ok(
            "pick_file",
            json!({"paths": [fixture("canonical/rect.board")]}),
        )
        .await;
    assert_eq!(answer["answered"], json!("open"), "{answer}");
    pilot
        .ok("wait", json!({"target": {"id": ["shape-3kTq8wZp"]}}))
        .await;
    wheel_off_fit(&pilot).await;
    pilot.ok("key", json!({"keys": "ctrl-0"})).await;
    assert_fit_insets(&settled_tree(&pilot, json!({})).await, 0.5);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_wheel_zooms_about_the_cursor_and_shift_wheel_pans() {
    let pilot = Pilot::start().await;
    pilot
        .ok(
            "launch",
            launch_with("headless", &[&fixture("perf/grid-1000.board")]),
        )
        .await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    let (cx, cy) = centre(rect(node(&tree, "board")));
    let before = boxes(&tree);
    let dist = |b: &Bx| (centre(*b).0 - cx).powi(2) + (centre(*b).1 - cy).powi(2);
    let (id, b) = before
        .iter()
        .min_by(|x, y| dist(&x.1).total_cmp(&dist(&y.1)))
        .unwrap()
        .clone();
    pilot
        .ok(
            "scroll",
            json!({"target": {"x": cx, "y": cy}, "notches": -1}),
        )
        .await;
    let a = at(&boxes(&pilot.ok("tree", json!({})).await), &id).unwrap();
    assert!((a.2 / b.2 - 1.1).abs() < 0.01, "{id}: {b:?} -> {a:?}");
    assert!(
        (a.0 - (cx + (b.0 - cx) * 1.1)).abs() < 0.5,
        "x about the cursor: {a:?}"
    );
    assert!(
        (a.1 - (cy + (b.1 - cy) * 1.1)).abs() < 0.5,
        "y about the cursor: {a:?}"
    );
    pilot
        .ok(
            "scroll",
            json!({"target": {"x": cx, "y": cy}, "notches": 1, "modifiers": ["shift"]}),
        )
        .await;
    let c = at(&boxes(&pilot.ok("tree", json!({})).await), &id).unwrap();
    assert!(
        ((c.0 - a.0).abs() - 60.0).abs() < 0.5,
        "one notch pans 60 px: {a:?} -> {c:?}"
    );
    assert!(
        (c.1 - a.1).abs() < 0.5 && (c.2 - a.2).abs() < 0.01,
        "{a:?} -> {c:?}"
    );
}

// The full-budget boards each saturate the software rasteriser, so they take turns.
static PAINT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Opens `board` at scale 2 and screenshots it at fit. Returns the pilot, the directory that
/// holds the board and its shots, and the tree read at fit.
async fn open_at_fit(board: &placemat_core::board::Board) -> (Pilot, tempfile::TempDir, Value) {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("big.board");
    let text = placemat_core::board::write(board).unwrap();
    std::fs::write(&path, text).unwrap();
    let pilot = Pilot::start().await;
    let mut args = launch_with("headless", &[&path]);
    args["scale"] = json!(2.0);
    args["settle_ms"] = json!(20_000);
    pilot.ok("launch", args).await;
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["board"]}, "timeout_ms": 30_000}),
        )
        .await;
    pilot
        .ok("screenshot", json!({"save_to": dir.path().join("fit.png")}))
        .await;
    let fit = pilot.ok("tree", json!({})).await;
    (pilot, dir, fit)
}

/// Opens `board` at scale 2, screenshots it at fit and at full zoom, and returns the tree
/// read at fit.
async fn paint_at_fit_and_full_zoom(board: &placemat_core::board::Board) -> Value {
    let _turn = PAINT.lock().await;
    let (pilot, dir, fit) = open_at_fit(board).await;
    let (cx, cy) = centre(rect(node(&fit, "board")));
    // 1.1^60 is far past 30, so the zoom ends clamped at Camera::MAX_ZOOM.
    pilot
        .ok(
            "scroll",
            // Lavapipe frames of a full-budget board take seconds: 150 s is twice the slowest
            // zoom seen in CI (75.2 s); see docs/research/2026-11-26-board-viewer-perf.md.
            json!({"target": {"x": cx, "y": cy}, "notches": -60, "timeout_ms": 150_000}),
        )
        .await;
    pilot
        .ok(
            "screenshot",
            json!({"save_to": dir.path().join("zoom-30.png")}),
        )
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert_eq!(tree["settled"], json!(true), "{tree}");
    node(&tree, "board");
    fit
}

#[tokio::test(flavor = "multi_thread")]
async fn the_limits_board_names_its_arrow_at_fit_on_a_double_scale_display() {
    let _turn = PAINT.lock().await;
    let board = board_util::limits_board();
    let (_pilot, _dir, fit) = open_at_fit(&board).await;
    // The budget leaves most labels unpainted at fit; the leaf still names the arrow.
    let first = board
        .paint_order()
        .find(|e| matches!(e.kind, placemat_core::board::Kind::Arrow(_)))
        .unwrap();
    let id = format!("shape-{}", first.id.as_str());
    let leaf = *leaves(&fit).iter().find(|n| segment(n) == id).unwrap();
    assert_eq!(leaf["name"], json!("a".repeat(105)), "{leaf}");
}

// The stacked boxes fill the same path pool in CI; this zoom has no bound on lavapipe.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "lavapipe gives this zoom no time bound; runs on a real GPU via the local make pilot-check"]
async fn the_limits_board_paints_at_full_zoom_on_a_double_scale_display() {
    paint_at_fit_and_full_zoom(&board_util::limits_board()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_stacked_hachure_board_paints_at_fit_and_full_zoom() {
    paint_at_fit_and_full_zoom(&board_util::stacked_hachure_board()).await;
}

// More stacked fill lines than one frame looks at: zoomed in, the lowest box keeps no hatching.
#[tokio::test(flavor = "multi_thread")]
async fn stacked_cross_hatched_boxes_paint_at_fit_and_full_zoom() {
    paint_at_fit_and_full_zoom(&board_util::cross_hatched_boxes(14, 4000)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hachured_box_paints_at_fit_and_full_zoom() {
    paint_at_fit_and_full_zoom(&board_util::hachured_box(1000)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hundred_stacked_hachured_boxes_paint_at_full_zoom() {
    paint_at_fit_and_full_zoom(&board_util::stacked_hachure_boxes(1000)).await;
}

/// The session tree once every id in `ids` names a node, polled because a session tree has no
/// way to wait on several ids; fails listing the missing ids beside the ones it did find.
async fn session_tree_with(pilot: &Pilot, ids: &[&str]) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let tree = pilot.ok("tree", json!({})).await;
        let found: Vec<&str> = tree["nodes"]
            .as_array()
            .expect("tree nodes")
            .iter()
            .filter_map(|n| n["id"].as_str())
            .collect();
        let missing: Vec<&str> = ids.iter().copied().filter(|i| !found.contains(i)).collect();
        if missing.is_empty() {
            return tree;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "session ids missing {missing:?}; found {found:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// Launches the session app on `path`, replacing any window the pilot already drives.
async fn launch_session(pilot: &Pilot, path: &std::path::Path) {
    let mut args = launch_with("session", &[path]);
    args["replace"] = json!(true);
    pilot.ok("launch", args).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a session window; runs in the local make pilot-check"]
async fn a_session_window_names_its_banners_and_buttons_by_element_id() {
    let pilot = Pilot::start().await;
    launch_session(&pilot, &fixture("repair/duplicate.board")).await;
    session_tree_with(
        &pilot,
        &["board-canvas", "board-warnings", "board-warnings-dismiss"],
    )
    .await;
    launch_session(&pilot, &fixture("readonly/newer.board")).await;
    session_tree_with(&pilot, &["board-readonly"]).await;
    // A directory is not a board, so the open fails and the empty state stays.
    launch_session(&pilot, &fixture("canonical")).await;
    session_tree_with(&pilot, &["board-error", "open-board"]).await;
}
