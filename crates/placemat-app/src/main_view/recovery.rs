//! The recovery copies in the window: the look for them at the start, the rows that offer them or
//! say which could not be opened or removed, and what Restore, Discard and Later do.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::Button;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Hsla, IntoElement as _, ParentElement as _, PromptLevel,
    Role, SharedString, Styled as _, Task, TestSupportExt as _, Window, div,
};
use placemat_core::board::{OpenError, write_target};

use super::{MainView, OpenFailure, Pending, Then, banner, measure};
use crate::recovery::{
    DISCARD_ANSWERS, Kind, Look, Offers, Recovery, StuckNotes, copy_name, discard_question,
    gone_text, holds, is_gone, kind_of, look, offer_text, read_failed_text, retry,
};
use crate::ui::banner_button;
use crate::viewer::open::OpenedBoard;

/// How long after a look that could not open everything the second one starts. A lock file may be
/// out of reach only for a moment, as one that Windows is still deleting is.
const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// How often the removals that failed are tried again.
const TURN: Duration = Duration::from_secs(2);

/// What the window knows of the recovery copies. Each offer keeps its copy locked while it lives.
#[derive(Default)]
pub(super) struct Copies {
    offers: Offers,
    /// Why the shown board, which came from a copy, has no file, until it is saved or this is
    /// dismissed.
    pub(super) moved: Option<SharedString>,
    /// What to say about the copies that could not be opened, until dismissed.
    unread: Option<SharedString>,
    /// What to say about the copies that could not be removed.
    stuck: StuckNotes,
    /// The work under way, which ends with the view.
    _tasks: Vec<Task<()>>,
}

impl Copies {
    /// Starts looking for copies on the background executor, and once more later if some could
    /// not be opened, and keeps trying the removals that failed. Without a recovery folder there is
    /// nothing to do.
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
        let turns = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TURN).await;
                let turned = this.update(cx, |view, cx| {
                    let stuck = retry(cx);
                    if view.copies.stuck.keeper(stuck) {
                        cx.notify();
                    }
                });
                // The view is gone, and the quit makes the last try.
                if turned.is_err() {
                    break;
                }
            }
        });
        Self {
            _tasks: vec![task, turns],
            ..Self::default()
        }
    }
}

/// A board read from its recovery copy, on its way through the guard. It only names the copy: the
/// guard drops this on Cancel, and the offer must keep its lock then.
pub(super) struct Restoring {
    opened: OpenedBoard,
    /// The path of the copy, which finds its offer again.
    file: PathBuf,
}

/// Whether a save to `path` would write a file in the recovery folder itself, which could then be
/// removed as a copy. `false` for a path that leads nowhere, since the save says what is wrong.
pub(super) fn is_among_copies(path: &Path, cx: &App) -> bool {
    cx.try_global::<Recovery>()
        .and_then(Recovery::folder)
        .is_some_and(|folder| writes_into(folder, path))
}

/// [`is_among_copies`] for the recovery folder `folder`, off the window's thread.
pub(super) fn writes_into(folder: &Path, path: &Path) -> bool {
    write_target(path).is_ok_and(|target| holds(folder, &target))
}

