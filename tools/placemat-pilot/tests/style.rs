//! The style card: where it sits, when it shows, and restyling through it into the saved file.

mod common;

use std::path::{Path, PathBuf};

use common::{Pilot, area, decode, find_node, launch_args, leaves, near, node, rect, segment};
use placemat_core::board::{
    Appearance, Arrow, ArrowEnd, Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind,
    Point, Seed, Size, ZKey, write,
};
use serde_json::{Value, json};
use tempfile::TempDir;

const BLACK: Colour = Colour::rgb(0x1e, 0x1e, 0x1e);
const RED: Colour = Colour::rgb(0xe0, 0x31, 0x31);
const DEFAULT: (u32, u32) = (1280, 800);

fn id(s: &str) -> ElementId {
    ElementId::new(s).unwrap()
}

/// A solid #a5d8ff 200 x 100 box at (0, `y`) outlined in `stroke`.
fn filled(i: &str, z: &str, y: i32, stroke: Colour) -> Element {
    let mut b = Boxed::new(Point::new(0, y), Size::new(200, 100));
    b.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Solid,
    };
    let mut e = Element::new(
        id(i),
        Seed::new(1).unwrap(),
        ZKey::new(z).unwrap(),
        Kind::Rect(b),
    );
    e.stroke.colour = stroke;
    e
}

/// Boxes `a` (black) and `c` (`c_stroke`) stacked above the free arrow `x` from (0, 600) to
/// (200, 600). The stack is tall and narrow, so the fit centres it clear of the left card.
fn style_board(c_stroke: Colour) -> Board {
    let mut board = Board::new();
    board.insert(filled("a", "a1", 0, BLACK)).unwrap();
    board.insert(filled("c", "a2", 300, c_stroke)).unwrap();
    let a = Arrow::new(
        ArrowEnd::Free(Point::new(0, 600)),
        ArrowEnd::Free(Point::new(200, 600)),
    );
    let x = Element::new(
        id("x"),
        Seed::new(2).unwrap(),
        ZKey::new("a3").unwrap(),
        Kind::Arrow(a),
    );
    board.insert(x).unwrap();
    board
}

/// Writes `text` as a board, launches headless on it at `size` in `appearance`, and waits for
/// the toolbar.
async fn open(text: &str, size: (u32, u32), appearance: &str) -> (Pilot, TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("style.board");
    std::fs::write(&path, text).unwrap();
    let pilot = Pilot::start().await;
    let mut launch = launch_args("headless");
    launch["args"] = json!([path.to_str().unwrap()]);
    launch["width"] = json!(size.0);
    launch["height"] = json!(size.1);
    launch["appearance"] = json!(appearance);
    pilot.ok("launch", launch).await;
    pilot
        .ok("tree", json!({"wait_for": {"id": ["toolbar"]}}))
        .await;
    (pilot, dir, path)
}

async fn tree(pilot: &Pilot) -> Value {
    pilot.ok("tree", json!({})).await
}

/// Clicks shape `id` at its leaf centre, with Shift held when `add`.
async fn click_shape(pilot: &Pilot, id: &str, add: bool) {
    let (x, y, w, h) = rect(node(&tree(pilot).await, &format!("shape-{id}")));
    let mut args = json!({"target": {"x": x + w / 2.0, "y": y + h / 2.0}});
    if add {
        args["modifiers"] = json!(["shift"]);
    }
    pilot.ok("click", args).await;
}

/// Clicks the element with id `id`.
async fn press(pilot: &Pilot, id: &str) {
    pilot.ok("click", json!({"target": {"id": [id]}})).await;
}

/// Every style toggle in the tree as (id, checked, disabled).
fn toggles(tree: &Value) -> Vec<(String, bool, bool)> {
    tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| segment(n).starts_with("style-") && segment(n) != "style-card")
        .map(|n| {
            (
                segment(n).to_owned(),
                n["checked"].as_bool() == Some(true),
                n["disabled"].as_bool() == Some(true),
            )
        })
        .collect()
}

