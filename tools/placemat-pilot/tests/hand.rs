//! The hand font on a real canvas: hand text measures apart from plain text, its ink stays
//! inside the measured box at fit and between size steps, and a box label paints, in light
//! and dark.

mod common;

use std::path::Path;

use common::{Pilot, decode, fixture, launch_with, leaves, near, node, rect, segment};
use serde_json::{Value, json};

const INK: [u8; 3] = [0x1e, 0x1e, 0x1e];
const INK_DARK: [u8; 3] = [0xd3, 0xd3, 0xd3];
/// Glyph stems are solid in their cores; this keeps most antialiased edge pixels out.
const INK_TOL: u8 = 8;
/// Where the stray-ink strip starts past the measured right edge, and its width, logical px.
const SLACK: f64 = 2.0;
const STRIP: f64 = 24.0;
/// Longer than the app's 150 ms settle delay, so the shot shows the settled raster.
const SETTLE_WAIT_MS: u64 = 300;
/// The hand text's world size in the fixture, and its world y gap to the normal text.
const HAND_SIZE: f64 = 40.0;
const TEXT_GAP: f64 = 100.0;
/// The box's world size in the fixture.
const BOX_W: f64 = 400.0;
const BOX_H: f64 = 120.0;

/// Checks the current screen: hand and normal text measure apart and the hand ink stays
/// inside its measured box.
async fn check(pilot: &Pilot, shot: &Path, ink: [u8; 3]) -> Value {
    let tree = pilot.ok("tree", json!({})).await;
    let found = leaves(&tree);
    let by = |id: &str| -> &Value {
        found
            .iter()
            .find(|n| segment(n) == id)
            .copied()
            .unwrap_or_else(|| panic!("no {id}: {tree}"))
    };
    let hand = rect(by("shape-handTxt1"));
    let normal = rect(by("shape-normTxt1"));
    assert!(
        (hand.2 - normal.2).abs() > 2.0,
        "hand text measures in its own face: hand {} vs normal {}",
        hand.2,
        normal.2
    );
    pilot.ok("screenshot", json!({"save_to": shot})).await;
    let img = decode(shot);
    let inside = near(&img, hand, ink, INK_TOL);
    let past = near(
        &img,
        (hand.0 + hand.2 + SLACK, hand.1, STRIP, hand.3),
        ink,
        INK_TOL,
    );
    assert!(inside >= 50, "hand text paints: {inside} ink pixels");
    assert!(past <= 2, "ink past the measured right edge: {past} pixels");
    tree
}

/// Checks the current screen: the box is wholly on screen at `zoom` and its centred label
/// paints.
async fn label_paints(pilot: &Pilot, shot: &Path, ink: [u8; 3], zoom: f64) {
    let tree = pilot.ok("tree", json!({})).await;
    let boxed = rect(node(&tree, "shape-handBox1"));
    assert!(
        boxed.2 >= BOX_W * zoom && boxed.3 >= BOX_H * zoom,
        "the box is wholly on screen: {boxed:?} at zoom {zoom}"
    );
    pilot.ok("screenshot", json!({"save_to": shot})).await;
    let img = decode(shot);
    let middle = (
        boxed.0 + boxed.2 * 0.1,
        boxed.1 + boxed.3 * 0.25,
        boxed.2 * 0.8,
        boxed.3 * 0.5,
    );
    let label = near(&img, middle, ink, INK_TOL);
    assert!(label >= 50, "the box label paints: {label} ink pixels");
}

/// How far `size_px` sits from the midpoint between two steps of the old quarter-octave snap,
/// in steps; the sizes nearest that midpoint are the ones the snap rounded furthest.
fn off_mid(size_px: f64) -> f64 {
    ((4.0 * size_px.log2()).fract() - 0.5).abs()
}

async fn hand_shows(appearance: &str, ink: [u8; 3]) {
    let pilot = Pilot::start().await;
    let dir = tempfile::TempDir::new().unwrap();
    let mut launch = launch_with("headless", &[&fixture("hand/text.board")]);
    launch["appearance"] = json!(appearance);
    pilot.ok("launch", launch).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    pilot.ok("wait", json!({"ms": SETTLE_WAIT_MS})).await;
    let fit = check(
        &pilot,
        &dir.path().join(format!("hand-{appearance}-fit.png")),
        ink,
    )
    .await;
    let zoom_of = |tree: &Value| {
        let (hand, normal) = (
            rect(node(tree, "shape-handTxt1")),
            rect(node(tree, "shape-normTxt1")),
        );
        (normal.1 - hand.1) / TEXT_GAP
    };
    let shot = dir.path().join(format!("hand-{appearance}-fit-label.png"));
    label_paints(&pilot, &shot, ink, zoom_of(&fit)).await;

    // The zoom from the two texts' world gap; pick the whole-notch zoom (1.1 per notch) that
    // puts the hand text at a size the old quarter-octave snap rounded furthest, about its
    // left edge.
    let hand = rect(node(&fit, "shape-handTxt1"));
    let zoom = zoom_of(&fit);
    let k = (-4..=3)
        .filter(|k| *k != 0)
        .min_by(|a, b| {
            let off = |k: i32| off_mid(HAND_SIZE * zoom * 1.1f64.powi(k));
            off(*a).total_cmp(&off(*b))
        })
        .unwrap();
    let canvas = rect(node(&fit, "board"));
    let right = hand.0 + hand.2 * 1.1f64.powi(k) + SLACK + STRIP;
    assert!(
        right <= canvas.0 + canvas.2,
        "the zoomed strip stays on the canvas: {right}"
    );
    pilot
        .ok(
            "scroll",
            json!({"target": {"x": hand.0, "y": hand.1 + hand.3 / 2.0}, "notches": -k}),
        )
        .await;
    pilot.ok("wait", json!({"ms": SETTLE_WAIT_MS})).await;
    let mid = check(
        &pilot,
        &dir.path().join(format!("hand-{appearance}-mid.png")),
        ink,
    )
    .await;
    let size = HAND_SIZE * zoom_of(&mid);
    assert!(
        off_mid(size) <= 0.2,
        "{size} px is near midway between steps"
    );

    // Zoomed in, the box runs off the window's bottom; a middle drag centres it on the canvas
    // at the same zoom, so its label is checked between steps too.
    let canvas = rect(node(&mid, "board"));
    let boxed = rect(node(&mid, "shape-handBox1"));
    let (from_x, from_y) = (canvas.0 + canvas.2 / 2.0, canvas.1 + canvas.3 / 2.0);
    let to_x = from_x + from_x - (boxed.0 + BOX_W * zoom_of(&mid) / 2.0);
    let to_y = from_y + from_y - (boxed.1 + BOX_H * zoom_of(&mid) / 2.0);
    pilot
        .ok(
            "drag",
            json!({"from": {"x": from_x, "y": from_y}, "to": {"x": to_x, "y": to_y}, "button": "middle"}),
        )
        .await;
    pilot.ok("wait", json!({"ms": SETTLE_WAIT_MS})).await;
    let shot = dir.path().join(format!("hand-{appearance}-mid-label.png"));
    label_paints(&pilot, &shot, ink, zoom_of(&mid)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hand_text_and_labels_show_in_the_hand_face_in_light() {
    hand_shows("light", INK).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hand_text_and_labels_show_in_the_hand_face_in_dark() {
    hand_shows("dark", INK_DARK).await;
}
