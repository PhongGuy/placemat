//! The in-place text editor in a test window: Escape, composition, keys and commits.

use std::sync::Arc;

use crate::refusals::CAPS;
use gpui_kit::test::ClickOptions;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, ClipboardItem, Entity, EntityInputHandler as _,
    Focusable as _, Modifiers, MouseButton, Pixels, Point as Px, TestAppContext, VisualTestContext,
    WindowOptions, point, px, size,
};
use placemat_app::viewer::editor::BoardEditor;
use placemat_app::viewer::open::open_board;
use placemat_app::viewer::text_edit::kit_rows;
use placemat_core::board::{
    Align, Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, FontFamily, Kind, Point,
    Seed, Size, TEXT_LINE_CHARS_MAX, Text, ZKey, write,
};
use placemat_core::edit::{TextTarget, ToolKind, editable_text};
use placemat_core::scene::Camera;
use placemat_core::scene::{FixedAdvance, TextMeasure};

struct Rig {
    _dir: tempfile::TempDir,
    win: AnyWindowHandle,
    editor: Entity<BoardEditor>,
}

fn id(s: &str) -> ElementId {
    ElementId::new(s).unwrap()
}

fn el(i: &str, z: &str, kind: Kind) -> Element {
    Element::new(id(i), Seed::new(1).unwrap(), ZKey::new(z).unwrap(), kind)
}

/// t1: "hello" in Normal at (0, 0); r1: a filled, unlabelled 200 x 100 box at (0, 100).
fn board() -> Board {
    let mut t = Text::new(Point::new(0, 0), "hello".to_owned());
    t.font.family = FontFamily::Normal;
    let mut b = Boxed::new(Point::new(0, 100), Size::new(200, 100));
    b.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Solid,
    };
    let mut board = Board::new();
    board.insert(el("t1", "a1", Kind::Text(t))).unwrap();
    board.insert(el("r1", "a2", Kind::Rect(b))).unwrap();
    board
}

fn frame(cx: &mut TestAppContext, win: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(win, |_, w, cx| w.render_frame(cx))
        .unwrap();
}

/// The board in a test window with the board focused, measured at a fixed advance.
fn rig(cx: &mut TestAppContext) -> Rig {
    rig_of(cx, &board())
}

fn rig_of(cx: &mut TestAppContext, board: &Board) -> Rig {
    cx.update(|cx| {
        placemat_app::theme::init_kit(cx);
        placemat_app::theme::install(cx);
        placemat_app::viewer::init(cx);
    });
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("t.board");
    std::fs::write(&path, write(board).unwrap()).unwrap();
    let measure: Arc<dyn TextMeasure> = Arc::new(FixedAdvance::new(0.6, 1.25));
    let opened = open_board(path, Arc::clone(&measure)).unwrap();
    let opening = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(|cx| BoardEditor::new(opened, measure, cx))
        })
    });
    // The window opens on a later turn of the loop; run it, then take the finished task.
    cx.run_until_parked();
    let (win, editor) = crate::ready(opening).unwrap();
    // A test window starts inactive, and gpui reports no focus path, so no blur, until it is not.
    cx.update_window(win, |_, w, _| w.activate_window())
        .unwrap();
    frame(cx, win);
    cx.update_window(win, |_, w, cx| editor.update(cx, |e, cx| e.focus(w, cx)))
        .unwrap();
    frame(cx, win);
    Rig {
        _dir: dir,
        win,
        editor,
    }
}

fn open(cx: &mut TestAppContext, rig: &Rig, target: TextTarget) {
    cx.update_window(rig.win, |_, w, cx| {
        rig.editor.update(cx, |e, cx| e.edit_text(target, w, cx))
    })
    .unwrap();
    frame(cx, rig.win);
}

fn editing(cx: &mut TestAppContext, rig: &Rig) -> bool {
    cx.read(|cx| rig.editor.read(cx).is_editing_text())
}

fn value(cx: &mut TestAppContext, rig: &Rig) -> Option<String> {
    cx.read(|cx| rig.editor.read(cx).text_value(cx).map(|v| v.to_string()))
}

fn text_of(cx: &mut TestAppContext, rig: &Rig, i: &str) -> Option<String> {
    cx.read(|cx| {
        rig.editor
            .read(cx)
            .board()
            .get(&id(i))
            .and_then(editable_text)
            .map(str::to_owned)
    })
}

fn banner(cx: &mut TestAppContext, rig: &Rig) -> Option<String> {
    cx.read(|cx| rig.editor.read(cx).edit_error().map(|s| s.to_string()))
}

fn composing(cx: &mut TestAppContext, rig: &Rig) -> bool {
    cx.read(|cx| {
        rig.editor
            .read(cx)
            .text_input()
            .is_some_and(|i| i.read(cx).is_composing())
    })
}

/// Sets `preedit` as the input method's marked text over the selection.
fn compose(cx: &mut TestAppContext, rig: &Rig, preedit: &str) {
    let input = cx.read(|cx| rig.editor.read(cx).text_input()).unwrap();
    cx.update_window(rig.win, |_, w, cx| {
        input.update(cx, |s, cx| {
            s.replace_and_mark_text_in_range(None, preedit, None, w, cx)
        })
    })
    .unwrap();
    frame(cx, rig.win);
}

/// Replaces the selection with `text` in one edit, as a paste does.
fn replace(cx: &mut TestAppContext, rig: &Rig, text: &str) {
    let input = cx.read(|cx| rig.editor.read(cx).text_input()).unwrap();
    cx.update_window(rig.win, |_, w, cx| {
        input.update(cx, |s, cx| s.replace_text_in_range(None, text, w, cx))
    })
    .unwrap();
    frame(cx, rig.win);
}

