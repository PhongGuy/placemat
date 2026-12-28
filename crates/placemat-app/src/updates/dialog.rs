//! The What's new dialog: the offered release's notes, rebuilt from the cache every frame so it
//! fills in when the fetch lands.

use gpui_kit::component::dialog::Dialog;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, px,
};

use placemat_core::update::{RELEASES_URL, release_page};

use super::{
    ItemLines, NotesView, ReleaseLines, Updater, issue_id, item_id, notes_body, release_id,
    start_notes,
};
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
        Some(NotesView::Loaded(notes)) => {
            let lines = notes_body(notes, u.installed());
            let mut body: Vec<AnyElement> = lines
                .releases
                .iter()
                .enumerate()
                .map(|(n, r)| release(n, r, cx))
                .collect();
            if lines.older {
                body.push(older());
            }
            body
        }
        Some(NotesView::Loading) => vec![loading()],
        Some(NotesView::Failed) => vec![failed(u.model().notice().map(|n| n.version()))],
        None => Vec::new(),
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

/// The failed fetch's link: the offered release's page, or the release list with no notice.
fn failed(version: Option<&str>) -> AnyElement {
    let url = version.map_or_else(|| RELEASES_URL.to_owned(), release_page);
    named_button("update-notes-failed")
        .label("Release notes couldn't be loaded. Open the release page")
        .on_click(move |_, _, cx| cx.open_url(&url))
        .into_any_element()
}

/// The link to the release list, for releases the notes file does not reach back to.
fn older() -> AnyElement {
    named_button("update-notes-older")
        .label("Older releases are on the release page")
        .on_click(|_, _, cx| cx.open_url(RELEASES_URL))
        .into_any_element()
}

fn loading() -> AnyElement {
    line("update-notes-loading", "Loading release notes")
        .test_support()
        .into_any_element()
}

/// One line of plain text that wraps, named for assistive technology by its own words.
fn line(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Stateful<Div> {
    let (id, text) = (id.into(), text.into());
    div()
        .id(id.clone())
        .accessibility_id(id)
        .role(Role::Label)
        .aria_label(text.clone())
        .child(text)
}

/// The change numbered `at` of release `n`, then the issues it fixed, muted and indented.
fn item(n: usize, at: usize, i: &ItemLines, cx: &App) -> Vec<AnyElement> {
    let change = line(item_id(n, at), i.text.clone()).test_support();
    // Siblings of the change's line, each a block of its own: a row around one stops its wrap.
    let issues = i.issues.iter().enumerate().map(|(k, issue)| {
        line(issue_id(n, at, k), issue.clone())
            .pl_4()
            .text_color(cx.theme().muted_foreground)
            .test_support()
            .into_any_element()
    });
    std::iter::once(change.into_any_element())
        .chain(issues)
        .collect()
}

/// One release: its heading, intro, and each group's title over its items.
fn release(n: usize, r: &ReleaseLines, cx: &App) -> AnyElement {
    let id = SharedString::from(release_id(n));
    // One counter over all groups, since an item's id does not name its group.
    let mut at = 0..;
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
                    .zip(at.by_ref())
                    .flat_map(|(i, at)| item(n, at, i, cx)),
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
