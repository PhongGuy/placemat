//! The text overlay against the canvas: at each zoom its glyphs start and sit on the canvas's
//! device pixels, and every wheel over it zooms or pans the board.

mod common;

use common::{Pilot, Shot, WINDOW_W, decode, find_node, fixture, launch_with, node, rect};
use serde_json::{Value, json};

const INK: [u8; 3] = [0x1e, 0x1e, 0x1e];
const INK_TOL: u8 = 8;
/// Past the app's 150 ms settle delay, so shots show the settled raster.
const SETTLE_WAIT_MS: u64 = 300;
/// The fixture's world y gap between its two texts, which gives the fit zoom.
const TEXT_GAP: f64 = 100.0;
const ZOOMS: [f64; 4] = [0.5, 1.0, 1.5, 4.0];
/// The right share of the text left out of the ink search, so the caret never counts.
const CARET_MARGIN: f64 = 0.2;

type Bx = (f64, f64, f64, f64);

/// Ink's leftmost column, rightmost column and lowest row (the baseline: no descenders), in
/// device px, within the left `keep` share of `b` grown by 2 px.
fn ink(shot: &Shot, b: Bx, keep: f64) -> Option<(u32, u32, u32)> {
    let s = f64::from(shot.width) / WINDOW_W;
    let (x0, y0) = (
        ((b.0 - 2.0) * s).max(0.0) as u32,
        ((b.1 - 2.0) * s).max(0.0) as u32,
    );
    let x1 = (((b.0 + b.2 * keep + 2.0) * s) as u32).min(shot.width);
    let y1 = (((b.1 + b.3 + 2.0) * s) as u32).min(shot.height);
    let mut e: Option<(u32, u32, u32)> = None;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = y as usize * shot.line + x as usize * shot.samples;
            if shot.data[i..i + 3]
                .iter()
                .zip(INK)
                .all(|(&a, b)| a.abs_diff(b) <= INK_TOL)
            {
                let v = e.get_or_insert((x, x, y));
                *v = (v.0.min(x), v.1.max(x), v.2.max(y));
            }
        }
    }
    e
}

struct Step {
    zoom: f64,
    notches: i32,
    leaf: Bx,
    canvas: (u32, u32, u32),
}

async fn settle(pilot: &Pilot) {
    pilot.ok("wait", json!({"ms": SETTLE_WAIT_MS})).await;
}

async fn tree(pilot: &Pilot) -> Value {
    pilot.ok("tree", json!({})).await
}

async fn shot(pilot: &Pilot, dir: &tempfile::TempDir, name: &str) -> Shot {
    let path = dir.path().join(format!("{name}.png"));
    pilot.ok("screenshot", json!({"save_to": path})).await;
    decode(&path)
}

/// Opens the fixture in light (dark's panels match INK); returns the leaf's box, the fit zoom
/// and a point just inside the text's left edge.
async fn start(pilot: &Pilot, leaf: &str) -> (Bx, f64, Value) {
    let mut launch = launch_with("headless", &[&fixture("hand/text.board")]);
    launch["appearance"] = json!("light");
    pilot.ok("launch", launch).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    settle(pilot).await;
    let fit = tree(pilot).await;
    let b = rect(node(&fit, leaf));
    let zoom =
        (rect(node(&fit, "shape-normTxt1")).1 - rect(node(&fit, "shape-handTxt1")).1) / TEXT_GAP;
    (b, zoom, json!({"x": b.0 + 2.0, "y": b.1 + b.3 / 2.0}))
}

/// A shift-wheel over the overlay moves it, so the board panned rather than the input.
async fn pans(pilot: &Pilot, at: &Value, what: &str) {
    let before = rect(node(&tree(pilot).await, "text-editor"));
    pilot
        .ok(
            "scroll",
            json!({"target": at, "notches": 2, "modifiers": ["shift"]}),
        )
        .await;
    let after = rect(node(&tree(pilot).await, "text-editor"));
    assert!(
        (after.0 - before.0).abs() + (after.1 - before.1).abs() > 10.0,
        "{what}: {before:?} -> {after:?}"
    );
}