#[gpui_kit::test]
fn escape_commits_the_session_as_one_edit(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    cx.simulate_input(rig.win, "bye");
    cx.simulate_keystrokes(rig.win, "escape");
    frame(cx, rig.win);
    assert!(!editing(cx, &rig));
    assert_eq!(text_of(cx, &rig, "t1").as_deref(), Some("bye"));
    assert_eq!(
        cx.read(|cx| rig.editor.read(cx).document().history_len()),
        1
    );
}

#[gpui_kit::test]
fn escape_while_composing_ends_the_composition_and_keeps_the_editor(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    compose(cx, &rig, "かな");
    assert!(composing(cx, &rig));
    cx.simulate_keystrokes(rig.win, "escape");
    assert!(editing(cx, &rig));
    assert!(!composing(cx, &rig));
    cx.simulate_keystrokes(rig.win, "escape");
    frame(cx, rig.win);
    assert_eq!(text_of(cx, &rig, "t1").as_deref(), Some("かな"));
}

#[gpui_kit::test]
fn a_commit_past_the_caps_keeps_the_editor_and_says_why(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    let long = "x".repeat(TEXT_LINE_CHARS_MAX + 1);
    replace(cx, &rig, &long);
    cx.simulate_keystrokes(rig.win, "escape");
    assert!(editing(cx, &rig));
    assert_eq!(value(cx, &rig), Some(long));
    assert_eq!(text_of(cx, &rig, "t1").as_deref(), Some("hello"));
    assert_eq!(banner(cx, &rig).as_deref(), Some(CAPS));
}

fn overlay_bounds(cx: &mut TestAppContext, rig: &Rig) -> Bounds<Pixels> {
    cx.update_window(rig.win, |_, w, cx| {
        w.render_frame(cx);
        w.find("text-editor").bounds()
    })
    .unwrap()
}

/// The test window's text system paints an emoji 1.2 em wide, twice what the rig measures.
#[gpui_kit::test]
fn a_label_painted_at_another_width_is_edited_on_its_shapes_centre(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("r1")));
    replace(cx, &rig, "\u{1F600}\u{1F600}");
    let left = overlay_bounds(cx, &rig).origin.x - board_origin(cx, &rig).x;
    let font_px = 20.0 * camera(cx, &rig).zoom as f32;
    let middle = f32::from(left) + 2.0 * 1.2 * font_px / 2.0;
    let centre = f32::from(offset_of(cx, &rig, (100.0, 150.0)).x);
    // The window snaps element bounds to whole pixels.
    assert!(
        (middle - centre).abs() < 0.5,
        "the text's middle at {middle}, the box's at {centre}"
    );
}

/// Two emoji paint 2.4 em in a block laid out 1.2 em wide, so a right-aligned line starts
/// 1.2 em left of the text's corner.
#[gpui_kit::test]
fn a_right_aligned_text_is_edited_where_it_is_painted(cx: &mut TestAppContext) {
    let mut t = Text::new(Point::new(0, 0), "\u{1F600}\u{1F600}".to_owned());
    t.font.align = Align::Right;
    let mut board = board();
    board.insert(el("t2", "a3", Kind::Text(t))).unwrap();
    let rig = rig_of(cx, &board);
    open(cx, &rig, TextTarget::Element(id("t2")));
    let left = f32::from(overlay_bounds(cx, &rig).origin.x - board_origin(cx, &rig).x);
    let font_px = 20.0 * camera(cx, &rig).zoom as f32;
    let painted = f32::from(offset_of(cx, &rig, (0.0, 0.0)).x) - 1.2 * font_px;
    assert!(
        (left - painted).abs() < 0.51,
        "the editor opens at {left}, the canvas paints from {painted}"
    );
}

fn editor_label(cx: &mut TestAppContext, rig: &Rig) -> Option<String> {
    cx.update_window(rig.win, |_, w, cx| {
        w.render_frame(cx);
        w.try_find("text-editor")
            .and_then(|e| e.label().map(str::to_owned))
    })
    .unwrap()
}

fn camera(cx: &mut TestAppContext, rig: &Rig) -> Camera {
    cx.read(|cx| rig.editor.read(cx).camera())
}

fn board_origin(cx: &mut TestAppContext, rig: &Rig) -> Px<Pixels> {
    cx.update_window(rig.win, |_, w, _| w.find("board").bounds().origin)
        .unwrap()
}

/// World point `at` as an offset into the board element, which the canvas fills.
fn offset_of(cx: &mut TestAppContext, rig: &Rig, at: (f64, f64)) -> Px<Pixels> {
    let (x, y) = camera(cx, rig).to_screen(at);
    point(px(x as f32), px(y as f32))
}

#[gpui_kit::test]
fn the_editor_grows_with_each_character_and_line(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    let one = overlay_bounds(cx, &rig);
    cx.simulate_input(rig.win, "bcefghij");
    let wider = overlay_bounds(cx, &rig);
    // "hello" was selected, so eight chars replace five: three more at 0.6 em.
    let font_px = 20.0 * camera(cx, &rig).zoom as f32;
    let grew = f32::from(wider.size.width - one.size.width);
    assert!(
        (grew - 3.0 * 0.6 * font_px).abs() < 0.5,
        "grew {grew} at {font_px} px"
    );
    cx.simulate_keystrokes(rig.win, "enter");
    cx.simulate_input(rig.win, "x");
    let two = overlay_bounds(cx, &rig);
    // gpui rounds a text style's line height to whole px (gpui 0.3.0 style.rs:555) and the kit
    // grows a row of it per line; LINE_HEIGHT_EM is 1.25, so 124.195 px at the fit zoom is 124.
    let line = (1.25 * font_px).round();
    for (n, b) in [(1.0, wider), (2.0, two)] {
        let h = f32::from(b.size.height);
        assert!(
            (h - n * line).abs() < 0.5,
            "{n} lines: {h} vs {line} a line"
        );
    }
}

