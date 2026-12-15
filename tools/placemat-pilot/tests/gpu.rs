//! GPU time and fragment counts of the board canvas on the dev GPU, from the host's gpu-stats
//! feature. Never in CI or pilot-check: `heavy make pilot-gpu`, which runs it on one thread.

mod common;

use std::path::{Path, PathBuf};

use common::{Pilot, fixture, launch_scaled, node, rect, zoom_to};
use serde_json::{Value, json};

#[allow(dead_code)]
#[path = "../../../crates/placemat-core/tests/board/util.rs"]
mod board_util;

/// Writes `board` to `dir/name` for the app to open.
fn written(dir: &Path, name: &str, board: &placemat_core::board::Board) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, placemat_core::board::write(board).unwrap()).unwrap();
    path
}

/// Launches with `args` on a fresh app, waits for the fitted board and returns the tree.
async fn open(pilot: &Pilot, mut args: Value) -> Value {
    args["replace"] = json!(true);
    args["settle_ms"] = json!(20_000);
    pilot.ok("launch", args).await;
    pilot
        .ok(
            "tree",
            json!({"wait_for": {"id": ["board"]}, "timeout_ms": 30_000}),
        )
        .await
}

/// The centre of the board canvas in `tree`.
fn centre(tree: &Value) -> (f64, f64) {
    let b = rect(node(tree, "board"));
    (b.0 + b.2 / 2.0, b.1 + b.3 / 2.0)
}

/// Opens `board` headless at device `scale`, waits for its fitted view and returns the canvas
/// centre.
async fn open_at_fit(pilot: &Pilot, board: &Path, scale: f64) -> (f64, f64) {
    centre(&open(pilot, launch_scaled("headless", &[board], scale)).await)
}

/// Scrolls 60 notches in at `at`, past the maximum zoom from any fit, so the camera clamps.
async fn zoom_to_max(pilot: &Pilot, at: (f64, f64)) {
    pilot
        .ok(
            "scroll",
            json!({"target": {"x": at.0, "y": at.1}, "notches": -60}),
        )
        .await;
}

/// Records the frames of a 100-step, 100 px vertical middle-button pan at `(cx, cy)`, downward
/// when `dir` is 1.0 and upward when -1.0; no screenshot falls inside, so every frame is measured.
async fn pan(pilot: &Pilot, (cx, cy): (f64, f64), dir: f64) -> Value {
    pilot.ok("frames", json!({"action": "start"})).await;
    let (from, to) = (
        json!({"x": cx, "y": cy - 50.0 * dir}),
        json!({"x": cx, "y": cy + 50.0 * dir}),
    );
    pilot
        .ok(
            "drag",
            json!({"from": from, "to": to, "button": "middle", "steps": 100, "settle_ms": 0}),
        )
        .await;
    pilot.ok("wait", json!({"ms": 300})).await;
    pilot.ok("frames", json!({"action": "stop"})).await
}

/// Makes one recorded run in direction `dir`, checks that its GPU time was measured and returns
/// its p95 in ms. A short unrecorded drag first stands in for dropping the first frames, since
/// the report carries only aggregates.
async fn run(pilot: &Pilot, cell: &str, (cx, cy): (f64, f64), dir: f64) -> f64 {
    pilot
        .ok(
            "drag",
            json!({"from": {"x": cx, "y": cy}, "to": {"x": cx, "y": cy + 10.0 * dir},
                "button": "middle", "steps": 10, "settle_ms": 0}),
        )
        .await;
    pilot.ok("wait", json!({"ms": 300})).await;
    let report = pan(pilot, (cx, cy), dir).await;
    let warnings = &report["warnings"];
    assert!(
        !warnings.as_array().is_some_and(|w| w
            .iter()
            .any(|w| w.as_str().is_some_and(|w| w.starts_with("gpu_stats")))),
        "{cell}: GPU stats were not measured: {warnings}"
    );
    let (time, fragments) = (&report["gpu"]["time"], &report["gpu"]["fragments"]);
    assert!(
        fragments["count"].as_u64().is_some_and(|n| n > 0),
        "{cell}: no measured frame in {report}"
    );
    println!(
        "GPU run {cell} frames={} time median={}ms p95={}ms fragments median={} p95={} max={}",
        fragments["count"],
        time["median_ms"],
        time["p95_ms"],
        fragments["median"],
        fragments["p95"],
        fragments["max"]
    );
    let Some(p95) = time["p95_ms"].as_f64() else {
        panic!(
            "{cell}: the run reported no GPU time p95: {}",
            report["gpu"]
        )
    };
    p95
}

