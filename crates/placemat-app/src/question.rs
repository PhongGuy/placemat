//! Placemat's own question view: an open question holds the window until it is answered. It
//! stands in for the system's dialogs, which GPUI does not have on Linux.

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, window_corner_radii, window_paddings};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, PromptButton, PromptResponse, Render, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    actions, div, px,
};

use crate::ui::named_button;

actions!(
    question,
    [
        /// Moves the focus to the answer after the focused one, round the end.
        NextAnswer,
        /// Moves the focus to the answer before the focused one, round the start.
        PreviousAnswer,
        /// Gives the answer that cancels, if there is one.
        CancelQuestion,
    ]
);

/// The key context of an open question.
const KEY_CONTEXT: &str = "Question";

/// Draws every question in the window from now on, and holds the window until it is answered.
/// Only the app's own start on Linux calls it: elsewhere the system's dialogs do this.
pub fn install(cx: &mut App) {
    // GPUI hangs a question under the kit's notification layer, so the kit's own Tab reaches it
    // too, and only a binding in a deeper context wins over that one. The board's keys stay off
    // as long as `MainView` has no deferred element inside another, which would be drawn later.
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("tab", NextAnswer, context),
        KeyBinding::new("right", NextAnswer, context),
        KeyBinding::new("down", NextAnswer, context),
        KeyBinding::new("shift-tab", PreviousAnswer, context),
        KeyBinding::new("left", PreviousAnswer, context),
        KeyBinding::new("up", PreviousAnswer, context),
        KeyBinding::new("escape", CancelQuestion, context),
    ]);
    cx.set_prompt_builder(|_, message, detail, answers, handle, window, cx| {
        let view = cx.new(|cx| QuestionView::new(message, detail, answers, cx));
        handle.with_view(view, window, cx)
    });
}

/// One answer and the focus of its button.
struct Answer {
    button: PromptButton,
    focus: FocusHandle,
}

/// A question over the whole window. It emits the index of the answer that is given.
struct QuestionView {
    message: SharedString,
    detail: Option<SharedString>,
    answers: Vec<Answer>,
    /// The focus of the answer that has it, or had it last.
    current: FocusHandle,
}

impl QuestionView {
    /// The question with its first answer as the one to focus.
    fn new(
        message: &str,
        detail: Option<&str>,
        answers: &[PromptButton],
        cx: &mut Context<Self>,
    ) -> Self {
        let answers: Vec<Answer> = answers
            .iter()
            .map(|button| Answer {
                button: button.clone(),
                focus: cx.focus_handle(),
            })
            .collect();
        let current = answers
            .first()
            .map_or_else(|| cx.focus_handle(), |answer| answer.focus.clone());
        QuestionView {
            message: message.to_owned().into(),
            detail: detail.map(|detail| detail.to_owned().into()),
            answers,
            current,
        }
    }

    /// Notes which answer has the focus, and takes it back when none has. Rendering does this
    /// because GPUI draws a changed window before it dispatches a key, so no key goes astray.
    fn hold_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.answers.iter().find(|a| a.focus.is_focused(window)) {
            Some(answer) => self.current = answer.focus.clone(),
            None => window.focus(&self.current, cx),
        }
    }

    /// Focuses the answer `by` places after the current one, round the end.
    fn step(&mut self, by: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.answers.iter().position(|a| a.focus == self.current) else {
            return;
        };
        if let Some(answer) = self.answers.get((at + by) % self.answers.len()) {
            window.focus(&answer.focus, cx);
            cx.notify();
        }
    }

    /// Gives the answer that cancels; a question without one stays open.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(ix) = self.answers.iter().position(|a| a.button.is_cancel()) {
            cx.emit(PromptResponse(ix));
        }
    }
}

impl EventEmitter<PromptResponse> for QuestionView {}

impl Focusable for QuestionView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.current.clone()
    }
}

impl Render for QuestionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.hold_focus(window, cx);
        let theme = cx.theme();
        let answers = self.answers.iter().enumerate().map(|(ix, answer)| {
            named_button(format!("answer-{ix}"))
                .label(answer.button.label().clone())
                .track_focus(&answer.focus)
                // The kit's focus ring shows only after a key press, and Return must never press
                // an answer that is not marked.
                .when(answer.focus == self.current, |button| button.primary())
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(PromptResponse(ix))))
        });
        let text = div()
            .id("question-text")
            .flex()
            .flex_col()
            .gap_2()
            // Shrinks and scrolls, so a long name cannot push the answers out of the window.
            .min_h_0()
            .overflow_y_scroll()
            .child(div().font_semibold().child(self.message.clone()))
            .children(self.detail.clone().map(|detail| {
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(detail)
            }))
            .test_support();
        let panel = div()
            .id("question")
            .accessibility_id("question")
            .role(Role::AlertDialog)
            .aria_label(self.message.clone())
            .when_some(self.detail.clone(), |panel, detail| {
                panel.aria_description(detail)
            })
            .flex()
            .flex_col()
            .gap_4()
            .w(px(440.))
            .max_w_full()
            .max_h_full()
            .p_4()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .child(text)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .children(answers),
            )
            .test_support();
        let backdrop = div()
            .id("question-backdrop")
            .occlude()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .corner_radii(window_corner_radii(window, cx))
            .bg(theme.overlay)
            .child(panel)
            .test_support();
        div()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|view, _: &NextAnswer, window, cx| view.step(1, window, cx)))
            .on_action(cx.listener(|view, _: &PreviousAnswer, window, cx| {
                view.step(view.answers.len().saturating_sub(1), window, cx);
            }))
            .on_action(cx.listener(|view, _: &CancelQuestion, _, cx| view.cancel(cx)))
            // A button takes the repeats of a held key for presses, so a key that was down before
            // the question opened would answer it when let go.
            .capture_key_down(|event, window, _| {
                if event.is_held {
                    window.prevent_default();
                }
            })
            .size_full()
            // The strip around the frame resizes the window, so the backdrop leaves it free.
            .paddings(window_paddings(window))
            // The kit's root styles only what it renders itself, which a question is not.
            .font_family(theme.font_family.clone())
            .text_color(theme.popover_foreground)
            .child(backdrop)
    }
}