#[gpui_kit::test]
fn opening_the_editor_pins_the_camera_through_a_resize(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let fitted = camera(cx, &rig);
    cx.simulate_window_resize(rig.win, size(px(1500.), px(900.)));
    frame(cx, rig.win);
    let refitted = camera(cx, &rig);
    assert_ne!(
        refitted, fitted,
        "without an editor the fit follows the window"
    );
    open(cx, &rig, TextTarget::Element(id("t1")));
    cx.simulate_window_resize(rig.win, size(px(1100.), px(700.)));
    frame(cx, rig.win);
    assert_eq!(camera(cx, &rig), refitted);
}

#[gpui_kit::test]
fn an_untouched_pin_hands_the_camera_back_to_the_fit(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    let pinned = camera(cx, &rig);
    cx.simulate_window_resize(rig.win, size(px(1100.), px(700.)));
    frame(cx, rig.win);
    assert_eq!(camera(cx, &rig), pinned);
    cx.simulate_keystrokes(rig.win, "escape");
    frame(cx, rig.win);
    assert_ne!(
        camera(cx, &rig),
        pinned,
        "the fit follows the new window again"
    );
}

#[gpui_kit::test]
fn a_camera_moved_during_the_session_stays_placed(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    let moved = Camera::new((40.0, 30.0), 2.0);
    cx.update(|cx| rig.editor.update(cx, |e, cx| e.set_camera(moved, cx)));
    cx.simulate_keystrokes(rig.win, "escape");
    cx.simulate_window_resize(rig.win, size(px(1100.), px(700.)));
    frame(cx, rig.win);
    assert_eq!(camera(cx, &rig), moved);
}

#[gpui_kit::test]
fn a_label_editor_centres_on_its_box_and_is_named_for_it(cx: &mut TestAppContext) {
    let rig = rig(cx);
    assert_eq!(editor_label(cx, &rig), None);
    open(cx, &rig, TextTarget::Element(id("t1")));
    assert_eq!(editor_label(cx, &rig).as_deref(), Some("Edit text"));
    cx.simulate_keystrokes(rig.win, "escape");
    open(cx, &rig, TextTarget::Element(id("r1")));
    assert_eq!(
        editor_label(cx, &rig).as_deref(),
        Some("Label of rectangle")
    );
    cx.simulate_input(rig.win, "bcef");
    let b = overlay_bounds(cx, &rig);
    let centre = board_origin(cx, &rig) + offset_of(cx, &rig, (100.0, 150.0));
    // The caret, a device pixel and the kit's 10 px scroll margin past the text put the
    // middle six pixels right of centre.
    let dx = f32::from(b.origin.x + b.size.width / 2.0 - centre.x);
    let dy = f32::from(b.origin.y + b.size.height / 2.0 - centre.y);
    assert!(
        (dx - 6.0).abs() <= 1.0 && dy.abs() <= 1.0,
        "{b:?} vs {centre:?}"
    );
}

const UNDO: &str = if cfg!(target_os = "macos") {
    "cmd-z"
} else {
    "ctrl-z"
};
const REDO: &str = if cfg!(target_os = "macos") {
    "cmd-shift-z"
} else {
    "ctrl-shift-z"
};
/// The kit input's own redo key.
const INPUT_REDO: &str = if cfg!(target_os = "macos") {
    "cmd-shift-z"
} else {
    "ctrl-y"
};

fn tool(cx: &mut TestAppContext, rig: &Rig) -> ToolKind {
    cx.read(|cx| rig.editor.read(cx).tool())
}

#[gpui_kit::test]
fn tool_keys_type_into_the_editor_and_pick_no_tool(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    cx.simulate_input(rig.win, "rt7v");
    assert_eq!(value(cx, &rig).as_deref(), Some("rt7v"));
    assert_eq!(tool(cx, &rig), ToolKind::Select);
}

#[gpui_kit::test]
fn the_arrow_diamond_and_line_keys_type_into_the_editor(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    cx.simulate_input(rig.win, "ad l5");
    assert_eq!(value(cx, &rig).as_deref(), Some("ad l5"));
    assert_eq!(tool(cx, &rig), ToolKind::Select);
}

#[gpui_kit::test]
fn board_undo_and_redo_keys_wait_while_the_editor_has_focus(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    cx.simulate_input(rig.win, "one");
    cx.simulate_keystrokes(rig.win, "escape");
    cx.simulate_keystrokes(rig.win, UNDO);
    assert_eq!(text_of(cx, &rig, "t1").as_deref(), Some("hello"));
    open(cx, &rig, TextTarget::Element(id("t1")));
    cx.simulate_keystrokes(rig.win, REDO);
    assert!(editing(cx, &rig));
    assert_eq!(
        text_of(cx, &rig, "t1").as_deref(),
        Some("hello"),
        "redo reached the board"
    );
}

fn click_board(cx: &mut TestAppContext, rig: &Rig, at: Px<Pixels>, count: usize) {
    cx.update_window(rig.win, |_, w, cx| {
        w.click_with_options(
            "board",
            ClickOptions::new().with_offset(at).with_count(count),
            cx,
        )
    })
    .unwrap();
    frame(cx, rig.win);
}

