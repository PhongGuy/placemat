//! Board colours on a real canvas: stored colours in light, the dark canvas filter in dark.

mod common;

use common::{
    Pilot, Shot, area, decode, fixture, launch_with, leaves, near, node, pixels, rect, segment,
};
use serde_json::json;

const FILL: [u8; 3] = [0xa5, 0xd8, 0xff];
const FILL_DARK: [u8; 3] = [0x15, 0x41, 0x63];
const INK: [u8; 3] = [0x1e, 0x1e, 0x1e];
const INK_DARK: [u8; 3] = [0xd3, 0xd3, 0xd3];
/// The solid fill is one flat polygon, so its pixels match to within rounding.
const FLAT_TOL: u8 = 2;
/// Glyph stems are solid in their cores; this keeps most antialiased edge pixels out.
const INK_TOL: u8 = 8;

/// The label's footprint holds at most this many pixels per pixel of its ink.
const INK_SHARE: usize = 3;

/// The part of box `b` starting at fractions `(fx, fy)` of its size, `f` of its size across.
fn part(b: (f64, f64, f64, f64), fx: f64, fy: f64, f: f64) -> (f64, f64, f64, f64) {
    (b.0 + b.2 * fx, b.1 + b.3 * fy, b.2 * f, b.3 * f)
}

/// Opens `dark/fill.board` headless in `appearance` and checks the fill and the label ink
/// are `fill` and `ink`, and that the other appearance's colours are absent.
async fn colours_show(appearance: &str, fill: [u8; 3], ink: [u8; 3], absent: [[u8; 3]; 2]) {
    let pilot = Pilot::start().await;
    let dir = tempfile::TempDir::new().unwrap();
    let mut launch = launch_with("headless", &[&fixture("dark/fill.board")]);
    launch["appearance"] = json!(appearance);
    pilot.ok("launch", launch).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    let found = leaves(&tree);
    let shape = found
        .iter()
        .find(|n| segment(n) == "shape-darkFil1")
        .map(|n| rect(n))
        .unwrap_or_else(|| panic!("no shape-darkFil1: {tree}"));
    let path = dir.path().join(format!("colours-{appearance}.png"));
    pilot.ok("screenshot", json!({"save_to": path})).await;
    let shot = decode(&path);

    // A tenth-size box a fifth in from the top-left corner: flat fill that neither the
    // stroke at the edge nor the centred one-word label can reach.
    let corner = part(shape, 0.2, 0.2, 0.1);
    let flat = near(&shot, corner, fill, FLAT_TOL);
    let all = area(&shot, corner);
    assert!(all > 0, "the corner box is on screen: {corner:?}");
    assert!(
        flat * 10 >= all * 9,
        "{appearance}: {flat} of {all} corner pixels are the fill {fill:02x?}"
    );
    assert_eq!(
        near(&shot, corner, absent[0], FLAT_TOL),
        0,
        "{appearance}: no {:02x?} in the fill",
        absent[0]
    );

    // The middle fifth holds the whole label and none of the stroke.
    let middle = part(shape, 0.4, 0.4, 0.2);
    let inked = near(&shot, middle, ink, INK_TOL);
    let footprint = area(&shot, middle) - near(&shot, middle, fill, FLAT_TOL);
    assert!(
        footprint > 0,
        "{appearance}: the label covers some of the middle fill"
    );
    assert!(
        inked * INK_SHARE >= footprint,
        "{appearance}: the label paints {inked} pixels of ink {ink:02x?} over a {footprint}-pixel footprint"
    );
    assert_eq!(
        near(&shot, middle, absent[1], INK_TOL),
        0,
        "{appearance}: no {:02x?} in the label",
        absent[1]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn light_shows_the_stored_fill_and_ink() {
    colours_show("light", FILL, INK, [FILL_DARK, INK_DARK]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn dark_shows_the_filtered_fill_and_light_ink() {
    colours_show("dark", FILL_DARK, INK_DARK, [FILL, INK]).await;
}

/// The WCAG 2 contrast ratio between two colours.
fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let lum = |c: [u8; 3]| {
        let [r, g, b] = c.map(|v| {
            let v = f64::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (hi, lo) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
    (hi + 0.05) / (lo + 0.05)
}

/// The colour most pixels of the logical box `b` have.
fn ground(shot: &Shot, b: (f64, f64, f64, f64)) -> [u8; 3] {
    let mut counts = std::collections::HashMap::new();
    for c in pixels(shot, b) {
        *counts.entry(c).or_insert(0usize) += 1;
    }
    let (c, _) = counts.into_iter().max_by_key(|&(_, n)| n).unwrap();
    c
}

/// Puts the pointer on a banner's Dismiss button in `appearance` and checks that its background
/// changes and that its `text` colour stays readable on it.
async fn a_hovered_banner_button_reads(appearance: &str, text: [u8; 3]) {
    let pilot = Pilot::start().await;
    let dir = tempfile::TempDir::new().unwrap();
    let mut launch = launch_with("headless", &[&fixture("repair/duplicate.board")]);
    launch["appearance"] = json!(appearance);
    pilot.ok("launch", launch).await;
    let id = "board-warnings-dismiss";
    let tree = pilot.ok("tree", json!({"wait_for": {"id": [id]}})).await;
    let button = rect(node(&tree, id));

    let (idle, hovered) = (dir.path().join("idle.png"), dir.path().join("hovered.png"));
    pilot.ok("screenshot", json!({"save_to": idle})).await;
    pilot.ok("hover", json!({"target": {"id": [id]}})).await;
    pilot.ok("screenshot", json!({"save_to": hovered})).await;
    let (idle, hovered) = (decode(&idle), decode(&hovered));

    let (before, after) = (ground(&idle, button), ground(&hovered, button));
    assert_ne!(before, after, "{appearance}: the hover shows");
    let ratio = contrast(after, text);
    assert!(
        ratio >= 4.5,
        "{appearance}: {text:02x?} on {after:02x?} is {ratio:.2}:1"
    );
    // The ratio means something only when the label is really painted in that colour.
    assert!(
        near(&hovered, button, text, INK_TOL) > 0,
        "{appearance}: the label is {text:02x?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hovered_banner_button_reads_in_light() {
    a_hovered_banner_button_reads("light", [0xff, 0xff, 0xff]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hovered_banner_button_reads_in_dark() {
    a_hovered_banner_button_reads("dark", [0x1b, 0x15, 0x30]).await;
}