fn checked(tree: &Value) -> Vec<String> {
    toggles(tree)
        .into_iter()
        .filter(|t| t.1)
        .map(|t| t.0)
        .collect()
}

fn has(list: &[String], id: &str) -> bool {
    list.iter().any(|i| i == id)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_card_follows_the_tool_and_sits_left_below_the_toolbar() {
    let (pilot, _dir, _path) = open(&write(&style_board(BLACK)).unwrap(), DEFAULT, "light").await;
    let t = tree(&pilot).await;
    assert!(
        find_node(&t, "style-card").is_none(),
        "select with nothing selected hides it"
    );

    press(&pilot, "tool-rect").await;
    let t = tree(&pilot).await;
    let card = rect(node(&t, "style-card"));
    let bar = rect(node(&t, "toolbar"));
    let board = rect(node(&t, "board"));
    assert!(
        card.1 >= bar.1 + bar.3 + 4.0,
        "below the toolbar: {card:?} {bar:?}"
    );
    assert!(
        card.0 - board.0 <= 12.0,
        "at the left edge: {card:?} {board:?}"
    );
    assert!(
        card.2 <= 360.0 && card.3 <= 180.0,
        "the six-row card keeps its budget: {card:?}"
    );
    assert_eq!(node(&t, "style-card")["name"], "Style");
    assert_eq!(node(&t, "style-stroke-red")["name"], "Stroke colour red");
    assert_eq!(node(&t, "style-fill-none")["name"], "Fill colour none");
    let on = checked(&t);
    for id in [
        "style-stroke-black",
        "style-fill-none",
        "style-fill-style-hachure",
        "style-width-2",
        "style-roughness-1",
        "style-dash-solid",
    ] {
        assert!(has(&on, id), "{id}: {on:?}");
    }
    assert!(
        find_node(&t, "style-head-end-arrow").is_none(),
        "a box takes no heads"
    );

    press(&pilot, "tool-arrow").await;
    let t = tree(&pilot).await;
    assert!(
        find_node(&t, "style-fill-none").is_none(),
        "an arrow takes no fill"
    );
    assert!(find_node(&t, "style-fill-style-hachure").is_none());
    let on = checked(&t);
    assert!(
        has(&on, "style-head-start-none") && has(&on, "style-head-end-arrow"),
        "{on:?}"
    );

    pilot.ok("key", json!({"keys": "escape"})).await;
    assert!(
        find_node(&tree(&pilot).await, "style-card").is_none(),
        "back to select hides it"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_board_shows_the_card_disabled() {
    let text = write(&style_board(BLACK))
        .unwrap()
        .replacen("version=0", "version=1", 1);
    let (pilot, _dir, _path) = open(&text, DEFAULT, "light").await;
    click_shape(&pilot, "a", false).await;
    let all = toggles(&tree(&pilot).await);
    assert!(
        !all.is_empty(),
        "a selection on a read-only board shows the card"
    );
    assert!(
        all.iter().all(|(_, _, off)| *off),
        "every control is disabled: {all:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_press_on_the_card_never_reaches_the_canvas() {
    let (pilot, _dir, _path) = open(&write(&style_board(BLACK)).unwrap(), DEFAULT, "light").await;
    press(&pilot, "tool-rect").await;
    let t = tree(&pilot).await;
    let card = rect(node(&t, "style-card"));
    let before = leaves(&t).len();
    // The card's left padding: inside the card, on no toggle.
    let from = json!({"x": card.0 + 2.0, "y": card.1 + card.3 / 2.0});
    let to = json!({"x": card.0 + card.2 + 150.0, "y": card.1 + card.3 + 60.0});
    pilot.ok("drag", json!({"from": from, "to": to})).await;
    assert_eq!(
        leaves(&tree(&pilot).await).len(),
        before,
        "a drag from the card draws nothing"
    );
}

/// The (before, after) pairs of lines that differ between two saves of equal length.
fn changed(before: &str, after: &str) -> Vec<(String, String)> {
    assert_eq!(before.lines().count(), after.lines().count(), "{after}");
    before
        .lines()
        .zip(after.lines())
        .filter(|(o, n)| o != n)
        .map(|(o, n)| (o.to_owned(), n.to_owned()))
        .collect()
}

async fn save(pilot: &Pilot, path: &Path) -> String {
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    std::fs::read_to_string(path).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn two_boxes_restyled_red_change_exactly_two_stroke_lines_and_undo_restores_them() {
    let original = write(&style_board(BLACK)).unwrap();
    let (pilot, _dir, path) = open(&original, DEFAULT, "light").await;
    click_shape(&pilot, "a", false).await;
    click_shape(&pilot, "c", true).await;
    press(&pilot, "style-stroke-red").await;
    let on = checked(&tree(&pilot).await);
    assert!(
        has(&on, "style-stroke-red"),
        "the pick shows checked: {on:?}"
    );

    let diff = changed(&original, &save(&pilot, &path).await);
    assert_eq!(diff.len(), 2, "{diff:?}");
    for (before, after) in &diff {
        assert_eq!(
            before.trim(),
            r##"stroke "#1e1e1e" width=2 roughness=1 dash=solid"##
        );
        assert_eq!(
            after.trim(),
            r##"stroke "#e03131" width=2 roughness=1 dash=solid"##
        );
    }

    // One undo takes back the whole restyle of both boxes.
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    assert_eq!(
        save(&pilot, &path).await,
        original,
        "undo restores the bytes"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pick_already_checked_on_the_selection_records_no_history() {
    let original = write(&style_board(BLACK)).unwrap();
    let (pilot, _dir, path) = open(&original, DEFAULT, "light").await;
    click_shape(&pilot, "a", false).await;
    click_shape(&pilot, "c", true).await;
    press(&pilot, "style-stroke-red").await;
    let red = save(&pilot, &path).await;
    assert_ne!(red, original, "the first pick restyles");

    press(&pilot, "style-stroke-red").await;
    assert_eq!(
        save(&pilot, &path).await,
        red,
        "a second press changes nothing"
    );
    // Had the repeat been recorded, one undo would land back on the red bytes.
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    assert_eq!(
        save(&pilot, &path).await,
        original,
        "one undo undoes the only step"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mixed_row_shows_no_choice_checked() {
    let (pilot, _dir, _path) = open(&write(&style_board(RED)).unwrap(), DEFAULT, "light").await;
    click_shape(&pilot, "a", false).await;
    click_shape(&pilot, "c", true).await;
    let t = tree(&pilot).await;
    let on = checked(&t);
    assert!(
        on.iter().all(|id| !id.starts_with("style-stroke-")),
        "black and red check nothing: {on:?}"
    );
    assert!(
        find_node(&t, "style-stroke-black").is_some(),
        "the mixed row still shows"
    );
    for id in ["style-width-2", "style-fill-blue", "style-fill-style-solid"] {
        assert!(has(&on, id), "{id} agrees across both boxes: {on:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pick_with_the_rect_tool_styles_the_next_box_only() {
    let (pilot, _dir, path) = open(&write(&style_board(BLACK)).unwrap(), DEFAULT, "light").await;
    press(&pilot, "tool-rect").await;
    press(&pilot, "style-stroke-red").await;
    // Right of the centred stack and clear of the card.
    let (from, to) = (
        json!({"x": 900.0, "y": 300.0}),
        json!({"x": 1060.0, "y": 420.0}),
    );
    pilot.ok("drag", json!({"from": from, "to": to})).await;
    let saved = save(&pilot, &path).await;
    assert_eq!(
        saved.matches(r##"stroke "#e03131""##).count(),
        1,
        "the new box: {saved}"
    );
    assert_eq!(
        saved.matches(r##"stroke "#1e1e1e""##).count(),
        3,
        "a, c and x keep black, since nothing was selected: {saved}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wheel_over_the_card_leaves_the_canvas_still() {
    let (pilot, _dir, _path) = open(&write(&style_board(BLACK)).unwrap(), DEFAULT, "light").await;
    press(&pilot, "tool-rect").await;
    let t = tree(&pilot).await;
    let (x, y, w, h) = rect(node(&t, "style-card"));
    let before = rect(node(&t, "shape-a"));
    let at = json!({"x": x + w / 2.0, "y": y + h / 2.0});
    pilot
        .ok("scroll", json!({"target": at, "notches": 2}))
        .await;
    assert_eq!(
        rect(node(&tree(&pilot).await, "shape-a")),
        before,
        "no pan or zoom"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_board_keeps_focus_after_a_pick_once_the_card_is_gone() {
    let original = write(&style_board(BLACK)).unwrap();
    let (pilot, _dir, path) = open(&original, DEFAULT, "light").await;
    click_shape(&pilot, "a", false).await;
    click_shape(&pilot, "c", true).await;
    press(&pilot, "style-stroke-red").await;
    assert!(
        has(&checked(&tree(&pilot).await), "style-stroke-red"),
        "the pick took effect"
    );
    // Escape empties the selection and so removes the card and its clicked toggle; undo then
    // reaches the board only if the pick handed focus back to it.
    pilot.ok("key", json!({"keys": "escape"})).await;
    assert!(find_node(&tree(&pilot).await, "style-card").is_none());
    pilot.ok("key", json!({"keys": "ctrl-z"})).await;
    assert_eq!(
        save(&pilot, &path).await,
        original,
        "undo reached the board"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tallest_card_fits_an_800_by_600_window() {
    let (pilot, _dir, _path) =
        open(&write(&style_board(BLACK)).unwrap(), (800, 600), "light").await;
    click_shape(&pilot, "a", false).await;
    click_shape(&pilot, "x", true).await;
    let t = tree(&pilot).await;
    for id in [
        "style-stroke-black",
        "style-fill-blue",
        "style-fill-style-solid",
        "style-width-2",
        "style-roughness-1",
        "style-dash-solid",
        "style-head-start-none",
        "style-head-end-arrow",
    ] {
        assert!(
            find_node(&t, id).is_some(),
            "a box and an arrow show every row: {id}"
        );
    }
    let card = rect(node(&t, "style-card"));
    let bar = rect(node(&t, "toolbar"));
    let board = rect(node(&t, "board"));
    assert!(
        card.1 >= bar.1 + bar.3,
        "below the toolbar: {card:?} {bar:?} {board:?}"
    );
    assert!(card.0 >= board.0, "{card:?} {bar:?} {board:?}");
    assert!(
        card.1 + card.3 <= board.1 + board.3,
        "the card ends inside the canvas: {card:?} {board:?}"
    );
    assert!(card.0 + card.2 <= board.0 + board.2, "{card:?} {board:?}");
    let covered = card.2 * card.3 / (board.2 * board.3);
    eprintln!(
        "style card {card:?} covers {:.1}% of the {board:?} canvas at 800x600",
        covered * 100.0
    );
    assert!(
        covered < 0.4,
        "the card leaves most of the canvas free: {covered:.3}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dark_swatch_shows_the_colour_the_dark_canvas_paints() {
    let (pilot, dir, _path) = open(&write(&style_board(BLACK)).unwrap(), DEFAULT, "dark").await;
    click_shape(&pilot, "a", false).await;
    let t = tree(&pilot).await;
    let shot_path = dir.path().join("card-dark.png");
    pilot.ok("screenshot", json!({"save_to": shot_path})).await;
    let shot = decode(&shot_path);
    let red = rect(node(&t, "style-stroke-red"));
    let [sr, sg, sb, _] = RED.channels();
    let stored = [sr, sg, sb];
    let [r, g, b, _] = RED.shown(Appearance::Dark).channels();
    assert_ne!([r, g, b], stored, "the dark canvas maps red");
    let dark = near(&shot, red, [r, g, b], 2);
    assert!(
        dark * 5 > area(&shot, red),
        "the swatch paints the dark-mapped red: {dark} of {}",
        area(&shot, red)
    );
    assert_eq!(near(&shot, red, stored, 2), 0, "not the stored red");
}
