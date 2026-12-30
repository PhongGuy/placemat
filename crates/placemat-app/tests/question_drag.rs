//! A drag that is under way when a question opens is given up, on every system.

use gpui_kit::{
    Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px,
};

use crate::question_util::{Asked, Question};
use crate::recovery_timer::turn;

/// On the edge of the box that is drawn, away from its handles.
pub const ON_THE_BOX: Point<Pixels> = point(px(330.), px(300.));

fn drag_to(window: &mut VisualTestContext, x: f32) {
    let to = point(px(x), px(500.));
    window.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
}

pub fn release(window: &mut VisualTestContext, x: f32) {
    let at = point(px(x), px(500.));
    window.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    window.run_until_parked();
}

pub fn start_drag(window: &mut VisualTestContext) {
    window.simulate_mouse_down(ON_THE_BOX, MouseButton::Left, Modifiers::default());
    drag_to(window, 500.);
}

/// The board as its next recovery copy holds it.
pub fn board(asked: &Asked, cx: &TestAppContext) -> String {
    turn(&asked.window, cx);
    let text = std::fs::read_to_string(asked.own_copy()).unwrap();
    let (board, _) = text.split_once("// placemat-recovery").unwrap();
    board.to_owned()
}

#[gpui_kit::test]
fn a_drag_moves_the_box_when_nothing_is_asked(cx: &mut TestAppContext) {
    let mut asked = Asked::unasked(cx);
    let before = board(&asked, cx);
    start_drag(&mut asked.window);
    release(&mut asked.window, 520.);
    assert_ne!(board(&asked, cx), before, "the drag missed the box");
}

/// Asks `question` during a drag, goes on dragging, lets go and answers Cancel.
fn given_up(cx: &mut TestAppContext, question: Question) {
    let mut asked = Asked::unasked(cx);
    let before = board(&asked, cx);
    if question == Question::Replace {
        // A file dialog does not keep the user off the board, so the drag starts behind it.
        asked.pick(cx, |asked| start_drag(&mut asked.window));
    } else {
        start_drag(&mut asked.window);
        asked.ask(cx, question);
    }
    assert!(cx.has_pending_prompt(), "{question:?} was not asked");
    drag_to(&mut asked.window, 600.);
    release(&mut asked.window, 620.);
    cx.simulate_prompt_answer("Cancel");
    asked.window.run_until_parked();
    assert_eq!(board(&asked, cx), before, "{question:?}: the box moved");
}

#[gpui_kit::test]
fn asking_to_save_gives_the_drag_up(cx: &mut TestAppContext) {
    given_up(cx, Question::SaveChanges);
}

#[gpui_kit::test]
fn asking_to_overwrite_gives_the_drag_up(cx: &mut TestAppContext) {
    given_up(cx, Question::Overwrite);
}

#[gpui_kit::test]
fn asking_to_replace_gives_the_drag_up(cx: &mut TestAppContext) {
    given_up(cx, Question::Replace);
}
