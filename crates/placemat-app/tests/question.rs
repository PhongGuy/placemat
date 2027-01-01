//! Placemat's own question view, which holds the window until it is answered. It is installed here
//! after the window opened, and then draws on every system.

use gpui_kit::component::window_paddings;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Decorations, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, Pixels, Point, PromptLevel, Role,
    ScrollDelta, ScrollEvent, TestAppContext, Tiling, VisualTestContext, point, px, size,
};
use placemat_app::question::install;

use crate::question_drag::{ON_THE_BOX, board, release, start_drag};
use crate::question_util::{ALL, Asked, Question};
use crate::recovery_timer::turn;
use crate::recovery_util::{copies, shapes, shown, title};

const ANSWERS: [&str; 3] = ["answer-0", "answer-1", "answer-2"];

/// The window with `question` drawn by the app.
fn asked(cx: &mut TestAppContext, question: Question) -> Asked {
    let mut asked = Asked::new(cx, question, install);
    assert!(is_open(&mut asked.window), "{question:?} is not drawn");
    asked
}

fn is_open(window: &mut VisualTestContext) -> bool {
    window.run_until_parked();
    window.update(|window, _| window.has_active_prompt())
}

/// Presses and releases each of `keys`, then lets what they start settle.
fn press(window: &mut VisualTestContext, keys: &str) {
    for key in keys.split(' ') {
        window.update(|window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        });
        window.run_until_parked();
    }
}

/// The index of the answer that has the focus.
fn focused(window: &mut VisualTestContext) -> Option<usize> {
    window.update(|window, cx| {
        // The second frame shows what the first one did about the focus.
        window.render_frame(cx);
        window.render_frame(cx);
        ANSWERS.iter().position(|id| {
            let answer = window.try_find(*id);
            answer.and_then(|answer| answer.focused()) == Some(true)
        })
    })
}

/// Fails unless `at` lies beside the question, where only the backdrop keeps a press off.
fn beside(window: &mut VisualTestContext, at: Point<Pixels>) {
    if let Some(question) = shown(window, "question") {
        assert!(
            !question.bounds().contains(&at),
            "{at:?} is on the question"
        );
    }
}

#[gpui_kit::test]
fn a_drag_behind_the_question_moves_nothing(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::SaveChanges);
    let before = board(&asked, cx);
    beside(&mut asked.window, ON_THE_BOX);
    start_drag(&mut asked.window);
    release(&mut asked.window, 520.);
    assert_eq!(board(&asked, cx), before);
    assert!(is_open(&mut asked.window));
}

#[gpui_kit::test]
fn a_button_behind_the_question_does_nothing(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::SaveChanges);
    let window = &mut asked.window;
    let at = shown(window, "tool-rect").unwrap().bounds().center();
    beside(window, at);
    window.simulate_click(at, Modifiers::default());
    let tool = shown(window, "tool-rect").unwrap();
    assert_eq!(tool.checked(), Some(false), "the tool was picked");
}

#[gpui_kit::test]
fn the_wheel_behind_the_question_does_not_zoom(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::SaveChanges);
    let before = board(&asked, cx);
    let at = point(px(100.), px(500.));
    beside(&mut asked.window, at);
    asked.window.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Lines(point(0., 9.)),
        ..Default::default()
    });
    press(&mut asked.window, "escape");
    assert!(!is_open(&mut asked.window));
    // The box is found where it was drawn only while the view has not moved.
    start_drag(&mut asked.window);
    release(&mut asked.window, 520.);
    assert_ne!(board(&asked, cx), before, "the view moved");
}

#[gpui_kit::test]
fn the_board_gets_no_keys_not_even_after_a_press_on_it(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::SaveChanges);
    let before = board(&asked, cx);
    press(&mut asked.window, "delete");
    beside(&mut asked.window, ON_THE_BOX);
    asked
        .window
        .simulate_click(ON_THE_BOX, Modifiers::default());
    press(&mut asked.window, "delete");
    assert_eq!(board(&asked, cx), before);
    assert_eq!(focused(&mut asked.window), Some(0));
}

