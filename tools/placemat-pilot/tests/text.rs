//! Text editing through the window: any script typed into a new text, labels by double-click
//! and Enter, the caps, the board keys standing down, input-method cancel and click-away, and
//! the label hidden under the editor in light and dark at zoom 1 and 2, and a multi-line label
//! shot on the canvas and under the editor.

mod common;

use std::path::{Path, PathBuf};

use common::text::{boxes, centre, edit, editing, empty_spot, launched, saved};
use common::{Shot, WINDOW_W, decode, find_node, near, node, rect};
use placemat_core::board::{ElementId, Kind, Size, load};
use serde_json::json;

const CAPS: &str = "Text can hold at most 16 lines of 256 characters";
const INK: [u8; 3] = [0x1e, 0x1e, 0x1e];
const INK_DARK: [u8; 3] = [0xd3, 0xd3, 0xd3];
const INK_TOL: u8 = 8;

fn texts(path: &std::path::Path) -> Vec<String> {
    let board = load(&std::fs::read(path).unwrap()).unwrap().board;
    board
        .paint_order()
        .filter_map(|e| match &e.kind {
            Kind::Text(t) => Some(t.content.clone()),
            _ => None,
        })
        .collect()
}

/// The leftmost and rightmost logical x in the logical box `b` holding a pixel within `tol`
/// of `ink`.
fn ink_span(shot: &Shot, b: (f64, f64, f64, f64), ink: [u8; 3], tol: u8) -> Option<(f64, f64)> {
    let s = f64::from(shot.width) / WINDOW_W;
    let (x0, x1) = (
        (b.0 * s).max(0.0) as u32,
        (((b.0 + b.2) * s) as u32).min(shot.width),
    );
    let (y0, y1) = (
        (b.1 * s).max(0.0) as u32,
        (((b.1 + b.3) * s) as u32).min(shot.height),
    );
    let inked = |x: u32| {
        (y0..y1).any(|y| {
            let i = y as usize * shot.line + x as usize * shot.samples;
            shot.data[i..i + 3]
                .iter()
                .zip(ink)
                .all(|(&a, b)| a.abs_diff(b) <= tol)
        })
    };
    let left = (x0..x1).find(|&x| inked(x))?;
    let right = (x0..x1).rev().find(|&x| inked(x))?;
    Some((f64::from(left) / s, f64::from(right) / s))
}

/// Pixels in the middle half of the logical box `b` that stand out from its background,
/// sampled just inside its top-left corner: the marks an icon paints on a button.
fn marks(shot: &Shot, b: (f64, f64, f64, f64)) -> usize {
    let s = f64::from(shot.width) / WINDOW_W;
    let at = |x: f64, y: f64| {
        let i = (y * s) as usize * shot.line + (x * s) as usize * shot.samples;
        &shot.data[i..i + 3]
    };
    let bg = at(b.0 + 3.0, b.1 + 3.0);
    let (x0, y0) = (b.0 + b.2 / 4.0, b.1 + b.3 / 4.0);
    let mut n = 0;
    for dy in 0..(b.3 / 2.0 * s) as usize {
        for dx in 0..(b.2 / 2.0 * s) as usize {
            let px = at(x0 + dx as f64 / s, y0 + dy as f64 / s);
            if px.iter().zip(bg).any(|(&a, &b)| a.abs_diff(b) > 64) {
                n += 1;
            }
        }
    }
    n
}

