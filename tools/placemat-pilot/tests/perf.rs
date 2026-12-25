//! Frame cost of the board canvas on the dev GPU. Not in CI: `heavy make pilot-perf`.

mod common;

use std::path::{Path, PathBuf};

use common::{Pilot, fixture, launch_with, node, rect};
use placemat_core::board::{
    Board, Element, ElementId, Kind, Path as BoardPath, Point, Seed, ZKey, read_file, write,
};
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};

/// Calls `tool` and returns its structured result, or the error as text instead of panicking.
async fn try_ok(pilot: &Pilot, tool: &str, args: Value) -> Result<Value, String> {
    let Value::Object(args) = args else {
        return Err("arguments must be an object".into());
    };
    let params = CallToolRequestParams::new(tool.to_owned()).with_arguments(args);
    match pilot.client.call_tool(params).await {
        Ok(r) if r.is_error != Some(true) => r
            .structured_content
            .ok_or_else(|| format!("{tool}: no content")),
        Ok(r) => Err(format!(
            "{tool}: {:?} {:?}",
            r.structured_content, r.content
        )),
        Err(e) => Err(format!("{tool}: {e}")),
    }
}

/// A pan recorded in session mode: frames are damage stamps there, so only the p95 interval
/// means anything. The tree is read only before the motion, since accesskit lags behind a
/// moving tree; the pan itself uses point targets. A refused launch is retried once at a
/// 60 Hz refresh. Every step reports failure instead of panicking.
async fn session_pan(pilot: &Pilot, board: &Path, scale: f64) -> Result<Value, String> {
    let mut args = launch_with("session", &[board]);
    args["replace"] = json!(true);
    args["scale"] = json!(scale);
    if let Err(first) = try_ok(pilot, "launch", args.clone()).await {
        args["refresh_hz"] = json!(60);
        try_ok(pilot, "launch", args)
            .await
            .map_err(|again| format!("{first}; at 60 Hz: {again}"))?;
    }
    let tree = try_ok(
        pilot,
        "tree",
        json!({"wait_for": {"id": ["board-canvas"]}, "timeout_ms": 30_000}),
    )
    .await?;
    let b = &tree["nodes"]
        .as_array()
        .and_then(|ns| {
            ns.iter().find(|n| {
                n["id"] == json!("board-canvas")
                    || n["path"].as_array().and_then(|p| p.last()) == Some(&json!("board-canvas"))
            })
        })
        .ok_or("no board-canvas in the session tree")?["bounds"];
    let (cx, cy) = (
        b["x"].as_f64().unwrap_or(0.0) + b["w"].as_f64().unwrap_or(0.0) / 2.0,
        b["y"].as_f64().unwrap_or(0.0) + b["h"].as_f64().unwrap_or(0.0) / 2.0,
    );
    try_ok(pilot, "frames", json!({"action": "start"})).await?;
    let (from, to) = (
        json!({"x": cx, "y": cy - 50.0}),
        json!({"x": cx, "y": cy + 50.0}),
    );
    try_ok(
        pilot,
        "drag",
        json!({"from": from, "to": to, "button": "middle", "steps": 100, "settle_ms": 0}),
    )
    .await?;
    try_ok(pilot, "wait", json!({"ms": 300})).await?;
    try_ok(pilot, "frames", json!({"action": "stop"})).await
}

/// The gate: p95 frame work for a 1,000-visible pan, headless, scale 1, a11y off. Most frames of
/// that pan draw nothing, so its median says nothing about the ones that do.
const GATE_MS: f64 = 16.7;

/// The gate: median frame work for the 10,000-shape board's pan from its fitted view, headless,
/// scale 1, a11y off. It keeps the ink-thinning gain from slipping back.
const LARGE_GATE_MS: f64 = 30.0;

fn centre(b: (f64, f64, f64, f64)) -> (f64, f64) {
    (b.0 + b.2 / 2.0, b.1 + b.3 / 2.0)
}