/// Near the board's bottom-right corner, which the fitted content never reaches.
fn empty_spot(cx: &mut TestAppContext, rig: &Rig) -> Px<Pixels> {
    let s = cx
        .update_window(rig.win, |_, w, _| w.find("board").bounds().size)
        .unwrap();
    point(s.width - px(10.), s.height - px(10.))
}

#[gpui_kit::test]
fn t_and_7_pick_the_text_tool(cx: &mut TestAppContext) {
    let rig = rig(cx);
    cx.simulate_keystrokes(rig.win, "t");
    assert_eq!(tool(cx, &rig), ToolKind::Text);
    cx.simulate_keystrokes(rig.win, "v 7");
    assert_eq!(tool(cx, &rig), ToolKind::Text);
}

#[gpui_kit::test]
fn a_text_tool_click_opens_a_new_text_then_returns_to_select(cx: &mut TestAppContext) {
    let rig = rig(cx);
    cx.simulate_keystrokes(rig.win, "t");
    let spot = empty_spot(cx, &rig);
    click_board(cx, &rig, spot, 1);
    assert!(editing(cx, &rig));
    assert_eq!(editor_label(cx, &rig).as_deref(), Some("Edit text"));
    cx.simulate_input(rig.win, "new");
    cx.simulate_keystrokes(rig.win, "escape");
    frame(cx, rig.win);
    let texts: Vec<String> = cx.read(|cx| {
        let board = rig.editor.read(cx).board();
        board
            .paint_order()
            .filter_map(|e| {
                let Kind::Text(t) = &e.kind else { return None };
                Some(t.content.clone())
            })
            .collect()
    });
    assert_eq!(texts, ["hello", "new"]);
    assert_eq!(tool(cx, &rig), ToolKind::Select);
}

#[gpui_kit::test]
fn a_double_click_on_empty_canvas_opens_a_new_text(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let spot = empty_spot(cx, &rig);
    click_board(cx, &rig, spot, 2);
    assert!(editing(cx, &rig));
    assert_eq!(value(cx, &rig).as_deref(), Some(""));
}

#[gpui_kit::test]
fn enter_edits_the_selected_box(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let at = offset_of(cx, &rig, (100.0, 150.0));
    click_board(cx, &rig, at, 1);
    cx.simulate_keystrokes(rig.win, "enter");
    assert_eq!(
        editor_label(cx, &rig).as_deref(),
        Some("Label of rectangle")
    );
    cx.simulate_input(rig.win, "Go");
    cx.simulate_keystrokes(rig.win, "escape");
    frame(cx, rig.win);
    assert_eq!(text_of(cx, &rig, "r1").as_deref(), Some("Go"));
}

fn input_focused(cx: &mut TestAppContext, rig: &Rig) -> bool {
    cx.update_window(rig.win, |_, w, cx| {
        let input = rig.editor.read(cx).text_input();
        input.is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(w))
    })
    .unwrap()
}

fn focus_board(cx: &mut TestAppContext, rig: &Rig) {
    cx.update_window(rig.win, |_, w, cx| {
        rig.editor.update(cx, |e, cx| e.focus(w, cx))
    })
    .unwrap();
    frame(cx, rig.win);
}

#[gpui_kit::test]
fn a_click_on_the_canvas_commits_and_starts_nothing(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    cx.simulate_input(rig.win, "bye");
    let spot = empty_spot(cx, &rig);
    click_board(cx, &rig, spot, 1);
    assert!(!editing(cx, &rig));
    assert_eq!(text_of(cx, &rig, "t1").as_deref(), Some("bye"));
    assert_eq!(cx.read(|cx| rig.editor.read(cx).board().len()), 2);
}

#[gpui_kit::test]
fn a_refused_click_keeps_the_editor_focused(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    replace(cx, &rig, &"x".repeat(TEXT_LINE_CHARS_MAX + 1));
    let spot = empty_spot(cx, &rig);
    click_board(cx, &rig, spot, 1);
    assert!(editing(cx, &rig));
    assert!(input_focused(cx, &rig));
    assert_eq!(banner(cx, &rig).as_deref(), Some(CAPS));
}

#[gpui_kit::test]
fn losing_focus_commits_the_marked_text(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    compose(cx, &rig, "日本");
    focus_board(cx, &rig);
    assert!(!editing(cx, &rig));
    assert_eq!(text_of(cx, &rig, "t1").as_deref(), Some("日本"));
}

#[gpui_kit::test]
fn a_refused_blur_leaves_the_overlay_waiting(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    cx.simulate_input(rig.win, "one");
    cx.simulate_keystrokes(rig.win, "escape");
    open(cx, &rig, TextTarget::Element(id("t1")));
    let long = "x".repeat(TEXT_LINE_CHARS_MAX + 1);
    replace(cx, &rig, &long);
    focus_board(cx, &rig);
    assert!(editing(cx, &rig) && !input_focused(cx, &rig));
    cx.simulate_keystrokes(rig.win, "escape");
    cx.simulate_keystrokes(rig.win, UNDO);
    assert_eq!(value(cx, &rig), Some(long.clone()));
    assert_eq!(
        text_of(cx, &rig, "t1").as_deref(),
        Some("one"),
        "undo waited"
    );
    // The long line runs far past the window, so click near its visible start, not its centre.
    cx.update_window(rig.win, |_, w, cx| {
        let near_start = ClickOptions::new().with_offset(point(px(10.), px(10.)));
        w.click_with_options("text-editor", near_start, cx)
    })
    .unwrap();
    frame(cx, rig.win);
    assert!(input_focused(cx, &rig));
    // The click placed the caret; select everything again so "two" replaces it all.
    let input = cx.read(|cx| rig.editor.read(cx).text_input()).unwrap();
    cx.update(|cx| input.update(cx, |s, cx| s.set_selected_range(0..long.len(), cx)));
    replace(cx, &rig, "two");
    cx.simulate_keystrokes(rig.win, "escape");
    frame(cx, rig.win);
    assert_eq!(text_of(cx, &rig, "t1").as_deref(), Some("two"));
}

