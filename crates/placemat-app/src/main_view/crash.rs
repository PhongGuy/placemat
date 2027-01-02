//! The crash report in the window: the look for it at the start, and the row and the dialog that
//! offer it.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::dialog::Dialog;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Div, FocusHandle, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, WeakEntity, Window,
    div, px,
};
use placemat_core::crash::Kept;

use super::{MainView, first_click, frame};
use crate::crash::offer::{Crashes, OFFER, SENDS, look};
use crate::ui::{banner_button, named_button};

/// What the window knows of crash reports.
#[derive(Default)]
pub(super) struct Crash {
    /// The report on offer. Its file may be gone already, once it was copied or taken to the form.
    offer: Option<Arc<Kept>>,
    /// Whether the report was copied, which its buttons then say.
    copied: bool,
    /// The look at the start, which ends with the view.
    _look: Option<Task<()>>,
}

impl Crash {
    /// Looks for a report on the background executor. Does nothing before the app names a folder.
    pub(super) fn start(cx: &mut Context<MainView>) -> Self {
        let folder = cx.try_global::<Crashes>().and_then(|c| c.0.clone());
        Self {
            _look: folder.map(|folder| Self::look_in(folder, cx)),
            ..Self::default()
        }
    }

    /// Looks into `folder`, and once more if the report there may still be taken back by the app
    /// that wrote it. Only once: a file time in the future would ask for it for ever.
    fn look_in(folder: PathBuf, cx: &mut Context<MainView>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let look = async || {
                let folder = folder.clone();
                let looking = cx.background_executor().spawn(async move { look(&folder) });
                looking.await
            };
            let mut found = look().await;
            let wait = found.report.as_ref().map(Kept::settles_in);
            if let Some(wait) = wait.filter(|wait| !wait.is_zero()) {
                cx.background_executor().timer(wait).await;
                found = look().await;
            }
            // An error means the view is gone; the report stays for the next start.
            let _ = this.update(cx, |view, cx| {
                view.crash.offer = found.report.map(Arc::new);
                cx.notify();
            });
        })
    }
}

impl MainView {
    /// The offer of a crash report. The buttons go below the text where both do not fit.
    pub(super) fn crash_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let copied = self.crash.offer.clone()?;
        let theme = cx.theme();
        let (bg, fg) = (theme.warning, theme.warning_foreground);
        let buttons = [
            banner_button("crash-report", "Report on GitHub", bg, fg, cx)
                .on_click(first_click(cx, Self::show_report)),
            banner_button("crash-copy", self.copy_label(), bg, fg, cx)
                .on_click(first_click(cx, move |view, _, cx| {
                    view.copy_report(&copied, cx)
                })),
            banner_button("crash-dismiss", "Dismiss", bg, fg, cx)
                .on_click(first_click(cx, |view, _, cx| view.dismiss_report(cx))),
        ];
        let row = frame("crash-offer", Role::Status, OFFER.into(), bg, fg)
            .flex()
            .flex_wrap()
            .items_start()
            .justify_between()
            .gap_x_2()
            .child(div().flex_1().min_w(px(200.)).child(OFFER))
            .child(div().ml_auto().flex().flex_wrap().gap_1().children(buttons));
        Some(row.test_support().into_any_element())
    }

    fn copy_label(&self) -> &'static str {
        if self.crash.copied {
            "Copied"
        } else {
            "Copy details"
        }
    }

    /// Shows the whole report and what reporting it means, before anything leaves the app.
    fn show_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kept) = self.crash.offer.clone() else {
            return;
        };
        let view = cx.entity().downgrade();
        let focus = [(); 3].map(|()| cx.focus_handle());
        // Opened after the click's dispatch, so the kit's root is free to take the new layer.
        window.defer(cx, |window, cx| {
            // Cancel, or a second Return would send a text nobody has read.
            let [.., cancel] = focus.clone();
            window.open_dialog(cx, move |dialog, window, cx| {
                report_dialog(dialog, &kept, &view, &focus, window, cx)
            });
            window.focus(&cancel, cx);
        });
    }

    /// Copies `kept`. The row stays, since the clipboard may lose it.
    fn copy_report(&mut self, kept: &Arc<Kept>, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(kept.report().text()));
        self.crash.copied = true;
        cx.notify();
        remove_report(kept, cx);
    }

    fn dismiss_report(&mut self, cx: &mut Context<Self>) {
        if let Some(kept) = self.crash.offer.take() {
            remove_report(&kept, cx);
        }
        cx.notify();
    }
}

/// Opens the form with `kept` filled in. The row stays, since the browser may not open.
fn open_form(kept: &Arc<Kept>, cx: &mut App) {
    cx.open_url(&kept.report().issue_url());
    remove_report(kept, cx);
}

/// Removes the file of `kept`. One that stays is offered again at the next start, which says
/// enough.
fn remove_report(kept: &Arc<Kept>, cx: &App) {
    let kept = Arc::clone(kept);
    let removing = async move {
        let _ = kept.remove();
    };
    cx.background_executor().spawn(removing).detach();
}

/// The dialog that shows the whole report `kept`, for this frame. Its buttons have `focus`, in
/// order, and send or copy `kept` itself, so never another text than the one shown.
fn report_dialog(
    dialog: Dialog,
    kept: &Arc<Kept>,
    view: &WeakEntity<MainView>,
    focus: &[FocusHandle; 3],
    window: &Window,
    cx: &App,
) -> Dialog {
    let theme = cx.theme();
    let text = SharedString::from(kept.report().text());
    let report = words("crash-report-text", text)
        .p_2()
        .rounded(theme.radius)
        .bg(theme.muted)
        .test_support();
    let copy = view
        .upgrade()
        .map_or("Copy details", |view| view.read(cx).copy_label());
    let (opened, copied, view) = (Arc::clone(kept), Arc::clone(kept), view.clone());
    let buttons = [
        named_button("crash-report-open")
            .label("Open GitHub")
            .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                open_form(&opened, cx);
            }),
        named_button("crash-report-copy")
            .label(copy)
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |view, cx| view.copy_report(&copied, cx));
            }),
        named_button("crash-report-cancel")
            .label("Cancel")
            .on_click(|_, window, cx| window.close_dialog(cx)),
    ];
    // The kit's focus ring shows only after a key press, and Return must never press a button that
    // is not marked.
    let buttons = buttons.into_iter().zip(focus).map(|(button, focus)| {
        let button = button.track_focus(focus);
        button.when(focus.is_focused(window), |button| button.primary())
    });
    dialog
        .w(px(480.))
        .close_button(false)
        // The second half of a double click on the row's button lands on the backdrop.
        .overlay_closable(false)
        // A plain-text title names the dialog for assistive technology as well as showing it.
        .title("Crash report")
        .child(
            v_flex()
                .gap_3()
                .text_sm()
                .child(report)
                .child(words("crash-report-sends", SENDS.into()).test_support()),
        )
        // Not in the body, which scrolls in a small window and would take the buttons with it.
        .footer(h_flex().flex_wrap().justify_end().gap_2().children(buttons))
}

/// `text`, one line each, read out as a whole. Assistive technology takes a label's words from its
/// value, and the tests and the pilot from its name.
fn words(id: &'static str, text: SharedString) -> Stateful<Div> {
    let lines = text
        .lines()
        .map(|line| div().child(SharedString::from(line.to_owned())));
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Label)
        .aria_label(text.clone())
        .aria_value(text.clone())
        .children(lines)
}
