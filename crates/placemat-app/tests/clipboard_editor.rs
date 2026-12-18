//! The board editor's copy, cut, paste and duplicate in a test window, against the test
//! platform's in-memory clipboard.

use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ClipboardItem, Context, Entity, TestAppContext, WindowOptions,
};
use placemat_app::viewer::clipboard::READ_ONLY;
use placemat_app::viewer::editor::BoardEditor;
use placemat_app::viewer::open::open_board;
use placemat_core::board::{
    Board, Boxed, Element, ElementId, Kind, Point, Seed, Size, Text, VERSION, ZKey, load, write,
};
use placemat_core::edit::TextTarget;
use placemat_core::scene::{FixedAdvance, TextMeasure};

type Handler = fn(&mut BoardEditor, &mut Context<BoardEditor>);

const ALL: [Handler; 4] = [
    BoardEditor::copy_selection,
    BoardEditor::cut_selection,
    BoardEditor::paste,
    BoardEditor::duplicate_selection,
];

struct Rig {
    _dir: tempfile::TempDir,
    win: AnyWindowHandle,
    editor: Entity<BoardEditor>,
}

fn el(i: &str, z: &str, kind: Kind) -> Element {
    let id = ElementId::new(i).unwrap();
    Element::new(id, Seed::new(1).unwrap(), ZKey::new(z).unwrap(), kind)
}

fn boxed(i: &str, z: &str, x: i32, y: i32) -> Element {
    el(
        i,
        z,
        Kind::Rect(Boxed::new(Point::new(x, y), Size::new(200, 100))),
    )
}

/// t1: a text at (0, 0); r1: a 200 x 100 box at (0, 100).
fn board_text() -> String {
    let mut board = Board::new();
    let t = Text::new(Point::new(0, 0), "hello".to_owned());
    board.insert(el("t1", "a1", Kind::Text(t))).unwrap();
    board.insert(boxed("r1", "a2", 0, 100)).unwrap();
    write(&board).unwrap()
}

/// Boxes p and q, the shapes the tests paste.
fn shapes_text() -> String {
    let mut board = Board::new();
    board.insert(boxed("p", "a1", 300, 0)).unwrap();
    board.insert(boxed("q", "a2", 300, 200)).unwrap();
    write(&board).unwrap()
}

fn frame(cx: &mut TestAppContext, win: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(win, |_, w, cx| w.render_frame(cx))
        .unwrap();
}

/// `text` opened in a test window, framed and focused, measured at a fixed advance.
fn rig(cx: &mut TestAppContext, text: &str) -> Rig {
    cx.update(|cx| {
        placemat_app::theme::init_kit(cx);
        placemat_app::theme::install(cx);
        placemat_app::viewer::init(cx);
    });
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("c.board");
    std::fs::write(&path, text).unwrap();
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

fn set_clipboard(cx: &mut TestAppContext, text: &str) {
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned())));
}

fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| cx.read_from_clipboard())
        .and_then(|i| i.text())
}

fn act(cx: &mut TestAppContext, rig: &Rig, handler: Handler) {
    cx.update(|cx| rig.editor.update(cx, handler));
    frame(cx, rig.win);
}

fn shapes(cx: &mut TestAppContext, rig: &Rig) -> usize {
    cx.read(|cx| rig.editor.read(cx).board().len())
}

fn selected(cx: &mut TestAppContext, rig: &Rig) -> usize {
    cx.read(|cx| rig.editor.read(cx).document().selection().len())
}

fn banner(cx: &mut TestAppContext, rig: &Rig) -> Option<String> {
    cx.read(|cx| rig.editor.read(cx).edit_error().map(|s| s.to_string()))
}

fn copied_len(text: &str) -> usize {
    load(text.as_bytes()).unwrap().board.len()
}

#[gpui_kit::test]
fn paste_adds_the_clipboard_shapes_and_selects_them(cx: &mut TestAppContext) {
    let rig = rig(cx, &board_text());
    set_clipboard(cx, &shapes_text());
    act(cx, &rig, BoardEditor::paste);
    assert_eq!(shapes(cx, &rig), 4);
    assert_eq!(selected(cx, &rig), 2);
    assert_eq!(banner(cx, &rig), None);
}