fn selected(cx: &mut TestAppContext, rig: &Rig, i: &str) -> bool {
    cx.read(|cx| rig.editor.read(cx).document().selection().contains(&id(i)))
}

/// Selects r1, opens its label editor with Enter and leaves it refused and unfocused, so the
/// board has the keys while the session waits.
fn waiting_on_r1(cx: &mut TestAppContext, rig: &Rig) {
    let at = offset_of(cx, rig, (100.0, 150.0));
    click_board(cx, rig, at, 1);
    cx.simulate_keystrokes(rig.win, "enter");
    replace(cx, rig, &"x".repeat(TEXT_LINE_CHARS_MAX + 1));
    focus_board(cx, rig);
    assert!(
        editing(cx, rig) && !input_focused(cx, rig),
        "the refused label waits unfocused"
    );
}

#[gpui_kit::test]
fn escape_on_the_board_keeps_the_selection_while_a_session_waits(cx: &mut TestAppContext) {
    let rig = rig(cx);
    waiting_on_r1(cx, &rig);
    cx.simulate_keystrokes(rig.win, "escape");
    frame(cx, rig.win);
    assert!(selected(cx, &rig, "r1"), "cancel cleared the selection");
    assert!(editing(cx, &rig));
}

#[gpui_kit::test]
fn delete_on_the_board_keeps_the_shape_while_a_session_waits(cx: &mut TestAppContext) {
    let rig = rig(cx);
    waiting_on_r1(cx, &rig);
    cx.simulate_keystrokes(rig.win, "delete");
    frame(cx, rig.win);
    assert!(
        cx.read(|cx| rig.editor.read(cx).board().get(&id("r1")).is_some()),
        "delete removed the shape under the session"
    );
    assert!(editing(cx, &rig));
}

#[gpui_kit::test]
fn picking_a_tool_ends_the_session_first(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    cx.simulate_input(rig.win, "bye");
    cx.update_window(rig.win, |_, w, cx| w.click("tool-rect", cx))
        .unwrap();
    frame(cx, rig.win);
    assert!(!editing(cx, &rig));
    assert_eq!(text_of(cx, &rig, "t1").as_deref(), Some("bye"));
    assert_eq!(tool(cx, &rig), ToolKind::Rect);
}

#[gpui_kit::test]
fn picking_a_tool_on_a_refused_commit_keeps_the_session(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    let long = "x".repeat(TEXT_LINE_CHARS_MAX + 1);
    replace(cx, &rig, &long);
    cx.update_window(rig.win, |_, w, cx| w.click("tool-rect", cx))
        .unwrap();
    frame(cx, rig.win);
    assert!(editing(cx, &rig));
    assert_eq!(value(cx, &rig), Some(long));
    assert_eq!(text_of(cx, &rig, "t1").as_deref(), Some("hello"));
    assert_eq!(banner(cx, &rig).as_deref(), Some(CAPS));
    assert_eq!(
        tool(cx, &rig),
        ToolKind::Select,
        "the tool changed under the session"
    );
    assert!(
        input_focused(cx, &rig),
        "the pick took the focus from the input"
    );
}

#[gpui_kit::test]
fn a_tool_key_on_the_board_keeps_the_tool_while_a_session_waits(cx: &mut TestAppContext) {
    let rig = rig(cx);
    waiting_on_r1(cx, &rig);
    cx.simulate_keystrokes(rig.win, "r");
    frame(cx, rig.win);
    assert!(editing(cx, &rig));
    assert_eq!(
        tool(cx, &rig),
        ToolKind::Select,
        "the tool changed under the session"
    );
    assert!(selected(cx, &rig, "r1"), "the pick cleared the selection");
    assert!(!input_focused(cx, &rig), "the pick moved the focus");
}

fn labelled(i: &str, z: &str, y: i32, label: &str) -> Element {
    let mut b = Boxed::new(Point::new(0, y), Size::new(200, 100));
    b.label = Some(label.to_owned());
    el(i, z, Kind::Rect(b))
}

/// The board as a save would write it, and whether the window counts it as changed.
fn file(cx: &mut TestAppContext, rig: &Rig) -> (String, bool) {
    cx.read(|cx| {
        let editor = rig.editor.read(cx);
        (write(editor.board()).unwrap(), editor.document().is_dirty())
    })
}

#[gpui_kit::test]
fn closing_an_unedited_text_leaves_the_file_as_it_was(cx: &mut TestAppContext) {
    let mut board = board();
    let blank = Text::new(Point::new(300, 0), "  ".to_owned());
    for e in [
        el("t2", "a3", Kind::Text(blank)),
        labelled("r2", "a4", 250, ""),
        labelled("r3", "a5", 400, "a\rb"),
        labelled("r4", "a6", 550, "Validates the token"),
        labelled("r5", "a7", 700, "trailing   "),
    ] {
        board.insert(e).unwrap();
    }
    let rig = rig_of(cx, &board);
    let before = file(cx, &rig);
    assert!(!before.1);
    for i in ["t1", "t2", "r1", "r2", "r3", "r4", "r5"] {
        open(cx, &rig, TextTarget::Element(id(i)));
        assert!(editing(cx, &rig), "{i} opens");
        cx.simulate_keystrokes(rig.win, "escape");
        frame(cx, rig.win);
        assert!(!editing(cx, &rig), "{i} closes");
        assert_eq!(file(cx, &rig), before, "{i}");
    }
}

