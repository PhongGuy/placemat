//! The in-place text editor in a test window: Escape, composition, keys and commits.

use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, EntityInputHandler as _, TestAppContext,
    WindowOptions,
};
use placemat_app::viewer::editor::BoardEditor;
use placemat_app::viewer::open::open_board;
use placemat_core::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, FontFamily, Kind, Point, Seed, Size,
    TEXT_LINE_CHARS_MAX, Text, ZKey, write,
};
use placemat_core::edit::{TextTarget, editable_text};
use placemat_core::scene::{FixedAdvance, TextMeasure};

const CAPS: &str = "Text can hold at most 16 lines of 256 characters";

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
    cx.update(|cx| {
        gpui_kit::init(cx);
        placemat_app::theme::install(cx);
        placemat_app::viewer::init(cx);
    });
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("t.board");
    std::fs::write(&path, write(&board()).unwrap()).unwrap();
    let measure: Arc<dyn TextMeasure> = Arc::new(FixedAdvance::new(0.6, 1.25));
    let opened = open_board(path, Arc::clone(&measure)).unwrap();
    let (win, editor) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| BoardEditor::new(opened, measure, cx))
            })
        })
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
