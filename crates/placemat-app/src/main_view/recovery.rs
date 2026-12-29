//! The recovery copies in the window: the look for them at the start, and the rows that offer them
//! or say which could not be opened.

use std::time::{Duration, SystemTime};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::Button;
use gpui_kit::{
    AnyElement, Context, Hsla, IntoElement as _, ParentElement as _, Role, SharedString,
    Styled as _, Task, TestSupportExt as _, Window, div,
};

use super::{MainView, banner};
use crate::recovery::{Kind, Look, Offers, Recovery, copy_name, look, offer_text};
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
    /// The rows about recovery copies: the first offer, then what could not be opened.
    pub(super) fn copies_banners(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        self.offer_banner(cx)
            .into_iter()
            .chain(self.unread_banner(cx))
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
        let discard = banner_button("recovery-discard", "Discard", bg, fg, cx);
        let buttons = restore.into_iter().chain([discard]);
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