#[gpui_kit::test]
fn copy_writes_the_selection_to_the_clipboard(cx: &mut TestAppContext) {
    let rig = rig(cx, &board_text());
    set_clipboard(cx, &shapes_text());
    act(cx, &rig, BoardEditor::paste);
    set_clipboard(cx, "other");
    act(cx, &rig, BoardEditor::copy_selection);
    let text = clipboard(cx).unwrap();
    assert!(
        text.starts_with(&format!("placemat-board version={VERSION}\n")),
        "{text}"
    );
    assert_eq!(copied_len(&text), 2);
    assert_eq!(shapes(cx, &rig), 4, "copy leaves the board alone");
}

#[gpui_kit::test]
fn cut_copies_the_selection_then_deletes_it(cx: &mut TestAppContext) {
    let rig = rig(cx, &board_text());
    set_clipboard(cx, &shapes_text());
    act(cx, &rig, BoardEditor::paste);
    set_clipboard(cx, "other");
    act(cx, &rig, BoardEditor::cut_selection);
    assert_eq!(shapes(cx, &rig), 2);
    assert_eq!(copied_len(&clipboard(cx).unwrap()), 2);
}

#[gpui_kit::test]
fn cut_with_nothing_selected_leaves_the_board_and_the_clipboard(cx: &mut TestAppContext) {
    let rig = rig(cx, &board_text());
    set_clipboard(cx, "keep");
    act(cx, &rig, BoardEditor::cut_selection);
    assert_eq!(shapes(cx, &rig), 2);
    assert_eq!(clipboard(cx).as_deref(), Some("keep"));
}

#[gpui_kit::test]
fn duplicate_adds_a_selected_copy_and_leaves_the_clipboard(cx: &mut TestAppContext) {
    let rig = rig(cx, &board_text());
    set_clipboard(cx, &shapes_text());
    act(cx, &rig, BoardEditor::paste);
    act(cx, &rig, BoardEditor::duplicate_selection);
    assert_eq!(shapes(cx, &rig), 6);
    assert_eq!(selected(cx, &rig), 2);
    assert_eq!(clipboard(cx), Some(shapes_text()));
}

#[gpui_kit::test]
fn a_read_only_board_refuses_all_four_and_changes_nothing(cx: &mut TestAppContext) {
    let newer = board_text().replacen(
        &format!("version={VERSION}"),
        &format!("version={}", VERSION + 1),
        1,
    );
    let rig = rig(cx, &newer);
    set_clipboard(cx, &shapes_text());
    for handler in ALL {
        cx.update(|cx| rig.editor.update(cx, |e, cx| e.dismiss_edit_error(cx)));
        act(cx, &rig, handler);
        assert_eq!(banner(cx, &rig).as_deref(), Some(READ_ONLY));
        assert_eq!(shapes(cx, &rig), 2);
        assert_eq!(
            clipboard(cx),
            Some(shapes_text()),
            "copy and cut left it alone"
        );
    }
}

#[gpui_kit::test]
fn nothing_happens_while_a_text_session_is_open(cx: &mut TestAppContext) {
    let rig = rig(cx, &board_text());
    set_clipboard(cx, &shapes_text());
    act(cx, &rig, BoardEditor::paste);
    let t1 = TextTarget::Element(ElementId::new("t1").unwrap());
    cx.update_window(rig.win, |_, w, cx| {
        rig.editor.update(cx, |e, cx| e.edit_text(t1, w, cx))
    })
    .unwrap();
    frame(cx, rig.win);
    for handler in ALL {
        act(cx, &rig, handler);
        assert!(cx.read(|cx| rig.editor.read(cx).is_editing_text()));
        assert_eq!(shapes(cx, &rig), 4);
        assert_eq!(clipboard(cx), Some(shapes_text()));
        assert_eq!(banner(cx, &rig), None);
    }
}