// Asked past the view, which refuses to save while its own question is open: here only the place of
// the question keeps the keys off.
#[gpui_kit::test]
fn the_keys_of_the_board_stay_off_it_while_a_question_is_open(cx: &mut TestAppContext) {
    let mut asked = Asked::unasked(cx);
    cx.update(install);
    let before = (asked.state(), board(&asked, cx));
    let answer = asked.window.update(|window, cx| {
        let answers = ["Cancel", "Go on"];
        window.prompt(PromptLevel::Warning, "Go on?", None, &answers, cx)
    });
    press(&mut asked.window, "delete secondary-s");
    assert!(is_open(&mut asked.window));
    assert_eq!(asked.state(), before.0, "a key reached the board");
    assert_eq!(board(&asked, cx), before.1);
    // The same keys work once it is answered.
    press(&mut asked.window, "escape secondary-s delete");
    drop(answer);
    assert_eq!(asked.state().file, 2, "not saved");
    assert_ne!(board(&asked, cx), before.1, "nothing deleted");
}

#[gpui_kit::test]
fn return_and_escape_do_no_harm_in_any_question(cx: &mut TestAppContext) {
    for question in ALL {
        for key in ["enter", "space", "escape"] {
            let mut asked = Asked::unasked(cx);
            cx.update(install);
            asked.ask(cx, question);
            let before = asked.state();
            assert_eq!(focused(&mut asked.window), Some(0), "{question:?}");
            press(&mut asked.window, key);
            assert!(!is_open(&mut asked.window), "{question:?}: {key}");
            let after = asked.state();
            if question == Question::SaveChanges && key != "escape" {
                assert_eq!(
                    (after.file, after.title.as_str()),
                    (2, "Untitled - Placemat")
                );
            } else {
                assert_eq!(after, before, "{question:?}: {key}");
            }
            asked.close();
        }
    }
}

/// How many shapes the board's own file and the other file have once the answer `at` is given, the
/// title then, and whether the offered copy is left. The file changed outside has four.
fn after(question: Question, at: usize) -> (usize, usize, &'static str, bool) {
    let (shown, unsaved) = ("mine.board - Placemat", "*mine.board - Placemat");
    let file = match question {
        Question::Overwrite | Question::Changed => 4,
        Question::SaveChanges | Question::Replace | Question::Discard => 1,
    };
    match (question, at) {
        (Question::SaveChanges, 0) => (2, 3, "Untitled - Placemat", true),
        (Question::SaveChanges, 1) => (1, 3, "Untitled - Placemat", true),
        (Question::Overwrite, 1) => (2, 3, shown, true),
        (Question::Replace, 1) => (1, 2, "other.board - Placemat", true),
        (Question::Changed, 1) => (4, 3, shown, true),
        (Question::Discard, 1) => (1, 3, unsaved, false),
        // The cancelling answers, and Keep my changes, which shows only at the next save.
        _ => (file, 3, unsaved, true),
    }
}

// Return and Space give the marked answer and no other, however it came to be marked, and Escape
// gives the cancelling one from anywhere.
#[gpui_kit::test]
fn return_and_space_give_the_marked_answer_and_escape_cancels(cx: &mut TestAppContext) {
    for question in ALL {
        let (answers, cancel) = match question {
            Question::SaveChanges => (3, 2),
            Question::Changed => (3, 0),
            Question::Overwrite | Question::Replace | Question::Discard => (2, 0),
        };
        for tabs in 0..answers {
            for key in ["enter", "space", "escape"] {
                let mut asked = asked(cx, question);
                for _ in 0..tabs {
                    press(&mut asked.window, "tab");
                }
                let said = format!("{question:?}: {tabs} tabs, {key}");
                assert_eq!(focused(&mut asked.window), Some(tabs), "{said}");
                press(&mut asked.window, key);
                assert!(!is_open(&mut asked.window), "{said}");
                let given = if key == "escape" { cancel } else { tabs };
                let state = asked.state();
                assert_eq!(
                    (state.file, state.other, state.title.as_str(), state.copy),
                    after(question, given),
                    "{said}"
                );
                if question == Question::Changed && given != 1 {
                    // Only Keep my changes lets a save replace the file unasked.
                    press(&mut asked.window, "secondary-s");
                    assert_eq!(
                        is_open(&mut asked.window),
                        given == 0,
                        "{said}, then a save"
                    );
                }
                asked.close();
            }
        }
    }
}