/// The rows the open editor shows, without trailing spaces.
fn rows(cx: &mut TestAppContext, rig: &Rig) -> Vec<String> {
    frame(cx, rig.win);
    let input = cx.read(|cx| rig.editor.read(cx).text_input()).unwrap();
    cx.read(|cx| {
        kit_rows(input.read(cx))
            .iter()
            .map(|r| r.trim_end_matches(' ').to_owned())
            .collect()
    })
}

/// The test fonts are 0.6 em a character, so 12 world units.
#[gpui_kit::test]
fn a_label_wraps_in_every_shape_as_it_will_on_the_canvas(cx: &mut TestAppContext) {
    let boxed = |y| Boxed::new(Point::new(0, y), Size::new(200, 100));
    let mut board = Board::new();
    for e in [
        el("r1", "a1", Kind::Rect(boxed(0))),
        el("e1", "a2", Kind::Ellipse(boxed(150))),
        el("d1", "a3", Kind::Diamond(boxed(300))),
    ] {
        board.insert(e).unwrap();
    }
    let rig = rig_of(cx, &board);
    let wide: &[&str] = &["Validates the", "token"];
    let narrow: &[&str] = &["Validates", "the token"];
    for (i, y, want) in [
        ("r1", 50.0, wide),
        ("e1", 200.0, wide),
        ("d1", 350.0, narrow),
    ] {
        open(cx, &rig, TextTarget::Element(id(i)));
        cx.simulate_input(rig.win, "Validates the token");
        assert_eq!(rows(cx, &rig), want);
        let b = overlay_bounds(cx, &rig);
        let font_px = 20.0 * camera(cx, &rig).zoom as f32;
        let longest = want.iter().map(|r| r.len()).max().unwrap() as f32 * 0.6 * font_px;
        let middle = f32::from(b.origin.x - board_origin(cx, &rig).x) + longest / 2.0;
        let centre = offset_of(cx, &rig, (100.0, y));
        assert!(
            (middle - f32::from(centre.x)).abs() < 1.0,
            "{want:?}: {b:?}"
        );
        // gpui rounds a line to whole px, so the height drifts by half a pixel a row at most.
        let height = want.len() as f32 * (1.25 * font_px).round();
        assert!(
            (f32::from(b.size.height) - height).abs() < 1.0,
            "{want:?}: {b:?}"
        );
        let top = f32::from(b.origin.y - board_origin(cx, &rig).y);
        let core_top = f32::from(centre.y) - want.len() as f32 * 1.25 * font_px / 2.0;
        assert!((top - core_top).abs() < 1.0, "{want:?}: {b:?}");
    }
}

#[gpui_kit::test]
fn a_label_wraps_and_unwraps_as_it_is_typed(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("r1")));
    cx.simulate_input(rig.win, "Validates");
    assert_eq!(rows(cx, &rig), ["Validates"]);
    let fits = overlay_bounds(cx, &rig);
    cx.simulate_input(rig.win, " the token");
    assert_eq!(rows(cx, &rig), ["Validates the", "token"]);
    for _ in 0.." the token".len() {
        cx.simulate_keystrokes(rig.win, "backspace");
    }
    assert_eq!(rows(cx, &rig), ["Validates"]);
    assert_eq!(overlay_bounds(cx, &rig), fits);
}

#[gpui_kit::test]
fn a_label_edited_across_a_wrap_is_kept_as_typed(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let before = file(cx, &rig).0;
    open(cx, &rig, TextTarget::Element(id("r1")));
    cx.simulate_input(rig.win, "Validates the token  then ");
    assert!(rows(cx, &rig).len() > 1);
    cx.simulate_keystrokes(rig.win, "backspace backspace");
    compose(cx, &rig, "かな");
    assert!(composing(cx, &rig) && rows(cx, &rig).len() > 1);
    cx.simulate_keystrokes(rig.win, "escape");
    replace(cx, &rig, "\u{200b}pasted text   ");
    let typed = "Validates the token  theかな\u{200b}pasted text   ";
    assert_eq!(value(cx, &rig).as_deref(), Some(typed));
    cx.simulate_keystrokes(rig.win, "escape");
    frame(cx, rig.win);
    assert!(!editing(cx, &rig));
    assert_eq!(text_of(cx, &rig, "r1").as_deref(), Some(typed));
    cx.simulate_keystrokes(rig.win, UNDO);
    frame(cx, rig.win);
    assert_eq!(file(cx, &rig).0, before, "one undo takes the label back");
}

/// 84 groups of "ab ", five to a row: more rows than a stored label may have lines.
#[gpui_kit::test]
fn a_label_of_many_rows_shows_them_all(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("r1")));
    replace(cx, &rig, &"ab ".repeat(84));
    assert_eq!(rows(cx, &rig).len(), 17);
    let line = (1.25 * 20.0 * camera(cx, &rig).zoom as f32).round();
    let height = f32::from(overlay_bounds(cx, &rig).size.height);
    assert!(
        (height - 17.0 * line).abs() < 1.0,
        "{height} for 17 of {line}"
    );
}

