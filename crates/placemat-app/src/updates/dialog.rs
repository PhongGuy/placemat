//! The What's new dialog: the offered release's notes, rebuilt from the cache every frame so it
//! fills in when the fetch lands.

use gpui_kit::component::dialog::Dialog;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
    px,
};

use super::{NotesView, ReleaseLines, Updater, notes_body, release_id, start_notes};
use crate::ui::named_button;

/// Starts the fetch, then opens the notes dialog over the window.
pub fn open_notes(window: &mut Window, cx: &mut App) {
    start_notes(cx);
    // Opened after the click's dispatch, so the kit's root is free to take the new layer.
    window.defer(cx, |window, cx| {
        window.open_dialog(cx, build);
    });
}

/// The dialog for this frame: the bare kit dialog once the updater is gone.
fn build(dialog: Dialog, _window: &mut Window, cx: &mut App) -> Dialog {
    let Some(u) = cx.try_global::<Updater>() else {
        return dialog;
    };
    let body: Vec<AnyElement> = match u.notes().view() {
        Some(NotesView::Loaded(notes)) => notes_body(notes, u.installed())
            .releases
            .iter()
            .enumerate()
            .map(|(n, r)| release(n, r, cx))
            .collect(),
        Some(NotesView::Loading) => vec![loading()],
        // The failed state and absent notes render nothing yet.
        Some(NotesView::Failed) | None => Vec::new(),
    };
    let close = named_button("update-notes-close")
        .label("Close")
        .on_click(|_, window, cx| window.close_dialog(cx));
    let column = v_flex()
        .id("update-notes-dialog")
        .accessibility_id("update-notes-dialog")
        .aria_label("What's new")
        .gap_3()
        .child(
            v_flex()
                .id("update-notes-scroll")
                .accessibility_id("update-notes-scroll")
                .max_h(px(360.))
                .overflow_y_scroll()
                .gap_3()
                .text_sm()
                .children(body)
                .test_support(),
        )
        .child(h_flex().justify_end().child(close))
        .test_support();
    // A plain-text title names the dialog for assistive technology as well as showing it.
    dialog
        .w(px(480.))
        .close_button(false)
        .title("What's new")
        .child(column)
}

fn loading() -> AnyElement {
    div()
        .id("update-notes-loading")
        .accessibility_id("update-notes-loading")
        .role(Role::Label)
        .aria_label("Loading release notes")
        .child("Loading release notes")
        .test_support()
        .into_any_element()
}

/// One release: its heading, intro, and each group's title over its items.
fn release(n: usize, r: &ReleaseLines, cx: &App) -> AnyElement {
    let id = SharedString::from(release_id(n));
    let groups = r.groups.iter().map(|g| {
        v_flex()
            .gap_1()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(g.title.clone())),
            )
            .children(
                g.items
                    .iter()
                    .map(|i| div().child(SharedString::from(i.clone()))),
            )
    });
    v_flex()
        .id(id.clone())
        .accessibility_id(id)
        .aria_label(SharedString::from(r.heading.clone()))
        .gap_2()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(SharedString::from(r.heading.clone())),
        )
        .children(r.intro.clone().map(|intro| {
            div()
                .text_color(cx.theme().muted_foreground)
                .child(SharedString::from(intro))
        }))
        .children(groups)
        .test_support()
        .into_any_element()
}