/// Launches `board` (replacing any running app) and returns the host pid and canvas centre.
async fn open(pilot: &Pilot, mode: &str, board: &Path, scale: f64) -> (u64, (f64, f64)) {
    let mut args = launch_with(mode, &[board]);
    args["scale"] = json!(scale);
    args["replace"] = json!(true);
    args["settle_ms"] = json!(20_000);
    let launched = pilot.ok("launch", args).await;
    let tree = pilot
        .ok(
            "tree",
            json!({"wait_for": {"id": ["board"]}, "timeout_ms": 30_000}),
        )
        .await;
    (
        launched["pid"].as_u64().unwrap_or(0),
        centre(rect(node(&tree, "board"))),
    )
}

/// Records the frames of a 100-step, 100 px vertical drag at the canvas centre.
async fn pan(pilot: &Pilot, (cx, cy): (f64, f64), a11y: Option<bool>) -> Value {
    let mut start = json!({"action": "start"});
    if let Some(on) = a11y {
        start["a11y"] = json!(on);
    }
    pilot.ok("frames", start).await;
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

/// Records twenty notches of zoom-out at the canvas centre.
async fn zoom_out(pilot: &Pilot, (cx, cy): (f64, f64)) -> Value {
    pilot.ok("frames", json!({"action": "start"})).await;
    let scroll =
        json!({"target": {"x": cx, "y": cy}, "notches": 20, "notch_ms": 16, "settle_ms": 0});
    pilot.ok("scroll", scroll).await;
    pilot.ok("wait", json!({"ms": 300})).await;
    pilot.ok("frames", json!({"action": "stop"})).await
}

fn median(report: &Value) -> f64 {
    report["work"]["median_ms"].as_f64().unwrap_or(f64::NAN)
}

fn p95(report: &Value) -> f64 {
    report["work"]["p95_ms"].as_f64().unwrap_or(f64::NAN)
}

fn rss_kib(pid: u64) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// Framebuffer memory in MiB that `pid` holds, from `nvidia-smi pmon`, which lists graphics
/// processes too; None without nvidia-smi or a row for the pid.
fn gpu_mib(pid: u64) -> Option<u64> {
    pmon_fb_mib(&nvidia_smi(&["pmon", "-c", "1", "-s", "m"]), pid)
}

/// The `fb` column of `pid`'s row in pmon output, None for a missing row or a `-` value.
fn pmon_fb_mib(pmon: &str, pid: u64) -> Option<u64> {
    // Columns move between driver versions, so find them by name in the first '#' line.
    let header: Vec<&str> = pmon
        .lines()
        .find_map(|l| l.strip_prefix('#'))?
        .split_whitespace()
        .collect();
    let col = |name| header.iter().position(|h| *h == name);
    let (pid_at, fb_at) = (col("pid")?, col("fb")?);
    let row = pmon
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .find(|r| r.get(pid_at).and_then(|p| p.parse().ok()) == Some(pid))?;
    row.get(fb_at)?.parse().ok()
}

fn nvidia_smi(args: &[&str]) -> String {
    std::process::Command::new("nvidia-smi")
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|e| format!("nvidia-smi failed: {e}"))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the dev GPU; run with heavy make pilot-perf"]
async fn board_render_perf() {
    let pilot = Pilot::start().await;
    let (small, large) = (
        fixture("perf/grid-1000.board"),
        fixture("perf/grid-10000.board"),
    );
    println!(
        "PERF gpu {:?}",
        nvidia_smi(&["--query-gpu=name,driver_version", "--format=csv,noheader"])
    );

    let (pid, at) = open(&pilot, "headless", &small, 1.0).await;
    let fitted = rect(node(&pilot.ok("tree", json!({})).await, "shape-g00000"));
    let after_open = gpu_mib(pid);
    let gate = pan(&pilot, at, None).await;
    println!("PERF pan-1000 {gate}");
    println!(
        "PERF gpu-mib pid={pid} after-open={after_open:?} after-pan={:?}",
        gpu_mib(pid)
    );
    // Refit so the a11y pan starts from the gate's view; perf runs on Linux only, hence ctrl.
    pilot.ok("key", json!({"keys": "ctrl-0"})).await;
    let tree = pilot.ok("tree", json!({})).await;
    assert_eq!(
        tree["settled"],
        json!(true),
        "no settled tree after the refit"
    );
    // The pan moved the first box 100 px; a refit puts it back where the open fitted it.
    let refit = rect(node(&tree, "shape-g00000"));
    assert!(
        (refit.0 - fitted.0).abs() < 0.5
            && (refit.1 - fitted.1).abs() < 0.5
            && (refit.2 - fitted.2).abs() < 0.5,
        "ctrl-0 left the first box at {refit:?}, not its fitted {fitted:?}"
    );
    let with_leaves = pan(&pilot, at, Some(true)).await;
    println!("PERF pan-1000-a11y {with_leaves}");
    println!("PERF a11y-delta-ms {}", p95(&with_leaves) - p95(&gate));
    println!("PERF zoom-out-1000 {}", zoom_out(&pilot, at).await);

    let rss_before = rss_kib(pid);
    for notches in [-60, 120, -60] {
        pilot
            .ok(
                "scroll",
                json!({"target": {"x": at.0, "y": at.1}, "notches": notches}),
            )
            .await;
    }
    println!(
        "PERF rss-kib-full-zoom-range before={rss_before:?} after={:?}",
        rss_kib(pid)
    );
    pilot.ok("close", json!({})).await;

    let (_, at) = open(&pilot, "headless", &small, 2.0).await;
    println!("PERF pan-1000-scale-2 {}", pan(&pilot, at, None).await);

    let (_, at) = open(&pilot, "headless", &large, 1.0).await;
    let large_pan = pan(&pilot, at, None).await;
    println!("PERF pan-10000 {large_pan}");
    println!("PERF zoom-out-10000 {}", zoom_out(&pilot, at).await);
    // Refit to the view pan-10000 started from; the a11y pan follows 100 px past it.
    pilot.ok("key", json!({"keys": "ctrl-0"})).await;
    let large_gate = pan(&pilot, at, None).await;
    println!("PERF pan-10000-refit {large_gate}");
    let large_leaves = pan(&pilot, at, Some(true)).await;
    println!("PERF pan-10000-a11y {large_leaves}");
    println!(
        "PERF a11y-delta-10000-ms {}",
        median(&large_leaves) - median(&large_gate)
    );

    match session_pan(&pilot, &small, 1.0).await {
        Ok(report) => println!("PERF pan-1000-session {report}"),
        Err(why) => println!("PERF pan-1000-session failed {why}"),
    }

    assert!(
        p95(&gate) <= GATE_MS,
        "p95 work {} ms over the {GATE_MS} ms gate: {gate}",
        p95(&gate)
    );
    assert!(
        median(&large_pan) <= LARGE_GATE_MS,
        "grid-10000 median work {} ms over the {LARGE_GATE_MS} ms gate: {large_pan}",
        median(&large_pan)
    );
}

/// A Lissajous scribble of `n` points in tenths, `amp` tenths across each way.
fn lissajous(n: usize, amp: f64) -> Vec<Point> {
    (0..n)
        .map(|k| {
            let t = std::f64::consts::TAU * k as f64 / n as f64;
            Point::new(
                (amp * (3.0 * t).sin()).round() as i32,
                (amp * (4.0 * t).sin()).round() as i32,
            )
        })
        .collect()
}

fn ink(i: &str, z: &str, at: (i32, i32), points: Vec<Point>) -> Element {
    Element::new(
        ElementId::new(i).unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new(z).unwrap(),
        Kind::Freedraw(BoardPath::new(Point::new(at.0, at.1), points)),
    )
}

/// `base` (or an empty board) plus `strokes`, written to `dir/name`.
fn board_with(dir: &Path, name: &str, base: Option<&Path>, strokes: Vec<Element>) -> PathBuf {
    let mut board = base.map_or_else(Board::new, |p| read_file(p).unwrap().board);
    for e in strokes {
        board.insert(e).unwrap();
    }
    let path = dir.join(name);
    std::fs::write(&path, write(&board).unwrap()).unwrap();
    path
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the dev GPU; run with heavy make pilot-perf"]
async fn ink_render_perf() {
    let dir = tempfile::TempDir::new().unwrap();
    let grid = fixture("perf/grid-1000.board");
    // The draft stand-in: 10,000 points across the fitted grid, its ink painted every frame.
    let draft = ink("inkDraft", "a2", (1920, 1920), lissajous(10_000, 18_000.0));
    let grid_ink = board_with(dir.path(), "grid-ink.board", Some(&grid), vec![draft]);
    // 200 committed strokes of 100 points, each about 45 px wide at fit, so Full detail.
    let strokes = (0..200)
        .map(|i: i32| {
            let points = (0..100)
                .map(|k: i32| {
                    Point::new(
                        k * 30,
                        (400.0 * (f64::from(k) * 0.2 + f64::from(i)).sin()).round() as i32,
                    )
                })
                .collect();
            ink(
                &format!("k{i:03}"),
                "a1",
                ((i % 20) * 400, (i / 20) * 300),
                points,
            )
        })
        .collect();
    let ink_200 = board_with(dir.path(), "ink-200.board", None, strokes);
    let pilot = Pilot::start().await;
    println!(
        "PERF ink gpu {:?}",
        nvidia_smi(&["--query-gpu=name,driver_version", "--format=csv,noheader"])
    );
    for (name, board) in [
        ("grid-1000", &grid),
        ("grid-ink", &grid_ink),
        ("ink-200", &ink_200),
    ] {
        let (_, at) = open(&pilot, "headless", board, 2.0).await;
        let report = pan(&pilot, at, None).await;
        assert!(
            median(&report).is_finite(),
            "{name}: no work median in {report}"
        );
        println!("PERF ink pan-{name}-scale-2 {report}");
        match session_pan(&pilot, board, 2.0).await {
            Ok(r) => println!("PERF ink pan-{name}-session-scale-2 {r}"),
            Err(why) => println!("PERF ink pan-{name}-session-scale-2 failed {why}"),
        }
    }
    pilot.ok("close", json!({})).await;
}

/// GPU and resident memory after a realistic session on the hand board: fit to 8x and back
/// about the hand text, four notches at a time, resting past the settle delay after each group.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the dev GPU; run with heavy make pilot-perf"]
async fn hand_atlas_session() {
    let pilot = Pilot::start().await;
    for scale in [1.0, 2.0] {
        let (pid, _) = open(&pilot, "headless", &fixture("hand/text.board"), scale).await;
        let tree = pilot.ok("tree", json!({})).await;
        let hand = rect(node(&tree, "shape-handTxt1"));
        let at = json!({"x": hand.0 + hand.2 / 4.0, "y": hand.1 + hand.3 / 2.0});
        let (gpu_fit, rss_fit) = (gpu_mib(pid), rss_kib(pid));
        // 22 notches of 1.1 is 8.1x.
        for sign in [-1, 1] {
            for group in [4, 4, 4, 4, 4, 2] {
                let notches = sign * group;
                let scroll =
                    json!({"target": at, "notches": notches, "notch_ms": 16, "settle_ms": 0});
                pilot.ok("scroll", scroll).await;
                pilot.ok("wait", json!({"ms": 300})).await;
            }
        }
        println!(
            "PERF hand-atlas scale={scale} pid={pid} gpu-mib fit={gpu_fit:?} after={:?} rss-kib fit={rss_fit:?} after={:?}",
            gpu_mib(pid),
            rss_kib(pid)
        );
    }
    pilot.ok("close", json!({})).await;
}

/// Captured from `nvidia-smi pmon -c 1 -s m` on driver 620.73.04, plus a row with no value.
const PMON_SAMPLE: &str = "\
# gpu         pid   type     fb   ccpm    command
# Idx           #    C/G     MB     MB    name
    0        885     G     59      0    Xorg
    0       1088   C+G     83      0    kwin_wayland
    0       1218     G      5      0    Xwayland
    0     142908     G    207      0    plasmashell
    0     444366     G      -      -    placemat
";

#[test]
fn pmon_reads_the_fb_column_of_the_pids_row() {
    assert_eq!(pmon_fb_mib(PMON_SAMPLE, 142908), Some(207));
    assert_eq!(pmon_fb_mib(PMON_SAMPLE, 1088), Some(83));
}

#[test]
fn pmon_has_no_figure_for_a_missing_row_or_a_dash() {
    assert_eq!(pmon_fb_mib(PMON_SAMPLE, 4242), None);
    assert_eq!(pmon_fb_mib(PMON_SAMPLE, 444366), None);
    assert_eq!(pmon_fb_mib("nvidia-smi failed: not found", 885), None);
}