async fn spike(leaf: &str) {
    let dir = tempfile::TempDir::new().unwrap();
    let pilot = Pilot::start().await;
    let (_, mut zoom, at) = start(&pilot, leaf).await;

    // Canvas pass: the text as the canvas paints it at each zoom; every step turns about `at`.
    let mut steps = Vec::new();
    for target in ZOOMS {
        let notches = ((target / zoom).ln() / 1.1f64.ln()).round() as i32;
        if notches != 0 {
            pilot
                .ok("scroll", json!({"target": at, "notches": -notches}))
                .await;
        }
        settle(&pilot).await;
        zoom *= 1.1f64.powi(notches);
        let b = rect(node(&tree(&pilot).await, leaf));
        let s = shot(&pilot, &dir, &format!("canvas-{target}")).await;
        let canvas =
            ink(&s, b, 1.0 - CARET_MARGIN).unwrap_or_else(|| panic!("no canvas ink at {zoom}"));
        steps.push(Step {
            zoom,
            notches,
            leaf: b,
            canvas,
        });
    }

    // Overlay pass: back to the same fit, open the editor, replay the steps over the overlay.
    pilot.ok("key", json!({"keys": "ctrl-0"})).await;
    settle(&pilot).await;
    pilot.ok("click", json!({"target": at, "count": 2})).await;
    pilot.ok("key", json!({"keys": "end"})).await;
    let open = tree(&pilot).await;
    assert_eq!(
        node(&open, "text-editor")["name"],
        json!("Edit text"),
        "{open}"
    );
    assert!(
        find_node(&open, leaf).is_none(),
        "the edited text leaves the canvas: {open}"
    );
    let mut typed = false;
    for s in &steps {
        if s.notches != 0 {
            pilot
                .ok("scroll", json!({"target": at, "notches": -s.notches}))
                .await;
        }
        settle(&pilot).await;
        let overlay = rect(node(&tree(&pilot).await, "text-editor"));
        // Only a text the window shows whole, still untyped, has a comparable width; the wheel
        // zoomed the board. The box runs past the text by the caret, a device pixel and the
        // kit's 10 px scroll margin.
        if !typed && s.leaf.0 + s.leaf.2 < WINDOW_W - 1.0 {
            assert!(
                (overlay.2 - s.leaf.2 - 12.0).abs() <= 3.0,
                "zoom {}: {overlay:?} vs {:?}",
                s.zoom,
                s.leaf
            );
        }
        let o = ink(
            &shot(&pilot, &dir, &format!("overlay-{}", s.zoom)).await,
            s.leaf,
            1.0 - CARET_MARGIN,
        )
        .unwrap_or_else(|| panic!("no overlay ink at {}", s.zoom));
        let (dl, db) = (
            i64::from(o.0) - i64::from(s.canvas.0),
            i64::from(o.2) - i64::from(s.canvas.2),
        );
        eprintln!("SPIKE {leaf} zoom={:.3} dleft={dl} dbottom={db}", s.zoom);
        if (s.zoom - 1.5).abs() < 0.08 {
            assert!(
                dl.abs() <= 1 && db.abs() <= 1,
                "{leaf} at {}: dleft {dl}, dbottom {db}",
                s.zoom
            );
            // Typing at the line's end must not let the kit's autoscroll shift the text left.
            pilot.ok("type", json!({"text": "xx"})).await;
            typed = true;
            settle(&pilot).await;
            let t = ink(
                &shot(&pilot, &dir, "typed").await,
                s.leaf,
                1.0 - CARET_MARGIN,
            )
            .unwrap();
            assert!(
                (i64::from(t.0) - i64::from(s.canvas.0)).abs() <= 1,
                "{leaf}: typed left {} vs {}",
                t.0,
                s.canvas.0
            );
        }
    }
    pans(&pilot, &at, leaf).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_overlay_sits_on_the_canvas_text_in_inter() {
    spike("shape-normTxt1").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_overlay_sits_on_the_canvas_text_in_the_hand_face() {
    spike("shape-handTxt1").await;
}

/// Typing needs the board keys fenced off: unfenced, "l" picks Line and "d" picks Diamond.
#[tokio::test(flavor = "multi_thread")]
async fn the_wheel_pans_and_zooms_over_typed_hello_world_in_inter() {
    let pilot = Pilot::start().await;
    let (_, _, at) = start(&pilot, "shape-normTxt1").await;
    pilot.ok("click", json!({"target": at, "count": 2})).await;
    pilot.ok("type", json!({"text": "hello world"})).await;
    settle(&pilot).await;
    let before = rect(node(&tree(&pilot).await, "text-editor"));
    pilot
        .ok("scroll", json!({"target": at, "notches": -2}))
        .await;
    let after = rect(node(&tree(&pilot).await, "text-editor"));
    assert!(
        after.2 > before.2 + 10.0,
        "the wheel zoomed the board: {before:?} -> {after:?}"
    );
    pans(&pilot, &at, "hello world").await;
    // The committed leaf is named by its text, so every typed key must have reached it.
    pilot.ok("key", json!({"keys": "escape"})).await;
    let done = tree(&pilot).await;
    assert_eq!(
        node(&done, "shape-normTxt1")["name"],
        json!("hello world"),
        "{done}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_decomposed_accent_string_never_touches_its_box_edge() {
    let dir = tempfile::TempDir::new().unwrap();
    let pilot = Pilot::start().await;
    let (_, zoom, at) = start(&pilot, "shape-handTxt1").await;
    // At the fit zoom the typed run outgrows the window, whose edge would clip the ink instead.
    let notches = (zoom.recip().ln() / 1.1f64.ln()).round() as i32;
    pilot
        .ok("scroll", json!({"target": at, "notches": -notches}))
        .await;
    settle(&pilot).await;
    pilot.ok("click", json!({"target": at, "count": 2})).await;
    pilot
        .ok("type", json!({"text": "e\u{301}".repeat(24)}))
        .await;
    pilot.ok("key", json!({"keys": "home"})).await;
    settle(&pilot).await;
    let b = rect(node(&tree(&pilot).await, "text-editor"));
    let s = shot(&pilot, &dir, "accents").await;
    let scale = f64::from(s.width) / WINDOW_W;
    let right = ink(&s, b, 1.0).expect("accent ink").1;
    // A box sized from the measure alone clips the shaped run, so ink reaches its right edge.
    assert!(
        f64::from(right) + 1.0 < (b.0 + b.2) * scale,
        "ink to {right} in {b:?} at {scale}"
    );
}
