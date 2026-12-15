//! GPU time and fragment counts of the board canvas on the dev GPU, from the host's gpu-stats
//! feature. Never in CI or pilot-check: `heavy make pilot-gpu`, which runs it on one thread.

mod common;

use std::path::{Path, PathBuf};

use common::{Pilot, fixture, launch_with, node, rect};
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

/// Opens `board` headless at scale 1, waits for its fitted view and returns the canvas centre.
async fn open_at_fit(pilot: &Pilot, board: &Path) -> (f64, f64) {
    let mut args = launch_with("headless", &[board]);
    args["replace"] = json!(true);
    args["settle_ms"] = json!(20_000);
    pilot.ok("launch", args).await;
    let tree = pilot
        .ok(
            "tree",
            json!({"wait_for": {"id": ["board"]}, "timeout_ms": 30_000}),
        )
        .await;
    let b = rect(node(&tree, "board"));
    (b.0 + b.2 / 2.0, b.1 + b.3 / 2.0)
}

/// Records the frames of a 100-step, 100 px vertical middle-button pan at `(cx, cy)`; no
/// screenshot falls inside, so every frame is measured.
async fn pan(pilot: &Pilot, (cx, cy): (f64, f64)) -> Value {
    pilot.ok("frames", json!({"action": "start"})).await;
    let (from, to) = (
        json!({"x": cx, "y": cy - 50.0}),
        json!({"x": cx, "y": cy + 50.0}),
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

#[tokio::test(flavor = "multi_thread")]
#[ignore = "records GPU queries; run alone with heavy make pilot-gpu"]
async fn board_gpu_calibration() {
    let dir = tempfile::TempDir::new().unwrap();
    let boards = [
        ("grid-1000", fixture("perf/grid-1000.board")),
        ("grid-10000", fixture("perf/grid-10000.board")),
        (
            "limits",
            written(dir.path(), "limits.board", &board_util::limits_board()),
        ),
        (
            "stacked",
            written(
                dir.path(),
                "stacked.board",
                &board_util::stacked_hachure_board(),
            ),
        ),
    ];
    let pilot = Pilot::start().await;
    for (name, board) in &boards {
        let at = open_at_fit(&pilot, board).await;
        let report = pan(&pilot, at).await;
        let warnings = &report["warnings"];
        assert!(
            !warnings.as_array().is_some_and(|w| w
                .iter()
                .any(|w| w.as_str().is_some_and(|w| w.starts_with("gpu_stats")))),
            "{name}: GPU stats were not measured: {warnings}"
        );
        let (time, fragments) = (&report["gpu"]["time"], &report["gpu"]["fragments"]);
        assert!(
            fragments["count"].as_u64().is_some_and(|n| n > 0),
            "{name}: no measured frame in {report}"
        );
        println!(
            "GPU {name} scale=1 frames={} time median={}ms p95={}ms fragments median={} p95={} max={}",
            fragments["count"],
            time["median_ms"],
            time["p95_ms"],
            fragments["median"],
            fragments["p95"],
            fragments["max"]
        );
    }
    pilot.ok("close", json!({})).await;
}