// A key that was already down when the question opened was not meant for it.
#[gpui_kit::test]
fn letting_a_key_go_answers_nothing(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::SaveChanges);
    for key in ["enter", "space"] {
        key_up(&mut asked.window, key);
        assert!(is_open(&mut asked.window), "{key}");
    }
}

fn key_down(window: &mut VisualTestContext, key: &'static str, is_held: bool) {
    window.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse(key).unwrap(),
        is_held,
        prefer_character_input: false,
    });
}

fn key_up(window: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    window.simulate_event(KeyUpEvent { keystroke });
}

// The repeats of a key held since before the question are not presses, whoever lets it go.
#[gpui_kit::test]
fn a_key_held_since_before_the_question_answers_nothing(cx: &mut TestAppContext) {
    for key in ["enter", "space"] {
        let mut asked = asked(cx, Question::SaveChanges);
        let window = &mut asked.window;
        key_down(window, key, true);
        key_down(window, key, true);
        key_up(window, key);
        assert!(is_open(window), "{key} answered");
        // A fresh press answers, also when it is held long enough to repeat.
        key_down(window, key, false);
        key_down(window, key, true);
        key_up(window, key);
        assert!(!is_open(window), "a fresh {key} did not answer");
        asked.close();
    }
}

#[gpui_kit::test]
fn tab_and_the_arrows_go_round_the_answers(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::SaveChanges);
    let window = &mut asked.window;
    assert_eq!(focused(window), Some(0));
    for (key, want) in [
        ("tab", 1),
        ("tab", 2),
        ("tab", 0),
        ("shift-tab", 2),
        ("shift-tab", 1),
        ("right", 2),
        ("right", 0),
        ("left", 2),
        ("left", 1),
        ("down", 2),
        ("up", 1),
    ] {
        press(window, key);
        assert_eq!(focused(window), Some(want), "after {key}");
    }
    // The second answer is Don't Save.
    press(window, "enter");
    let after = asked.state();
    assert_eq!(
        (after.file, after.title.as_str()),
        (1, "Untitled - Placemat")
    );
}

#[gpui_kit::test]
fn escape_cancels_from_any_answer(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::SaveChanges);
    let before = asked.state();
    press(&mut asked.window, "tab escape");
    assert!(!is_open(&mut asked.window));
    assert_eq!(asked.state(), before);
}

#[gpui_kit::test]
fn an_answer_can_be_clicked(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::SaveChanges);
    let answer = shown(&mut asked.window, "answer-1").expect("no such answer");
    asked
        .window
        .simulate_click(answer.bounds().center(), Modifiers::default());
    assert!(!is_open(&mut asked.window));
    let after = asked.state();
    assert_eq!(
        (after.file, after.title.as_str()),
        (1, "Untitled - Placemat")
    );
}

#[gpui_kit::test]
fn focus_that_strays_comes_back_to_the_same_answer(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::SaveChanges);
    let window = &mut asked.window;
    press(window, "tab");
    window.update(|window, cx| window.focus(&cx.focus_handle(), cx));
    assert_eq!(focused(window), Some(1), "after another element took it");
    window.update(|window, cx| window.blur(cx));
    assert_eq!(focused(window), Some(1), "after nothing had it");
    // As when the window is left for another one and comes back.
    window.deactivate_window();
    assert_eq!(focused(window), Some(1), "after the window was left");
    window.update(|window, _| window.activate_window());
    assert_eq!(focused(window), Some(1), "after the window came back");
}

#[gpui_kit::test]
fn the_board_has_the_keys_again_after_the_answer(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::SaveChanges);
    press(&mut asked.window, "escape");
    press(&mut asked.window, "secondary-z");
    let title = title(&mut asked.window);
    assert_eq!(
        title, "mine.board - Placemat",
        "undo did not reach the board"
    );
}

#[gpui_kit::test]
fn a_question_can_follow_the_answer_to_another(cx: &mut TestAppContext) {
    let mut asked = Asked::unasked(cx);
    cx.update(install);
    // The file changes outside, so saving on the way out asks once more.
    asked.change_the_file();
    asked.ask(cx, Question::SaveChanges);
    let before = asked.state();
    press(&mut asked.window, "enter");
    let question = shown(&mut asked.window, "question").expect("nothing more was asked");
    let message = "mine.board changed on disk since you opened it.";
    assert_eq!(question.label(), Some(message));
    assert_eq!(focused(&mut asked.window), Some(0));
    press(&mut asked.window, "enter");
    assert!(!is_open(&mut asked.window));
    assert_eq!(asked.state(), before);
}

