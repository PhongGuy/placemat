//! GPU time and fragment counts of the board canvas on the dev GPU, from the host's gpu-stats
//! feature. Never in CI or pilot-check: `heavy make pilot-gpu`, which runs it on one thread.

mod common;

use std::path::{Path, PathBuf};

use common::{HATCHED_MIN, Pilot, fixture, hatched_share, launch_scaled, node, rect, zoom_to};
use placemat_core::board::{Kind, Point, Size};
use placemat_core::scene::Camera;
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
    centre_of(tree, "board")
}

/// The centre of the leaf `id` in `tree`.
fn centre_of(tree: &Value, id: &str) -> (f64, f64) {
    let b = rect(node(tree, id));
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

/// The nvidia-smi clock sampler, killed and reaped however the run ends: std leaves a dropped
/// child running.
struct Sampler(std::process::Child);

impl Drop for Sampler {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Makes one recorded run in direction `dir`, checks that its GPU time was measured and returns
/// its p95 in ms with the GPU clocks sampled during it. A short unrecorded drag first stands in
/// for dropping the first frames, since the report carries only aggregates.
async fn run(pilot: &Pilot, cell: &str, (cx, cy): (f64, f64), dir: f64) -> (f64, Clocks) {
    pilot
        .ok(
            "drag",
            json!({"from": {"x": cx, "y": cy}, "to": {"x": cx, "y": cy + 10.0 * dir},
                "button": "middle", "steps": 10, "settle_ms": 0}),
        )
        .await;
    pilot.ok("wait", json!({"ms": 300})).await;
    // Sample the GPU's clock state through the recorded pan: a run at idle clocks measures the
    // power state, not the frame.
    let sampler = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=pstate,clocks.sm,clocks.mem",
            "--format=csv,noheader,nounits",
            // One GPU only, so a multi-GPU host does not mix its samples.
            "-i",
            "0",
            "-lms",
            "100",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn();
    let mut sampler = match sampler {
        Ok(child) => Sampler(child),
        Err(e) => panic!("cannot judge: clocks: {cell}: nvidia-smi did not start: {e}"),
    };
    let report = pan(pilot, (cx, cy), dir).await;
    // Stop the sampler before reading, so the read ends at its last sample.
    let stdout = sampler.0.stdout.take();
    drop(sampler);
    let mut output = String::new();
    if let Some(mut stdout) = stdout {
        let _ = std::io::Read::read_to_string(&mut stdout, &mut output);
    }
    let Some(clocks) = clocks(&output) else {
        panic!("cannot judge: clocks: {cell}: nvidia-smi gave no parsable sample")
    };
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
    let Some(p95) = time["p95_ms"].as_f64() else {
        panic!(
            "{cell}: the run reported no GPU time p95: {}",
            report["gpu"]
        )
    };
    println!(
        "GPU run {cell} frames={} time median={}ms p95={}ms fragments median={} p95={} max={} {} {}",
        fragments["count"],
        time["median_ms"],
        time["p95_ms"],
        fragments["median"],
        fragments["p95"],
        fragments["max"],
        clocks.summary(),
        verdict(p95, &clocks)
    );
    (p95, clocks)
}

/// Pans the current view until three runs count, retrying up to three low-clock runs over the
/// bound, and checks the median of their p95 GPU times against the bound, the statistic the pool
/// was calibrated with. The runs alternate direction, so the view stays within one run's travel.
async fn measure(pilot: &Pilot, cell: &str, at: (f64, f64)) {
    let mut p95s = Vec::with_capacity(3);
    let mut invalid = Vec::new();
    let mut dir = 1.0;
    while wants_run(p95s.len(), invalid.len()) {
        let (p95, clocks) = run(pilot, cell, at, dir).await;
        dir = -dir;
        if counts(p95, &clocks) {
            p95s.push(p95);
        } else {
            invalid.push(format!("p95={p95}ms {}", clocks.summary()));
        }
    }
    assert!(
        p95s.len() == 3,
        "cannot judge: clocks: {cell}: {} valid runs, invalid: {invalid:?}",
        p95s.len()
    );
    let mut sorted = p95s.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted[1];
    println!("GPU {cell} p95s={p95s:?}ms median={median}ms");
    assert!(
        median <= MAX_P95_MS,
        "{cell}: median GPU time p95 {median} ms of runs {p95s:?} is over {MAX_P95_MS} ms"
    );
}

/// Whether a cell with `valid` counted and `invalid` uncounted runs so far makes another run.
fn wants_run(valid: usize, invalid: usize) -> bool {
    valid < 3 && invalid <= MAX_RETRIES
}

/// The median over three runs of each run's p95 GPU time on the dev GPU must stay within this.
const MAX_P95_MS: f64 = 8.0;

/// A run counts only when its median SM clock in MHz is at least this.
const MIN_SM_MHZ: u32 = 2000;

/// Runs at low clocks a cell may retry before it cannot be judged.
const MAX_RETRIES: usize = 3;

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

/// Times `board_util::timed_frames` at scale 2 in short pans, each on a fresh launch: the GPU
/// leaves full clocks a few seconds after one. Prints every run and judges none.
#[tokio::test]
#[ignore = "records GPU queries; run alone with heavy make pilot-gpu"]
async fn hatched_burst() {
    let dir = tempfile::TempDir::new().unwrap();
    // BURST_ONLY keeps the frames whose name contains it.
    let only = std::env::var("BURST_ONLY").unwrap_or_default();
    let mut frames = Vec::new();
    for f in board_util::timed_frames() {
        if f.name.contains(&only) {
            let path = written(dir.path(), &format!("{}.board", f.name), &f.board);
            frames.push((f, path));
        }
    }
    assert!(!frames.is_empty(), "no frame is named like {only}");
    let pilot = Pilot::start().await;
    for round in 0..BURSTS {
        for (f, path) in &frames {
            let mut args = launch_scaled("headless", &[path], 2.0);
            args["width"] = json!(f.width);
            args["height"] = json!(f.canvas + BARS);
            let tree = open(&pilot, args).await;
            let (_, _, width, height) = rect(node(&tree, "board"));
            assert!(
                (width - f64::from(f.width)).abs() < 0.5
                    && (height - f64::from(f.canvas)).abs() < 0.5,
                "canvas {width} by {height} px"
            );
            let (x, y) = centre(&tree);
            let at = if f.rim {
                let leaf = rect(node(&tree, "shape-c00000"));
                (leaf.0, leaf.1)
            } else {
                (x, y)
            };
            let camera = if let Some(view) = f.view {
                Some(place(&pilot, f, view, (x, y)).await)
            } else {
                let zoom = json!({"target": {"x": at.0, "y": at.1}, "notches": -f.notches});
                pilot.ok("scroll", zoom).await;
                None
            };
            if f.rim {
                let (from, to) = (json!({"x": at.0, "y": at.1}), json!({"x": x, "y": y}));
                let drag =
                    json!({"from": from, "to": to, "button": "middle", "steps": 2, "settle_ms": 0});
                pilot.ok("drag", drag).await;
            }
            if f.far {
                // To the dearest view that paints whole, zoom 0.2558, camera at (-2051, 60).
                let to = json!({"x": x - 115.0, "y": y - 226.0});
                let from = json!({"x": x, "y": y + 225.0});
                let drag =
                    json!({"from": from, "to": to, "button": "middle", "steps": 2, "settle_ms": 0});
                pilot.ok("drag", drag).await;
            }
            if round == 0
                && let Ok(dir) = std::env::var("GPU_SHOTS")
            {
                let shot = Path::new(&dir).join(format!("{}.png", f.name));
                pilot.ok("screenshot", json!({"save_to": shot})).await;
            }
            // A pan down would leave the dearest view for the cut on its first step.
            let to = if f.far { (x + 30.0, y) } else { (x, y + 30.0) };
            let cell = format!("{} round={round}", f.name);
            burst(&pilot, &cell, "middle", (x, y), to).await;
            if let Some(mut camera) = camera {
                // After the burst, so reading the pixels back disturbs no timed frame.
                camera.pan(to.0 - x, to.1 - y);
                let zoom = shown_at(&pilot, f, camera).await;
                let shot = dir.path().join("after.png");
                pilot.ok("screenshot", json!({"save_to": shot})).await;
                let share = hatched_share(&shot);
                println!("VIEW {cell} canvas={width}x{height} zoom={zoom:.4} hatched={share:.3}");
                assert!(share > HATCHED_MIN, "{cell}: the box shows no hatching");
            }
        }
    }
    pilot.ok("close", json!({})).await;
}

/// Scrolls by the part of a notch that takes the fitted board of `f` to `view`'s zoom, drags the
/// canvas to its place, and returns the camera that should give.
async fn place(
    pilot: &Pilot,
    f: &board_util::TimedFrame,
    (zoom, pan): (f64, (f64, f64)),
    (x, y): (f64, f64),
) -> Camera {
    let canvas = (f64::from(f.width), f64::from(f.canvas));
    let mut camera = Camera::fit(bounds(&f.board), canvas);
    let notches = (zoom / camera.zoom).ln() / 1.1_f64.ln();
    let scroll = json!({"target": {"x": x, "y": y}, "dy": -60.0 * notches});
    pilot.ok("scroll", scroll).await;
    camera.zoom_about((canvas.0 / 2.0, canvas.1 / 2.0), zoom / camera.zoom);
    let by = (-pan.0 * canvas.0, -pan.1 * canvas.1);
    if by != (0.0, 0.0) {
        // From one side of the middle to the other, so both ends lie on the canvas.
        let from = json!({"x": x - by.0 / 2.0, "y": y - by.1 / 2.0});
        let to = json!({"x": x + by.0 / 2.0, "y": y + by.1 / 2.0});
        let drag = json!({"from": from, "to": to, "button": "middle", "steps": 2, "settle_ms": 0});
        pilot.ok("drag", drag).await;
        camera.pan(by.0, by.1);
    }
    camera
}

/// The bounds of `board`, which holds no text to measure.
fn bounds(board: &placemat_core::board::Board) -> placemat_core::scene::Rect {
    let measure = placemat_core::scene::FixedAdvance::new(0.6, 1.25);
    let scene = placemat_core::scene::Scene::build(board, &measure);
    scene.bounds().unwrap()
}

/// Checks that the box shows where `camera` puts it, cut off at the canvas, and returns the zoom.
async fn shown_at(pilot: &Pilot, f: &board_util::TimedFrame, camera: Camera) -> f64 {
    let tree = pilot.ok("tree", json!({})).await;
    let (left, top, width, height) = rect(node(&tree, "board"));
    let got = rect(node(&tree, "shape-c00000"));
    let b = bounds(&f.board);
    let (from, to) = (
        camera.to_screen((b.x0, b.y0)),
        camera.to_screen((b.x1, b.y1)),
    );
    let want = [
        (got.0 - left, from.0.max(0.0)),
        (got.1 - top, from.1.max(0.0)),
        (got.0 + got.2 - left, to.0.min(width)),
        (got.1 + got.3 - top, to.1.min(height)),
    ];
    for (got, want) in want {
        assert!((got - want).abs() < 1.5, "{}: {got} for {want}", f.name);
    }
    camera.zoom
}

/// A slow zoom on the 4000 box in a large window, a quarter notch at a time.
#[tokio::test]
#[ignore = "paints a large window; run alone with heavy make pilot-gpu"]
async fn slow_zoom_stays_hatched() {
    slow_zoom("back-4000", (0.35, 0.9), 0.25).await;
}

/// A slow zoom on the 8000 box under the 4000 one, a notch at a time. That the lower one is hatched
/// too where it can be is for the eye.
#[tokio::test]
#[ignore = "paints a large window; run alone with heavy make pilot-gpu"]
async fn slow_zoom_over_two_boxes_stays_hatched() {
    slow_zoom("share-8000", (0.3, 3.0), 1.0).await;
}

/// Zooms in on the board of the timed frame `name` in its window, from its middle at the first zoom
/// to past the last, `notch` of a wheel notch at a time, and holds that every step shows hatching.
/// `GPU_SHOTS` keeps the screenshots.
async fn slow_zoom(name: &str, (first, last): (f64, f64), notch: f64) {
    let dir = tempfile::TempDir::new().unwrap();
    let shots = std::env::var("GPU_SHOTS").map_or(dir.path().to_path_buf(), PathBuf::from);
    let mut frames = board_util::timed_frames();
    frames.retain(|f| f.name == name);
    let f = &frames[0];
    let path = written(dir.path(), "slow.board", &f.board);
    let pilot = Pilot::start().await;
    let mut args = launch_scaled("headless", &[&path], 2.0);
    (args["width"], args["height"]) = (json!(f.width), json!(f.canvas + BARS));
    let (x, y) = centre(&open(&pilot, args).await);
    let mut camera = place(&pilot, f, (first, (0.0, 0.0)), (x, y)).await;
    let middle = (f64::from(f.width) / 2.0, f64::from(f.canvas) / 2.0);
    let mut bare = Vec::new();
    while camera.zoom < last {
        let zoom = shown_at(&pilot, f, camera).await;
        let shot = shots.join(format!("zoom-{zoom:.4}.png"));
        pilot.ok("screenshot", json!({"save_to": shot})).await;
        let share = hatched_share(&shot);
        println!("ZOOM {zoom:.4} hatched={share:.3}");
        if share <= HATCHED_MIN {
            bare.push(zoom);
        }
        let scroll = json!({"target": {"x": x, "y": y}, "dy": -60.0 * notch});
        pilot.ok("scroll", scroll).await;
        camera.zoom_about(middle, 1.1_f64.powf(notch));
    }
    pilot.ok("close", json!({})).await;
    assert!(bare.is_empty(), "no hatching at {bare:?}");
}

/// Times a cross-hatched box pulled by its south-east corner at scale 2, thirty steps up and to the
/// left, each run on a fresh launch. Prints every run and judges none; the app's log says whether
/// a frame was too large to paint.
#[tokio::test]
#[ignore = "records GPU queries; run alone with heavy make pilot-gpu"]
async fn resize_burst() {
    let dir = tempfile::TempDir::new().unwrap();
    // Wheel notches in from the fit of each box: zoom 8, the most, and the most again.
    let mut large = board_util::cross_hatched_box(1);
    let mut e = large.elements().next().unwrap().clone();
    if let Kind::Rect(b) = &mut e.kind {
        (b.at, b.size) = (Point::new(-4000, -4000), Size::new(8000, 8000));
    }
    large.remove(&e.id);
    large.insert(e).unwrap();
    let lone = board_util::cross_hatched_box(1);
    let id = lone.elements().next().unwrap().id.clone();
    let views = [
        ("4000", &lone, 40),
        ("4000", &lone, 60),
        ("8000", &large, 60),
    ];
    let pilot = Pilot::start().await;
    for round in 0..BURSTS {
        for (side, board, notches) in views {
            let path = written(dir.path(), &format!("{side}.board"), board);
            let mut args = launch_scaled("headless", &[&path], 2.0);
            (args["width"], args["height"]) = (json!(1280), json!(766 + BARS));
            let tree = open(&pilot, args).await;
            let (x, y) = centre(&tree);
            let handle = format!("handle-{id}-se");
            let click = json!({"target": {"x": x, "y": y}});
            pilot.ok("click", click).await;
            // The least zoom leaves the larger box's corner just below the canvas.
            let (from, to) = (json!({"x": x, "y": y}), json!({"x": x, "y": y - 100.0}));
            let up =
                json!({"from": from, "to": to, "button": "middle", "steps": 2, "settle_ms": 0});
            pilot.ok("drag", up).await;
            // The pointer holds the box's corner, 4 px inside its handle, while the board grows,
            // then brings it in.
            let tree = pilot.ok("tree", json!({})).await;
            let at = centre_of(&tree, &handle);
            let at = (at.0 - 4.0, at.1 - 4.0);
            let zoom = json!({"target": {"x": at.0, "y": at.1}, "notches": -notches});
            pilot.ok("scroll", zoom).await;
            let from = json!({"x": at.0, "y": at.1});
            let to = json!({"x": x + 200.0, "y": y + 200.0});
            let drag =
                json!({"from": from, "to": to, "button": "middle", "steps": 2, "settle_ms": 0});
            pilot.ok("drag", drag).await;
            let tree = pilot.ok("tree", json!({})).await;
            let at = centre_of(&tree, &handle);
            let cell = format!("resize {side} notches={notches} round={round}");
            let to = (at.0 - 30.0, at.1 - 30.0);
            burst(&pilot, &cell, "left", at, to).await;
            let end = centre_of(&pilot.ok("tree", json!({})).await, &handle);
            let off = (end.0 - to.0).abs().max((end.1 - to.1).abs());
            assert!(off < 2.0, "{cell}: the corner went to {end:?}, not {to:?}");
            if round == 0
                && let Ok(dir) = std::env::var("GPU_SHOTS")
            {
                let shot = Path::new(&dir).join(format!("resize-{side}-{notches}.png"));
                pilot.ok("screenshot", json!({"save_to": shot})).await;
            }
        }
    }
    pilot.ok("close", json!({})).await;
}

/// Launches per frame in the bursts.
const BURSTS: usize = 10;

/// The window's height less the board canvas's, in logical px.
const BARS: i32 = 34;

/// Records one drag of `button` in thirty steps from `from` to `to`, its clocks sampled every
/// 20 ms.
async fn burst(pilot: &Pilot, cell: &str, button: &str, from: (f64, f64), to: (f64, f64)) {
    let sampler = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=pstate,clocks.sm,clocks.mem"])
        .args(["--format=csv,noheader,nounits", "-i", "0", "-lms", "20"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn();
    let mut sampler = Sampler(sampler.unwrap());
    pilot.ok("frames", json!({"action": "start"})).await;
    let pan = json!({"from": {"x": from.0, "y": from.1}, "to": {"x": to.0, "y": to.1},
        "button": button, "steps": 30, "settle_ms": 0});
    pilot.ok("drag", pan).await;
    let report = pilot.ok("frames", json!({"action": "stop"})).await;
    let stdout = sampler.0.stdout.take();
    drop(sampler);
    let mut output = String::new();
    std::io::Read::read_to_string(&mut stdout.unwrap(), &mut output).unwrap();
    let clocks = clocks(&output);
    let fault = unsteady(&report, clocks.as_ref());
    println!(
        "BURST {cell} {} time={} fragments={} {} warnings={}",
        fault.map_or("steady".to_owned(), |why| format!("unsteady ({why})")),
        report["gpu"]["time"],
        report["gpu"]["fragments"],
        clocks.map_or("clocks none".to_owned(), |c| c.summary()),
        report["warnings"]
    );
}

/// Why a burst's `report` and the `clocks` sampled during it are no full record at full clocks,
/// or `None` when they are.
fn unsteady(report: &Value, clocks: Option<&Clocks>) -> Option<String> {
    let Some(clocks) = clocks else {
        return Some("no clock sample".to_owned());
    };
    if clocks.p0 < clocks.samples || clocks.sm[0] < STEADY_SM_MHZ {
        return Some("low clock".to_owned());
    }
    let timed = report["gpu"]["time"]["count"].as_u64().unwrap_or(0);
    if timed < BURST_FRAMES {
        return Some(format!("{timed} frames timed"));
    }
    // These two describe the CPU side; every other warning means a frame or its GPU time is lost.
    let mut warnings = report["warnings"].as_array().into_iter().flatten();
    let lost = warnings.find(|w| *w != "work_exceeds_budget" && *w != "unoptimised_host");
    lost.map(Value::to_string)
}

/// The fewest frames with a GPU time in a full burst: one per step of its pan.
const BURST_FRAMES: u64 = 30;

/// The dev GPU's full SM clock in MHz.
const STEADY_SM_MHZ: u32 = 2730;

/// The clock states nvidia-smi sampled during one run: sample count, P0 count, and the
/// min/median/max SM and memory clocks in MHz.
#[derive(Debug, PartialEq)]
struct Clocks {
    samples: usize,
    p0: usize,
    sm: [u32; 3],
    mem: [u32; 3],
}

/// Reads `pstate, sm, mem` CSV lines, skipping any that do not parse; `None` when none does.
fn clocks(output: &str) -> Option<Clocks> {
    let samples: Vec<(bool, u32, u32)> = output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(',').map(str::trim);
            let (state, sm, mem) = (fields.next()?, fields.next()?, fields.next()?);
            if fields.next().is_some() || !state.starts_with('P') {
                return None;
            }
            Some((state == "P0", sm.parse().ok()?, mem.parse().ok()?))
        })
        .collect();
    if samples.is_empty() {
        return None;
    }
    // The lower median, so an even split between two clock bands judges by the slower one.
    let spread = |mut v: Vec<u32>| {
        v.sort_unstable();
        [v[0], v[(v.len() - 1) / 2], v[v.len() - 1]]
    };
    Some(Clocks {
        samples: samples.len(),
        p0: samples.iter().filter(|s| s.0).count(),
        sm: spread(samples.iter().map(|s| s.1).collect()),
        mem: spread(samples.iter().map(|s| s.2).collect()),
    })
}

/// Whether a run with GPU time `p95` ms sampled at `clocks` counts toward its cell: one at full
/// clocks always does, and one at low clocks only when already within the bound, since lower
/// clocks only lengthen frames of the same work.
fn counts(p95: f64, clocks: &Clocks) -> bool {
    clocks.full() || p95 <= MAX_P95_MS
}

/// The validity word printed with each run.
fn verdict(p95: f64, clocks: &Clocks) -> &'static str {
    match (clocks.full(), counts(p95, clocks)) {
        (true, _) => "valid",
        (false, true) => "valid (low clock, within bound)",
        (false, false) => "invalid",
    }
}

impl Clocks {
    /// Whether the run was measured at full clocks: more than half its samples in P0 and the
    /// median SM clock at least `MIN_SM_MHZ`.
    fn full(&self) -> bool {
        self.p0 * 2 > self.samples && self.sm[1] >= MIN_SM_MHZ
    }

    /// The one-line summary printed with each run.
    fn summary(&self) -> String {
        let [s0, s1, s2] = self.sm;
        let [m0, m1, m2] = self.mem;
        format!(
            "clocks samples={} p0={:.2} sm={s0}/{s1}/{s2}MHz mem={m0}/{m1}/{m2}MHz",
            self.samples,
            self.p0 as f64 / self.samples as f64
        )
    }
}

#[test]
fn clocks_reads_well_formed_p0_lines() {
    let c = clocks("P0, 2805, 10501\nP0, 2790, 10501\nP0, 2820, 10251\n").unwrap();
    assert_eq!(
        c,
        Clocks {
            samples: 3,
            p0: 3,
            sm: [2790, 2805, 2820],
            mem: [10251, 10501, 10501]
        }
    );
    assert!(c.full());
}

#[test]
fn clocks_counts_p0_among_mixed_states() {
    let c = clocks("P0, 2805, 10501\nP2, 2400, 9501\nP8, 210, 405\nP0, 2800, 10501\n").unwrap();
    assert_eq!((c.samples, c.p0), (4, 2));
    assert_eq!(c.sm, [210, 2400, 2805]);
    assert!(!c.full(), "exactly half P0 is not more than half");
}

#[test]
fn clocks_skips_malformed_empty_and_unavailable_lines() {
    let c = clocks("\nP0, 2805\ngarbage\nP0, [N/A], [N/A]\n[N/A], 2805, 10501\nP0, x, 1\n  \nP0, 2805, 10501\n")
        .unwrap();
    assert_eq!((c.samples, c.p0), (1, 1));
}

#[test]
fn clocks_needs_more_than_half_p0() {
    let three_of_five =
        "P0, 2805, 10501\nP0, 2805, 10501\nP0, 2805, 10501\nP2, 2805, 9501\nP2, 2805, 9501\n";
    assert!(clocks(three_of_five).unwrap().full());
    let two_of_four = "P0, 2805, 10501\nP0, 2805, 10501\nP2, 2805, 9501\nP2, 2805, 9501\n";
    assert!(!clocks(two_of_four).unwrap().full());
}

#[test]
fn clocks_needs_the_median_sm_clock_at_the_threshold() {
    let at = |sm: u32| format!("P0, 3000, 10501\nP0, {sm}, 10501\nP0, 100, 10501\n");
    let c = clocks(&at(MIN_SM_MHZ)).unwrap();
    assert_eq!(c.sm[1], MIN_SM_MHZ);
    assert!(c.full());
    assert!(!clocks(&at(MIN_SM_MHZ - 1)).unwrap().full());
}

#[test]
fn clocks_cannot_judge_without_samples() {
    assert_eq!(clocks(""), None);
    assert_eq!(clocks("[N/A], [N/A], [N/A]\n"), None);
}

/// A burst's report with `frames` GPU times and `warnings`.
fn burst_report(frames: u32, warnings: &[&str]) -> Value {
    json!({"gpu": {"time": {"count": frames, "p95_ms": 6.0}}, "warnings": warnings})
}

#[test]
fn a_full_burst_at_full_clocks_is_steady() {
    let clocks = sampled(4, STEADY_SM_MHZ);
    for warnings in [&[][..], &["unoptimised_host", "work_exceeds_budget"]] {
        assert_eq!(unsteady(&burst_report(30, warnings), Some(&clocks)), None);
    }
}

#[test]
fn a_burst_without_full_clocks_is_unsteady() {
    let report = burst_report(30, &[]);
    for clocks in [
        None,
        Some(sampled(3, STEADY_SM_MHZ)),
        Some(sampled(4, STEADY_SM_MHZ - 1)),
    ] {
        assert!(unsteady(&report, clocks.as_ref()).is_some(), "{clocks:?}");
    }
}

#[test]
fn a_burst_with_missing_frames_or_gpu_times_is_unsteady() {
    let clocks = sampled(4, STEADY_SM_MHZ);
    let mut reports = vec![
        burst_report(29, &[]),
        json!({"warnings": []}),
        json!({"gpu": {"fragments": {"count": 33}}, "warnings": []}),
    ];
    reports.extend(
        [
            "gpu_stats_off",
            "gpu_stats_unsupported",
            "gpu_stats_misaligned",
            "gpu_stats_failed",
            "truncated",
            "readback_in_work",
        ]
        .map(|w| burst_report(33, &["work_exceeds_budget", w])),
    );
    for report in reports {
        assert!(unsteady(&report, Some(&clocks)).is_some(), "{report}");
    }
}

/// Samples at the given P0 share and median SM clock, for the counting tests.
fn sampled(p0: usize, sm: u32) -> Clocks {
    Clocks {
        samples: 4,
        p0,
        sm: [sm; 3],
        mem: [10501; 3],
    }
}

#[test]
fn counts_a_low_clock_run_within_the_bound() {
    assert!(counts(0.7, &sampled(0, 210)));
}

#[test]
fn counts_no_low_clock_run_over_the_bound() {
    assert!(!counts(12.4, &sampled(0, 210)));
    assert!(!counts(12.4, &sampled(4, MIN_SM_MHZ - 1)));
}

#[test]
fn counts_a_full_clock_run_over_the_bound() {
    assert!(counts(15.7, &sampled(4, 2730)));
}

#[test]
fn counts_a_low_clock_run_exactly_at_the_bound() {
    assert!(counts(MAX_P95_MS, &sampled(0, 210)));
    assert!(!counts(MAX_P95_MS + 0.001, &sampled(0, 210)));
}

/// Feeds run outcomes (true when a run counts) to the attempt loop and returns how many runs it
/// made and whether it reached three counted ones.
fn attempts(outcomes: &[bool]) -> (usize, bool) {
    let (mut valid, mut invalid, mut made) = (0, 0, 0);
    while wants_run(valid, invalid) {
        if outcomes[made] {
            valid += 1;
        } else {
            invalid += 1;
        }
        made += 1;
    }
    (made, valid == 3)
}

#[test]
fn attempts_stop_at_three_counted_runs() {
    assert_eq!(attempts(&[true; 6]), (3, true));
}

#[test]
fn attempts_retry_up_to_three_uncounted_runs() {
    assert_eq!(
        attempts(&[false, false, false, true, true, true]),
        (6, true)
    );
    assert_eq!(
        attempts(&[true, false, true, false, false, true]),
        (6, true)
    );
}

#[test]
fn attempts_give_up_after_a_fourth_uncounted_run() {
    assert_eq!(attempts(&[false; 6]), (4, false));
    assert_eq!(
        attempts(&[true, false, true, false, false, false]),
        (6, false)
    );
}
