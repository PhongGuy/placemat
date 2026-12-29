//! The recovery copies in the window: the look for them at the start, the rows that offer them or
//! say which could not be opened or removed, and what Discard and Later do.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::Button;
use gpui_kit::{
    AnyElement, Context, Hsla, IntoElement as _, ParentElement as _, PromptLevel, Role,
    SharedString, Styled as _, Task, TestSupportExt as _, Window, div,
};

use super::{MainView, Pending, banner};
use crate::recovery::{
    DISCARD_ANSWERS, Kind, Look, Offers, Recovery, StuckNotes, copy_name, discard_question, look,
    offer_text,
};
use crate::ui::banner_button;

/// How long after a look that could not open everything the second one starts. Another window that
/// is just starting or closing may hold an entry for a moment.
const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// What the window knows of the recovery copies. Each offer keeps its copy locked while it lives.
#[derive(Default)]
pub(super) struct Copies {
    offers: Offers,
    /// What to say about the copies that could not be opened, until dismissed.
    unread: Option<SharedString>,
    /// What to say about the copies that could not be removed.
    stuck: StuckNotes,
    /// The work under way, which ends with the view.
    _tasks: Vec<Task<()>>,
}

impl Copies {
    /// Starts looking for copies on the background executor, and once more later if some could
    /// not be opened. Without a recovery folder there is nothing to look for.
    pub(super) fn start(window: &mut Window, cx: &mut Context<MainView>) -> Self {
        let folder = cx
            .try_global::<Recovery>()
            .and_then(|recovery| recovery.folder().map(ToOwned::to_owned));
        let Some(folder) = folder else {
            return Self::default();
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            let first = {
                let folder = folder.clone();
                cx.background_executor()
                    .spawn(async move { look(&folder) })
                    .await
            };
            // What could not be opened may only have been busy, so it is not said yet.
            let again = first.unread.is_some();
            let seen = this.update(cx, |view, cx| {
                view.copies.offers.add(first.offers);
                cx.notify();
            });
            if seen.is_err() || !again {
                return;
            }
            cx.background_executor().timer(LOOK_AGAIN).await;
            // The offers held keep their locks, so this look finds only what the first did not.
            let Look { offers, unread } = cx
                .background_executor()
                .spawn(async move { look(&folder) })
                .await;
            // An error means the view is gone; the offers go with it and let go of their locks.
            let _ = this.update(cx, |view, cx| {
                view.copies.offers.add(offers);
                view.copies.unread = unread.map(SharedString::from);
                cx.notify();
            });
        });
        Self {
            _tasks: vec![task],
            ..Self::default()
        }
    }
}

