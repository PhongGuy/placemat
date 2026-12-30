//! The order of the answers. The first is what Return presses, so it must do no harm.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{TestAppContext, fallback_prompt_renderer};

use crate::question_util::{ALL, Asked, Question};
use crate::recovery_timer::turn;

/// An answer's words, and whether Escape gives it.
type Answer = (String, bool);

/// The answers `question` offers, in their order.
fn answers(cx: &mut TestAppContext, question: Question) -> Vec<Answer> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let tell = Rc::clone(&seen);
    let _asked = Asked::new(cx, question, move |cx| {
        cx.set_prompt_builder(move |level, message, detail, answers, handle, window, cx| {
            let answers = answers.iter();
            tell.borrow_mut().push(
                answers
                    .clone()
                    .map(|a| (a.label().to_string(), a.is_cancel()))
                    .collect(),
            );
            fallback_prompt_renderer(
                level,
                message,
                detail,
                answers.as_slice(),
                handle,
                window,
                cx,
            )
        });
    });
    let [answers]: [Vec<Answer>; 1] = seen.take().try_into().expect("not asked once");
    answers
}

#[gpui_kit::test]
fn the_first_answer_does_no_harm(cx: &mut TestAppContext) {
    for question in ALL {
        let want: &[(&str, bool)] = match question {
            Question::SaveChanges => &[("Save", false), ("Don't Save", false), ("Cancel", true)],
            Question::Overwrite => &[("Cancel", true), ("Overwrite", false)],
            Question::Replace => &[("Cancel", true), ("Replace", false)],
            Question::Changed => &[
                ("Not now", true),
                ("Reload", false),
                ("Keep my changes", false),
            ],
            Question::Discard => &[("Cancel", true), ("Discard", false)],
        };
        let got = answers(cx, question);
        let got: Vec<(&str, bool)> = got.iter().map(|(a, esc)| (a.as_str(), *esc)).collect();
        assert_eq!(got, want, "{question:?}");
        // The next question gets a window of its own.
        cx.update(|cx| {
            for window in cx.windows() {
                window
                    .update(cx, |_, window, _| window.remove_window())
                    .unwrap();
            }
        });
        cx.run_until_parked();
    }
}

// Unlike "Keep my changes", which lets a later save replace the file.
#[gpui_kit::test]
fn not_now_changes_nothing_and_a_later_save_still_asks(cx: &mut TestAppContext) {
    let mut asked = Asked::new(cx, Question::Changed, |_| {});
    let before = asked.state();
    cx.simulate_prompt_answer("Not now");
    turn(&asked.window, cx);
    assert!(!cx.has_pending_prompt(), "asked again for the same change");
    assert_eq!(asked.state(), before);
    asked.window.simulate_keystrokes("secondary-s");
    asked.window.run_until_parked();
    let (message, _) = cx.pending_prompt().expect("replaced the file unasked");
    assert_eq!(message, "mine.board changed on disk since you opened it.");
    assert_eq!(asked.state(), before);
}