#[gpui_kit::test]
fn the_question_is_a_dialog_with_its_text_and_named_answers(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::Changed);
    let window = &mut asked.window;
    let question = shown(window, "question").expect("no dialog");
    assert_eq!(question.role(), Some(Role::AlertDialog));
    assert_eq!(question.author_id(), Some("question"));
    assert_eq!(question.label(), Some("mine.board changed on disk."));
    let detail = "Reloading discards your unsaved changes.";
    assert_eq!(question.description(), Some(detail));
    for (id, name) in ANSWERS
        .into_iter()
        .zip(["Not now", "Reload", "Keep my changes"])
    {
        let answer = shown(window, id).expect("a missing answer");
        assert_eq!(
            (answer.role(), answer.label()),
            (Some(Role::Button), Some(name))
        );
        assert_eq!(answer.author_id(), Some(id));
    }
}

#[gpui_kit::test]
fn a_long_question_fits_the_smallest_window(cx: &mut TestAppContext) {
    let mut asked = Asked::unasked(cx);
    cx.update(install);
    let window = &mut asked.window;
    window.simulate_resize(size(px(480.), px(320.)));
    for word in ["W".repeat(4096), "word ".repeat(800)] {
        let answer = window.update(|window, cx| {
            let answers = ["Save", "Don't Save", "Cancel"];
            window.prompt(PromptLevel::Warning, &word, Some(&word), &answers, cx)
        });
        let question = shown(window, "question").expect("no question").bounds();
        let whole = window.update(|window, _| window.viewport_size());
        assert!(
            question.left() >= px(0.) && question.right() <= whole.width,
            "{question:?}"
        );
        assert!(
            question.top() >= px(0.) && question.bottom() <= whole.height,
            "{question:?}"
        );
        for id in ANSWERS {
            let answer = shown(window, id).expect("a missing answer").bounds();
            assert!(question.contains(&answer.origin), "{id}: {answer:?}");
            assert!(
                question.contains(&answer.bottom_right()),
                "{id}: {answer:?}"
            );
        }
        press(window, "escape");
        drop(answer);
    }
}

// The strip around the frame resizes the window, and has to go on doing so. The kit keeps one on
// Linux only; elsewhere the backdrop covers the whole window.
#[gpui_kit::test]
fn the_backdrop_covers_the_frame_but_not_the_strip_that_resizes(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::SaveChanges);
    let window = &mut asked.window;
    for tiling in [Tiling::default(), Tiling::tiled()] {
        let handle = window.update(|window, _| window.window_handle());
        cx.simulate_window_decorations_change(handle, Decorations::Client { tiling });
        let backdrop = shown(window, "question-backdrop")
            .expect("no backdrop")
            .bounds();
        let (edges, whole) =
            window.update(|window, _| (window_paddings(window), window.viewport_size()));
        let strip = cfg!(target_os = "linux") && !tiling.top;
        assert_eq!(edges.top > px(0.), strip, "{tiling:?}");
        assert_eq!(backdrop.origin, point(edges.left, edges.top), "{tiling:?}");
        let end = point(whole.width - edges.right, whole.height - edges.bottom);
        assert_eq!(backdrop.bottom_right(), end, "{tiling:?}");
    }
}

#[gpui_kit::test]
fn recovery_copies_go_on_behind_the_question(cx: &mut TestAppContext) {
    let mut asked = asked(cx, Question::SaveChanges);
    let folder = asked.own_folder();
    let before = copies(&folder).len();
    turn(&asked.window, cx);
    assert_eq!(copies(&folder).len(), before + 1);
    assert!(is_open(&mut asked.window));
}

// The session can end while the question is open, and then nobody answers it.
#[gpui_kit::test]
fn a_quit_with_the_question_open_leaves_the_last_copy(cx: &mut TestAppContext) {
    let mut asked = Asked::unasked(cx);
    cx.update(install);
    asked.window.simulate_keystrokes("secondary-q");
    assert!(is_open(&mut asked.window));
    // Only the copy on offer is there.
    assert_eq!(copies(&asked.own_folder()).len(), 1);
    cx.quit();
    assert_eq!(shapes(&asked.own_copy()), 2);
}