#[gpui_kit::test]
fn a_free_text_never_wraps(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    replace(cx, &rig, &"ab ".repeat(84));
    assert_eq!(rows(cx, &rig).len(), 1);
}

fn press_editor(cx: &mut TestAppContext, rig: &Rig, at: Px<Pixels>, button: MouseButton) {
    cx.update_window(rig.win, |_, w, cx| {
        let options = ClickOptions::new().with_offset(at).with_button(button);
        w.click_with_options("text-editor", options, cx)
    })
    .unwrap();
    frame(cx, rig.win);
}

/// The right edge of the editor's box, past every row, at half its height so that it is in the
/// window however tall the box is.
fn beside_rows(cx: &mut TestAppContext, rig: &Rig) -> Px<Pixels> {
    let size = overlay_bounds(cx, rig).size;
    point(size.width - px(2.), size.height / 2.)
}

#[gpui_kit::test]
fn a_press_beside_a_wrapped_label_ends_the_session(cx: &mut TestAppContext) {
    let rig = rig(cx);
    for button in [MouseButton::Left, MouseButton::Middle] {
        open(cx, &rig, TextTarget::Element(id("r1")));
        cx.simulate_input(rig.win, "Validates the token");
        let at = beside_rows(cx, &rig);
        press_editor(cx, &rig, at, button);
        assert!(!editing(cx, &rig), "{button:?}");
        assert_eq!(
            text_of(cx, &rig, "r1").as_deref(),
            Some("Validates the token")
        );
        assert_eq!(cx.read(|cx| rig.editor.read(cx).board().len()), 2);
    }
}

#[gpui_kit::test]
fn a_press_right_of_a_short_row_places_the_caret(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("r1")));
    cx.simulate_input(rig.win, "Validates the token");
    cx.simulate_keystrokes(rig.win, "home");
    // "token" ends 60 world units in, the row above it at 156.
    let font_px = 20.0 * camera(cx, &rig).zoom as f32;
    let at = point(px(100.0 / 20.0 * font_px), px(1.5 * 1.25 * font_px));
    let cursor = |cx: &mut TestAppContext| {
        cx.read(|cx| rig.editor.read(cx).text_input().unwrap().read(cx).cursor())
    };
    assert_ne!(cursor(cx), 19);
    press_editor(cx, &rig, at, MouseButton::Left);
    assert!(editing(cx, &rig) && input_focused(cx, &rig));
    assert_eq!(cursor(cx), 19);
}

#[gpui_kit::test]
fn a_press_beside_a_refused_label_keeps_it(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("r1")));
    let long = "x".repeat(TEXT_LINE_CHARS_MAX + 1);
    replace(cx, &rig, &long);
    let at = beside_rows(cx, &rig);
    press_editor(cx, &rig, at, MouseButton::Left);
    assert!(editing(cx, &rig) && input_focused(cx, &rig));
    assert_eq!(value(cx, &rig), Some(long));
    assert_eq!(banner(cx, &rig).as_deref(), Some(CAPS));
}

#[gpui_kit::test]
fn a_press_after_a_label_that_fits_stays_in_the_editor(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("r1")));
    cx.simulate_input(rig.win, "Go");
    let at = beside_rows(cx, &rig);
    press_editor(cx, &rig, at, MouseButton::Left);
    assert!(editing(cx, &rig) && input_focused(cx, &rig));
}

#[gpui_kit::test]
fn a_refused_text_put_back_closes_without_its_banner(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("t1")));
    replace(cx, &rig, &"x".repeat(TEXT_LINE_CHARS_MAX + 1));
    let empty = empty_spot(cx, &rig);
    click_board(cx, &rig, empty, 1);
    assert!(editing(cx, &rig));
    assert_eq!(banner(cx, &rig).as_deref(), Some(CAPS));
    cx.simulate_keystrokes(rig.win, UNDO);
    assert_eq!(value(cx, &rig).as_deref(), Some("hello"));
    click_board(cx, &rig, empty, 1);
    assert!(!editing(cx, &rig));
    assert_eq!(banner(cx, &rig), None);
}

#[gpui_kit::test]
fn an_older_banner_outlives_a_text_closed_unedited(cx: &mut TestAppContext) {
    let rig = rig(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("no shapes".to_owned()));
    cx.update(|cx| rig.editor.update(cx, |e, cx| e.paste(cx)));
    let older = banner(cx, &rig);
    assert!(older.is_some());
    open(cx, &rig, TextTarget::Element(id("t1")));
    cx.simulate_keystrokes(rig.win, "escape");
    frame(cx, rig.win);
    assert!(!editing(cx, &rig));
    assert_eq!(banner(cx, &rig), older);
}

/// A window point at world `at`, as an offset into the editor's box.
fn in_editor(cx: &mut TestAppContext, rig: &Rig, at: (f64, f64)) -> Px<Pixels> {
    let board = board_origin(cx, rig);
    board + offset_of(cx, rig, at) - overlay_bounds(cx, rig).origin
}

fn cursor(cx: &mut TestAppContext, rig: &Rig) -> usize {
    cx.read(|cx| rig.editor.read(cx).text_input().unwrap().read(cx).cursor())
}

/// The kit widens a tab to the next stop, two spaces apart: a group of "ab" and a tab is four
/// characters wide, though it shapes as three.
#[gpui_kit::test]
fn a_press_on_text_after_a_tab_places_the_caret(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("r1")));
    replace(cx, &rig, &"ab\t".repeat(10));
    let shown = rows(cx, &rig);
    assert!(
        shown.len() > 1 && shown[0].starts_with("ab\tab\tab\tab"),
        "{shown:?}"
    );
    let font_px = 20.0 * camera(cx, &rig).zoom as f32;
    // The fourth group starts 144 world units in and its "b" 156.
    let at = point(px(158.0 / 20.0 * font_px), px(0.5 * 1.25 * font_px));
    press_editor(cx, &rig, at, MouseButton::Left);
    assert!(editing(cx, &rig) && input_focused(cx, &rig));
    assert_eq!(cursor(cx, &rig), 10);
}