impl MainView {
    /// Asks whether to remove the first offer's copy for good, and removes it only on a Discard.
    /// Does nothing while another prompt or dialog is up or work on an offer runs. A failed removal
    /// says why and keeps the offer for another try.
    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let Some(offer) = self.copies.offers.begin() else {
            return;
        };
        let found = offer.found;
        let name = copy_name(&found);
        let answer = window.prompt(
            PromptLevel::Warning,
            &discard_question(&name),
            Some("It cannot be brought back."),
            &DISCARD_ANSWERS,
            cx,
        );
        self.pending = Some(Pending::Confirm);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            // Fails when the window went away meanwhile, and then nothing may be removed.
            let confirmed = this.update_in(cx, |view, _, cx| {
                view.pending = None;
                // A prompt that closed without an answer is an error here, and keeps the copy.
                let confirmed = matches!(answer, Ok(1));
                if !confirmed {
                    view.copies.offers.end();
                }
                cx.notify();
                confirmed
            });
            if !matches!(confirmed, Ok(true)) {
                return;
            }
            let removed = {
                let found = Arc::clone(&found);
                cx.background_executor()
                    .spawn(async move { found.discard() })
                    .await
            };
            // An error means the view is gone, and its offers with it.
            let _ = this.update(cx, |view, cx| {
                let copies = &mut view.copies;
                match removed {
                    Ok(()) => {
                        copies.offers.take(found.file());
                        copies.stuck.offer_gone(found.file());
                    }
                    Err(e) => copies
                        .stuck
                        .discard_failed(found.file(), &name, &e.to_string()),
                }
                copies.offers.end();
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts the first offer away for this window, unchanged, and lets go of its lock so that
    /// another window can offer it. Does nothing while a prompt or dialog is up or work runs.
    fn later(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        if let Some(offer) = self.copies.offers.put_away() {
            self.copies.stuck.offer_gone(offer.found.file());
            cx.notify();
        }
    }

    /// The rows about recovery copies: the first offer, then what could not be opened, then what
    /// could not be removed.
    pub(super) fn copies_banners(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        self.offer_banner(cx)
            .into_iter()
            .chain(self.unread_banner(cx))
            .chain(self.stuck_banner(cx))
            .collect()
    }

    /// The offer of the newest copy, with Restore only when this build can restore it.
    fn offer_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (offer, more) = self.copies.offers.first()?;
        let found = &offer.found;
        // A time in the future gives no age, and the text then leaves it out.
        let age = found
            .time()
            .and_then(|time| SystemTime::now().duration_since(time).ok());
        let text = offer_text(offer.kind, &copy_name(found), age, found.file(), more);
        let theme = cx.theme();
        let ready = offer.kind == Kind::Ready;
        let (role, bg, fg) = if ready {
            (Role::Status, theme.info, theme.info_foreground)
        } else {
            (Role::Alert, theme.danger, theme.danger_foreground)
        };
        let restore = ready.then(|| banner_button("recovery-restore", "Restore", bg, fg, cx));
        let discard = banner_button("recovery-discard", "Discard", bg, fg, cx)
            .on_click(cx.listener(|view, _, window, cx| view.discard(window, cx)));
        let later = banner_button("recovery-later", "Later", bg, fg, cx)
            .on_click(cx.listener(|view, _, _, cx| view.later(cx)));
        let buttons = restore.into_iter().chain([discard, later]);
        Some(row("recovery-offer", role, text.into(), bg, fg, buttons))
    }

    /// What the second look still could not open, until dismissed. The copies stay as they are.
    fn unread_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let text = self.copies.unread.clone()?;
        let theme = cx.theme();
        let (bg, fg) = (theme.danger, theme.danger_foreground);
        let dismiss = banner_button("recovery-unread-dismiss", "Dismiss", bg, fg, cx).on_click(
            cx.listener(|view, _, _, cx| {
                view.copies.unread = None;
                cx.notify();
            }),
        );
        Some(row("recovery-unread", Role::Alert, text, bg, fg, [dismiss]))
    }

    /// The copy that could not be removed, until dismissed. Dismiss leaves the copy as it is.
    fn stuck_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let text = self.copies.stuck.shown()?.clone();
        let theme = cx.theme();
        let (bg, fg) = (theme.warning, theme.warning_foreground);
        let dismiss = banner_button("recovery-stuck-dismiss", "Dismiss", bg, fg, cx).on_click(
            cx.listener(|view, _, _, cx| {
                view.copies.stuck.dismiss();
                cx.notify();
            }),
        );
        Some(row("recovery-stuck", Role::Status, text, bg, fg, [dismiss]))
    }
}

/// A banner row with `buttons` at its end. They keep their width, so a long text wraps beside them.
fn row(
    id: &'static str,
    role: Role,
    text: SharedString,
    bg: Hsla,
    fg: Hsla,
    buttons: impl IntoIterator<Item = Button>,
) -> AnyElement {
    banner(id, role, &text, bg, fg)
        .flex()
        .items_start()
        .justify_between()
        .gap_2()
        .child(div().flex_none().flex().gap_1().children(buttons))
        .test_support()
        .into_any_element()
}