/// Where a scenario's screenshots go: `PLACEMAT_QA_DIR` when set, so a run can keep them,
/// else the scenario's own temporary directory.
fn shots(dir: &Path) -> PathBuf {
    std::env::var_os("PLACEMAT_QA_DIR").map_or_else(|| dir.to_owned(), PathBuf::from)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_text_tool_types_any_script_byte_for_byte() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(None), None).await;
    let spot = empty_spot(&pilot, 0.0).await;
    pilot.ok("click", json!({"target": spot})).await;
    pilot.ok("key", json!({"keys": "t"})).await;
    pilot.ok("click", json!({"target": spot})).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["text-editor"]}}))
        .await;
    assert_eq!(node(&tree, "text-editor")["name"], json!("Edit text"));
    pilot.ok("type", json!({"text": "rd日本"})).await;
    pilot.ok("key", json!({"keys": "escape"})).await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(texts(&path), ["rd日本"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_text_tool_button_shows_its_icon_and_turns_on_with_t() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, _) = launched(dir.path(), &boxes(None), None).await;
    pilot.ok("key", json!({"keys": "t"})).await;
    let tree = pilot.ok("tree", json!({})).await;
    let button = node(&tree, "tool-text");
    assert_eq!(button["checked"], json!(true), "{button}");
    let shot = dir.path().join("toolbar.png");
    pilot.ok("screenshot", json!({"save_to": shot})).await;
    assert!(
        marks(&decode(&shot), rect(button)) >= 10,
        "the text tool's icon paints nothing"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn board_redo_stands_down_while_the_editor_has_the_keys() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, _) = launched(dir.path(), &boxes(None), None).await;
    let tree = pilot.ok("tree", json!({})).await;
    pilot
        .ok(
            "click",
            json!({"target": centre(rect(node(&tree, "shape-r2")))}),
        )
        .await;
    pilot.ok("key", json!({"keys": "delete"})).await;
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    edit(&pilot, "shape-r1").await;
    pilot.ok("key", json!({"keys": "ctrl-shift-z"})).await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(
        find_node(&tree, "shape-r2").is_some(),
        "redo reached the board: {tree}"
    );
    assert!(find_node(&tree, "text-editor").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn board_undo_stands_down_while_the_editor_has_the_keys() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(Some("Old")), None).await;
    let tree = pilot.ok("tree", json!({})).await;
    pilot
        .ok(
            "click",
            json!({"target": centre(rect(node(&tree, "shape-r2")))}),
        )
        .await;
    pilot.ok("key", json!({"keys": "delete"})).await;
    edit(&pilot, "shape-r1").await;
    pilot.ok("type", json!({"text": "x"})).await;
    // The first Ctrl+Z takes back the typing; the second finds the editor's history empty and
    // must stop there, not undo the delete underneath.
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(
        find_node(&tree, "shape-r2").is_none(),
        "undo reached the board: {tree}"
    );
    assert!(find_node(&tree, "text-editor").is_some(), "{tree}");
    pilot.ok("key", json!({"keys": "escape"})).await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(saved(&path, "r1"), Some("Old".to_owned()));
    assert_eq!(saved(&path, "r2"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_past_the_cap_is_refused_and_its_text_kept() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(None), None).await;
    edit(&pilot, "shape-r1").await;
    assert_eq!(
        node(&pilot.ok("tree", json!({})).await, "text-editor")["name"],
        json!("Label of rectangle")
    );
    pilot.ok("type", json!({"text": "x".repeat(257)})).await;
    pilot.ok("key", json!({"keys": "escape"})).await;
    let tree = pilot.ok("tree", json!({})).await;
    assert_eq!(
        node(&tree, "board-edit-error")["name"],
        json!(CAPS),
        "{tree}"
    );
    assert!(find_node(&tree, "text-editor").is_some());
    pilot.ok("key", json!({"keys": "backspace"})).await;
    pilot.ok("key", json!({"keys": "escape"})).await;
    assert!(!editing(&pilot).await);
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(saved(&path, "r1"), Some("x".repeat(256)));
}

#[tokio::test(flavor = "multi_thread")]
async fn enter_labels_the_selected_box() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(None), None).await;
    let tree = pilot.ok("tree", json!({})).await;
    pilot
        .ok(
            "click",
            json!({"target": centre(rect(node(&tree, "shape-r2")))}),
        )
        .await;
    pilot.ok("key", json!({"keys": "enter"})).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["text-editor"]}}))
        .await;
    pilot.ok("type", json!({"text": "Go"})).await;
    pilot.ok("key", json!({"keys": "escape"})).await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(saved(&path, "r2").as_deref(), Some("Go"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_input_method_cancel_keeps_the_editor_and_a_click_away_commits_the_preedit() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(None), None).await;
    pilot
        .ok("click", json!({"target": {"id": ["tool-text"]}}))
        .await;
    pilot
        .ok("click", json!({"target": empty_spot(&pilot, 0.0).await}))
        .await;
    pilot.ok("compose", json!({"text": "かな"})).await;
    let cancelled = pilot.ok("compose", json!({"end": "cancel"})).await;
    assert_eq!(cancelled["composing"], json!(false), "{cancelled}");
    assert!(editing(&pilot).await, "an empty preedit is not Escape");
    pilot.ok("type", json!({"text": "a"})).await;
    pilot.ok("compose", json!({"text": "日本"})).await;
    pilot
        .ok("click", json!({"target": empty_spot(&pilot, -300.0).await}))
        .await;
    assert!(!editing(&pilot).await);
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(
        texts(&path),
        ["a日本"],
        "the click away made no second text"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_middle_press_on_the_editor_keeps_the_session() {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, path) = launched(dir.path(), &boxes(None), None).await;
    edit(&pilot, "shape-r1").await;
    pilot.ok("type", json!({"text": "Plan"})).await;
    let tree = pilot.ok("tree", json!({})).await;
    let inside = centre(rect(node(&tree, "text-editor")));
    pilot
        .ok("click", json!({"target": inside, "button": "middle"}))
        .await;
    assert!(editing(&pilot).await, "the middle press reached the board");
    pilot.ok("key", json!({"keys": "escape"})).await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    assert_eq!(saved(&path, "r1").as_deref(), Some("Plan"));
}

/// At zoom 1 and 2, edits r1's long label down to "Zz": the overlay paints, no canvas ink is
/// left in the old label's band left of the overlay, and the box's left outline still paints.
async fn label_hides_under_the_editor(appearance: &str, ink: [u8; 3]) {
    let dir = tempfile::TempDir::new().unwrap();
    let (pilot, _) = launched(dir.path(), &boxes(Some("Wide old label")), Some(appearance)).await;
    let fit = rect(node(&pilot.ok("tree", json!({})).await, "shape-r1"));
    let mut zoom = fit.2 / 300.0;
    for target in [1.0f64, 2.0] {
        let notches = ((target / zoom).ln() / 1.1f64.ln()).round() as i32;
        let r1 = rect(node(&pilot.ok("tree", json!({})).await, "shape-r1"));
        if notches != 0 {
            pilot
                .ok("scroll", json!({"target": centre(r1), "notches": -notches}))
                .await;
        }
        zoom *= 1.1f64.powi(notches);
        pilot.ok("wait", json!({"ms": 300})).await;
        edit(&pilot, "shape-r1").await;
        pilot.ok("type", json!({"text": "Zz"})).await;
        let tree = pilot.ok("tree", json!({})).await;
        let (ed, r1) = (
            rect(node(&tree, "text-editor")),
            rect(node(&tree, "shape-r1")),
        );
        let shot = shots(dir.path()).join(format!("label-{appearance}-{target}.png"));
        pilot.ok("screenshot", json!({"save_to": shot})).await;
        eprintln!("SHOT {}", shot.display());
        let img = decode(&shot);
        assert!(
            near(&img, ed, ink, INK_TOL) >= 10,
            "the overlay paints at zoom {zoom}"
        );
        let left = r1.0 + 0.15 * r1.2;
        let band = (left, ed.1, ed.0 - 4.0 - left, ed.3);
        assert!(
            near(&img, band, ink, INK_TOL) <= 2,
            "the old label shows at zoom {zoom}"
        );
        // The shape stays: its rough left edge wobbles a few pixels around the box's edge.
        let outline = (r1.0 - 6.0, r1.1 + 0.25 * r1.3, 12.0, 0.5 * r1.3);
        assert!(
            near(&img, outline, ink, INK_TOL) >= 10,
            "the outline is gone at zoom {zoom}"
        );
        pilot.ok("key", json!({"keys": "escape"})).await;
        pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_label_hides_under_the_editor_in_light() {
    label_hides_under_the_editor("light", INK).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_label_hides_under_the_editor_in_dark() {
    label_hides_under_the_editor("dark", INK_DARK).await;
}

/// A twelve-line label shot on the canvas, then under the editor with the caret at its end,
/// so the overlay's whole-pixel line pitch can be compared against the canvas's line by line.
#[tokio::test(flavor = "multi_thread")]
async fn a_multi_line_label_is_shot_on_the_canvas_and_under_the_editor() {
    let dir = tempfile::TempDir::new().unwrap();
    let label = (1..=12)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut board = boxes(Some(&label));
    let mut r1 = board.remove(&ElementId::new("r1").unwrap()).unwrap();
    if let Kind::Rect(b) = &mut r1.kind {
        b.size = Size::new(300, 340);
    }
    board.insert(r1).unwrap();
    let (pilot, _) = launched(dir.path(), &board, Some("light")).await;
    pilot.ok("wait", json!({"ms": 300})).await;
    let canvas = shots(dir.path()).join("label-multiline-canvas.png");
    pilot.ok("screenshot", json!({"save_to": canvas})).await;
    eprintln!("SHOT {}", canvas.display());
    edit(&pilot, "shape-r1").await;
    pilot.ok("key", json!({"keys": "ctrl-end"})).await;
    let ed = rect(node(&pilot.ok("tree", json!({})).await, "text-editor"));
    let shot = shots(dir.path()).join("label-multiline-editor.png");
    pilot.ok("screenshot", json!({"save_to": shot})).await;
    eprintln!("SHOT {}", shot.display());
    let img = decode(&shot);
    assert!(near(&img, ed, INK, INK_TOL) >= 10, "the overlay paints");
    // The widest line, the last, must sit where the canvas drew it: a box that scrolls to keep
    // the caret in view clips its first glyph and shifts its end left by the whole scroll. The
    // editor's band stops a pixel past the canvas's ink so the caret is not counted.
    let line = ed.3 / 12.0;
    let band = (
        ed.0 - 30.0,
        ed.1 + 11.0 * line + 0.2 * line,
        ed.2 + 30.0,
        0.6 * line,
    );
    let (canvas_left, canvas_right) = ink_span(&decode(&canvas), band, INK, INK_TOL).unwrap();
    let band = (band.0, band.1, canvas_right + 1.0 - band.0, band.3);
    let (editor_left, editor_right) = ink_span(&img, band, INK, INK_TOL).unwrap();
    assert!(
        (editor_left - canvas_left).abs() <= 1.0 && (editor_right - canvas_right).abs() <= 1.0,
        "the widest line is clipped or scrolled under the editor: \
         {editor_left}..{editor_right} vs {canvas_left}..{canvas_right}"
    );
}
