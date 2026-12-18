//! When the editor asks for a repaint: an edit that changes nothing on screen asks for none,
//! and a gesture that ends always asks for one.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, InputEvent, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point as Px, Subscription, TestAppContext, WindowOptions,
    point, px,
};
use placemat_app::viewer::editor::BoardEditor;
use placemat_app::viewer::open::open_board;
use placemat_core::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Point, Seed, Size, VERSION,
    ZKey, write,
};
use placemat_core::scene::{FixedAdvance, TextMeasure};

/// The board format's largest coordinate; a box this close to it cannot move far right.
const COORD_MAX: i32 = 1 << 24;

struct Rig {
    _dir: tempfile::TempDir,
    win: AnyWindowHandle,
    editor: Entity<BoardEditor>,
    notified: Rc<Cell<usize>>,
    _counting: Subscription,
}

fn id(s: &str) -> ElementId {
    ElementId::new(s).unwrap()
}

/// One filled 200 x 100 box "r" at `x`, 0, so a press anywhere inside it hits it.
fn one_box(x: i32) -> Board {
    let mut b = Boxed::new(Point::new(x, 0), Size::new(200, 100));
    b.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Solid,
    };
    let mut board = Board::new();
    board
        .insert(Element::new(
            id("r"),
            Seed::new(1).unwrap(),
            ZKey::new("a1").unwrap(),
            Kind::Rect(b),
        ))
        .unwrap();
    board
}

/// `text` opened in a focused test window, with every notify of the editor counted.
fn rig(cx: &mut TestAppContext, text: &str) -> Rig {
    cx.update(|cx| {
        placemat_app::theme::init_kit(cx);
        placemat_app::theme::install(cx);
        placemat_app::viewer::init(cx);
    });
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("t.board");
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
    let notified = Rc::new(Cell::new(0));
    let count = Rc::clone(&notified);
    let counting = cx.update(|cx| cx.observe(&editor, move |_, _| count.set(count.get() + 1)));
    Rig {
        _dir: dir,
        win,
        editor,
        notified,
        _counting: counting,
    }
}

fn frame(cx: &mut TestAppContext, win: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(win, |_, w, cx| w.render_frame(cx))
        .unwrap();
}

/// The board's centre in window coordinates, where the fitted box sits.
fn middle(cx: &mut TestAppContext, rig: &Rig) -> Px<Pixels> {
    cx.update_window(rig.win, |_, w, _| w.find("board").bounds().center())
        .unwrap()
}

/// Dispatches one pointer event to the window and lets its effects settle, without a frame.
fn send(cx: &mut TestAppContext, rig: &Rig, event: impl InputEvent) {
    cx.update_window(rig.win, |_, w, cx| {
        w.dispatch_event(event.to_platform_input(), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn down(at: Px<Pixels>) -> MouseDownEvent {
    MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    }
}

fn up(at: Px<Pixels>) -> MouseUpEvent {
    MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count: 1,
    }
}

fn held_at(at: Px<Pixels>) -> MouseMoveEvent {
    MouseMoveEvent {
        position: at,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    }
}

fn box_at(cx: &mut TestAppContext, rig: &Rig) -> Point {
    cx.read(|cx| {
        let Kind::Rect(b) = &rig.editor.read(cx).board().get(&id("r")).unwrap().kind else {
            panic!("r is a box");
        };
        b.at
    })
}

#[gpui_kit::test]
fn a_delete_refused_by_a_read_only_board_asks_for_no_repaint(cx: &mut TestAppContext) {
    // A format version newer than this build writes opens the board read-only.
    let text = write(&one_box(0)).unwrap().replacen(
        &format!("version={VERSION}"),
        &format!("version={}", VERSION + 1),
        1,
    );
    let rig = rig(cx, &text);
    let at = middle(cx, &rig);
    send(cx, &rig, down(at));
    send(cx, &rig, up(at));
    frame(cx, rig.win);
    let selected = cx.read(|cx| rig.editor.read(cx).document().selection().len());
    assert_eq!(selected, 1, "a read-only board still selects");

    rig.notified.set(0);
    cx.simulate_keystrokes(rig.win, "delete");
    cx.run_until_parked();
    assert!(cx.read(|cx| rig.editor.read(cx).board().get(&id("r")).is_some()));
    assert_eq!(
        rig.notified.get(),
        0,
        "nothing changed, so nothing repaints"
    );
}

#[gpui_kit::test]
fn a_move_refused_at_release_still_repaints_to_drop_its_preview(cx: &mut TestAppContext) {
    let rig = rig(cx, &write(&one_box(COORD_MAX - 10)).unwrap());
    let from = middle(cx, &rig);
    let to = point(from.x + px(400.), from.y);
    send(cx, &rig, down(from));
    let selected = cx.read(|cx| rig.editor.read(cx).document().selection().len());
    assert_eq!(selected, 1, "the press grabs the box");
    send(cx, &rig, held_at(to));
    frame(cx, rig.win);
    assert!(
        !cx.read(|cx| rig.editor.read(cx).is_idle()),
        "the move is under way"
    );

    rig.notified.set(0);
    send(cx, &rig, up(to));
    assert_eq!(
        box_at(cx, &rig),
        Point::new(COORD_MAX - 10, 0),
        "the move past the board's edge is refused"
    );
    assert!(rig.notified.get() > 0, "the dropped preview repaints");
}
