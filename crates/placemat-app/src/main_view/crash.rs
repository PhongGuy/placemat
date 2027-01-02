//! The crash report in the window: the look for it at the start and the row that offers it.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Role, Styled as _, Task,
    TestSupportExt as _, div, px,
};
use placemat_core::crash::Kept;

use super::{MainView, first_click, frame};
use crate::crash::offer::{Crashes, OFFER, look};
use crate::ui::banner_button;

/// What the window knows of crash reports.
#[derive(Default)]
pub(super) struct Crash {
    /// The report on offer.
    offer: Option<Arc<Kept>>,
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
        self.crash.offer.as_ref()?;
        let theme = cx.theme();
        let (bg, fg) = (theme.warning, theme.warning_foreground);
        let buttons = [banner_button("crash-dismiss", "Dismiss", bg, fg, cx)
            .on_click(first_click(cx, |view, _, cx| view.dismiss_report(cx)))];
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

    fn dismiss_report(&mut self, cx: &mut Context<Self>) {
        self.remove_report(cx);
        self.crash.offer = None;
        cx.notify();
    }

    /// Removes the file of the report on offer. One that stays is offered again at the next start,
    /// which says enough.
    fn remove_report(&self, cx: &Context<Self>) {
        if let Some(kept) = self.crash.offer.clone() {
            let removing = async move {
                let _ = kept.remove();
            };
            cx.background_executor().spawn(removing).detach();
        }
    }
}