/// Pans the current view in three runs and checks the median of their p95 GPU times against the
/// bound, the statistic the pool was calibrated with. The runs alternate direction, so the view
/// ends one run's travel from where it started rather than three.
async fn measure(pilot: &Pilot, cell: &str, at: (f64, f64)) {
    let mut p95s = Vec::with_capacity(3);
    for dir in [1.0, -1.0, 1.0] {
        p95s.push(run(pilot, cell, at, dir).await);
    }
    let mut sorted = p95s.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted[1];
    println!("GPU {cell} p95s={p95s:?}ms median={median}ms");
    assert!(
        median <= MAX_P95_MS,
        "{cell}: median GPU time p95 {median} ms of runs {p95s:?} is over {MAX_P95_MS} ms"
    );
}

/// The median over three runs of each run's p95 GPU time on the dev GPU must stay within this.
const MAX_P95_MS: f64 = 8.0;

#[tokio::test]
#[ignore = "records GPU queries; run alone with heavy make pilot-gpu"]
async fn board_gpu_calibration() {
    let dir = tempfile::TempDir::new().unwrap();
    let file = |name: &str, board: &placemat_core::board::Board| {
        written(dir.path(), &format!("{name}.board"), board)
    };
    // The notch counts reach zoom 4 from each board's fit (39 where fit clamps at zoom 0.1).
    let boards = [
        ("grid-1000", fixture("perf/grid-1000.board"), 32),
        ("grid-10000", fixture("perf/grid-10000.board"), 39),
        ("limits", file("limits", &board_util::limits_board()), 15),
        (
            "stacked",
            file("stacked", &board_util::stacked_hachure_board()),
            39,
        ),
        (
            "small-stacked",
            file("small-stacked", &board_util::stacked_hachure_boxes(1000)),
            18,
        ),
        (
            "extremes",
            file("extremes", &board_util::extremes_board()),
            39,
        ),
        (
            "all-kinds",
            file("all-kinds", &board_util::all_kinds_board()),
            39,
        ),
    ];
    let pilot = Pilot::start().await;
    for scale in [1.0, 2.0] {
        for (name, board, notches) in &boards {
            for view in ["fit", "zoom4", "zoom30"] {
                let at = open_at_fit(&pilot, board, scale).await;
                match view {
                    "zoom4" => zoom_to(&pilot, at, *notches).await,
                    "zoom30" => zoom_to_max(&pilot, at).await,
                    _ => {}
                }
                measure(&pilot, &format!("{name} view={view} scale={scale}"), at).await;
            }
        }
    }
    // One shape filling a large window at maximum zoom: the frame whose first item may take
    // more than the pool.
    for (name, id) in [("grid-1000", "g00000"), ("extremes", "x89")] {
        let Some((_, board, _)) = boards.iter().find(|b| b.0 == name) else {
            panic!("no {name} board")
        };
        let mut args = launch_scaled("headless", &[board], 2.0);
        args["width"] = json!(2560);
        args["height"] = json!(1440);
        let tree = open(&pilot, args).await;
        let leaf = rect(node(&tree, &format!("shape-{id}")));
        zoom_to_max(&pilot, (leaf.0, leaf.1)).await;
        let cell = format!("{name} view=solo-{id} scale=2 window=2560x1440");
        measure(&pilot, &cell, centre(&tree)).await;
    }
    pilot.ok("close", json!({})).await;
}