impl MainView {
    /// Reads the first offer's copy in the background and lands its board through the guard, unless
    /// a later open has started meanwhile. Does nothing while a prompt, dialog or reload is up or
    /// work on an offer runs. The offer stays until the board lands or the copy proves to be gone;
    /// a copy that fails to be read is offered as what it now is.
    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The ticket taken below would supersede a reload, and the old board would stay.
        if self.pending.is_some() {
            return;
        }
        let Some(offer) = self.copies.offers.begin() else {
            return;
        };
        let found = offer.found;
        let (name, file) = (copy_name(&found), found.file().to_owned());
        let ticket = self.tickets.issue_open();
        let measure = measure(cx);
        cx.spawn_in(window, async move |this, cx| {
            let opened = cx
                .background_executor()
                .spawn(async move {
                    let restored = found.restore();
                    // The keeper can adopt the copy only once the offer holds the last handle.
                    drop(found);
                    restored.map(|restored| OpenedBoard::restored(restored, measure.as_ref()))
                })
                .await;
            // An error means the view is gone, and its offers with it; the copy stays.
            let _ = this.update_in(cx, |view, window, cx| {
                view.tickets.settle(ticket);
                view.copies.offers.end();
                cx.notify();
                if !view.tickets.is_latest(ticket) {
                    return;
                }
                match opened {
                    Ok(opened) => {
                        let restoring = Restoring { opened, file };
                        view.guard(Then::Restore(Box::new(restoring)), window, cx);
                    }
                    Err(e) if is_gone(&e) => {
                        view.copies.offers.take(&file);
                        view.offer_gone(&file);
                        view.error = Some(gone_text(&name).into());
                    }
                    Err(e) => {
                        let kind = kind_of(&e);
                        view.copies.offers.judge(kind);
                        // It said that Restore tries again, which may no longer be offered.
                        view.forget_failed_read(&file);
                        // The offer of a copy that may be read later does not say what went wrong.
                        if let (Kind::Ready, OpenError::Io(e)) = (kind, &e) {
                            view.error = Some(OpenFailure {
                                text: read_failed_text(&name, e, &file).into(),
                                copy: Some(file),
                            });
                        }
                    }
                }
            });
        })
        .detach();
    }

    /// Shows the restored board and hands its copy, still locked, from the offer to the keeper.
    pub(super) fn land_restored(
        &mut self,
        restoring: Restoring,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Restoring { opened, file } = restoring;
        // Until the board is shown, the copy is the only place that holds the work.
        self.show(opened, measure(cx), window, cx);
        self.offer_gone(&file);
        let found = self
            .copies
            .offers
            .take(&file)
            .and_then(|offer| Arc::into_inner(offer.found));
        if let (Some(found), Some(recovery)) = (found, cx.try_global::<Recovery>()) {
            recovery.keeper().adopt(found);
        }
        cx.notify();
    }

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
                match removed {
                    Ok(()) => {
                        view.copies.offers.take(found.file());
                        view.offer_gone(found.file());
                    }
                    Err(e) => {
                        let stuck = &mut view.copies.stuck;
                        stuck.discard_failed(found.file(), &name, &e.to_string());
                    }
                }
                view.copies.offers.end();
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
            self.offer_gone(offer.found.file());
            cx.notify();
        }
    }

    /// Drops what was said of the copy `file`, whose offer is gone.
    fn offer_gone(&mut self, file: &Path) {
        self.copies.stuck.offer_gone(file);
        self.forget_failed_read(file);
    }

    /// Drops the error that the copy `file` could not be read just now. Any other error stays.
    fn forget_failed_read(&mut self, file: &Path) {
        self.error
            .take_if(|error| error.copy.as_deref() == Some(file));
    }

    /// The rows about recovery copies: the first offer, then why the shown board has no file, then
    /// what could not be opened, then what could not be removed.
    pub(super) fn copies_banners(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        self.offer_banner(cx)
            .into_iter()
            .chain(self.moved_banner(cx))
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
        let restore = ready.then(|| {
            banner_button("recovery-restore", "Restore", bg, fg, cx)
                .on_click(first_click(cx, Self::restore))
        });
        let discard = banner_button("recovery-discard", "Discard", bg, fg, cx)
            .on_click(first_click(cx, Self::discard));
        let later = banner_button("recovery-later", "Later", bg, fg, cx)
            .on_click(first_click(cx, |view, _, cx| view.later(cx)));
        let buttons = restore.into_iter().chain([discard, later]);
        Some(row("recovery-offer", role, text.into(), bg, fg, buttons))
    }

    /// Why the shown board, which came from a copy, has no file, until dismissed.
    fn moved_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let text = self.copies.moved.clone()?;
        let theme = cx.theme();
        let (bg, fg) = (theme.warning, theme.warning_foreground);
        let dismiss = banner_button("recovery-moved-dismiss", "Dismiss", bg, fg, cx).on_click(
            first_click(cx, |view, _, cx| {
                view.copies.moved = None;
                cx.notify();
            }),
        );
        Some(row("recovery-moved", Role::Status, text, bg, fg, [dismiss]))
    }

    /// What the second look still could not open, until dismissed. The copies stay as they are.
    fn unread_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let text = self.copies.unread.clone()?;
        let theme = cx.theme();
        let (bg, fg) = (theme.danger, theme.danger_foreground);
        let dismiss = banner_button("recovery-unread-dismiss", "Dismiss", bg, fg, cx).on_click(
            first_click(cx, |view, _, cx| {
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
            first_click(cx, |view, _, cx| {
                view.copies.stuck.dismiss();
                cx.notify();
            }),
        );
        Some(row("recovery-stuck", Role::Status, text, bg, fg, [dismiss]))
    }
}

/// `act` on a click, but not on the second half of a double click: the first half may have put
/// another row there, which nobody has read.
fn first_click(
    cx: &Context<MainView>,
    act: impl Fn(&mut MainView, &mut Window, &mut Context<MainView>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |view, click: &ClickEvent, window, cx| {
        if click.click_count() <= 1 {
            act(view, window, cx);
        }
    })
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