#[gpui_kit::test]
fn a_label_with_a_tab_that_fits_stays_on_one_row(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("r1")));
    replace(cx, &rig, "ab\tc");
    assert_eq!(rows(cx, &rig), ["ab\tc"]);
}

/// The kit's wrap goes on and off with the label's, under the caret, undo and a composition.
#[gpui_kit::test]
fn wrapping_on_and_off_keeps_the_undo_and_the_composition(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("r1")));
    replace(cx, &rig, "Validates the token");
    assert_eq!(rows(cx, &rig).len(), 2);
    assert_eq!(cursor(cx, &rig), 19);
    cx.simulate_keystrokes(rig.win, UNDO);
    assert_eq!(rows(cx, &rig), [""]);
    cx.simulate_keystrokes(rig.win, INPUT_REDO);
    assert_eq!(rows(cx, &rig), ["Validates the", "token"]);
    for _ in 0.." the token".len() {
        cx.simulate_keystrokes(rig.win, "backspace");
    }
    assert_eq!(rows(cx, &rig), ["Validates"]);
    assert_eq!(cursor(cx, &rig), 9);
    compose(cx, &rig, " the token");
    assert_eq!(rows(cx, &rig).len(), 2);
    assert!(composing(cx, &rig), "the wrap ended the composition");
}

/// The editor opens while a resize is held, so the release changes the box under the session
/// and flips the wrap with the text left alone.
#[gpui_kit::test]
fn a_selection_stands_while_the_wrap_goes_off_and_on(cx: &mut TestAppContext) {
    let mut board = Board::new();
    board
        .insert(labelled("r1", "a1", 0, "Validates the token"))
        .unwrap();
    let rig = rig_of(cx, &board);
    let still = Camera::new((-100.0, -100.0), 1.0);
    cx.update(|cx| rig.editor.update(cx, |e, cx| e.set_camera(still, cx)));
    frame(cx, rig.win);
    let outline = offset_of(cx, &rig, (0.0, 50.0));
    click_board(cx, &rig, outline, 1);
    assert!(selected(cx, &rig, "r1"));
    let (one, two): (&[&str], &[&str]) = (&["Validates the token"], &["Validates the", "token"]);
    for (from, to, before, after) in [(200.0, 300.0, two, one), (300.0, 200.0, one, two)] {
        // The corner's handle sits 4 px outside the box.
        let grip =
            board_origin(cx, &rig) + offset_of(cx, &rig, (from, 100.0)) + point(px(4.), px(4.));
        let end = grip + point(px((to - from) as f32), px(0.));
        let mut mouse = VisualTestContext::from_window(rig.win, cx);
        mouse.simulate_mouse_down(grip, MouseButton::Left, Modifiers::default());
        mouse.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
        open(cx, &rig, TextTarget::Element(id("r1")));
        let input = cx.read(|cx| rig.editor.read(cx).text_input()).unwrap();
        cx.update(|cx| input.update(cx, |s, cx| s.set_selected_range(10..13, cx)));
        assert_eq!(rows(cx, &rig), before);
        mouse.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        assert_eq!(rows(cx, &rig), after, "the release did not flip the wrap");
        assert_eq!(cx.read(|cx| input.read(cx).selected_range()), 10..13);
        cx.simulate_keystrokes(rig.win, "escape");
        frame(cx, rig.win);
        assert!(!editing(cx, &rig));
    }
}

#[gpui_kit::test]
fn a_right_press_beside_the_rows_stays_in_the_editor(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("r1")));
    cx.simulate_input(rig.win, "Validates the token");
    let at = beside_rows(cx, &rig);
    press_editor(cx, &rig, at, MouseButton::Right);
    assert!(editing(cx, &rig));
}

#[gpui_kit::test]
fn a_press_beside_the_rows_is_found_after_a_pan_and_a_zoom(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("r1")));
    cx.simulate_input(rig.win, "Validates the token");
    let moved = Camera::new((-130.0, 40.0), 1.5);
    cx.update(|cx| rig.editor.update(cx, |e, cx| e.set_camera(moved, cx)));
    frame(cx, rig.win);
    // "Validates the" is 156 wide about x = 100, and its space ends at 190.
    let on = in_editor(cx, &rig, (176.0, 138.0));
    press_editor(cx, &rig, on, MouseButton::Left);
    assert!(editing(cx, &rig));
    let past = in_editor(cx, &rig, (194.0, 138.0));
    press_editor(cx, &rig, past, MouseButton::Left);
    assert!(!editing(cx, &rig));
}

#[gpui_kit::test]
fn a_press_beside_the_rows_keeps_what_is_being_composed(cx: &mut TestAppContext) {
    let rig = rig(cx);
    open(cx, &rig, TextTarget::Element(id("r1")));
    cx.simulate_input(rig.win, "Validates the token ");
    compose(cx, &rig, "かな");
    assert!(composing(cx, &rig));
    let at = beside_rows(cx, &rig);
    press_editor(cx, &rig, at, MouseButton::Left);
    assert!(!editing(cx, &rig));
    let typed = "Validates the token かな";
    assert_eq!(text_of(cx, &rig, "r1").as_deref(), Some(typed));
}
