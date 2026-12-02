//! The style card at the left of the canvas: one row of toggles per style the selection or the
//! next shape takes.

use gpui_kit::component::button::Toggle;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window, div, px,
};
use placemat_core::board::{Appearance, Colour, Dash, FillStyle};
use placemat_core::edit::StyleSummary;

use crate::viewer::editor::BoardEditor;
use crate::viewer::element::appearance;
use crate::viewer::palette::{Choice, Pick, ROWS, swatch};

/// The style card for `rows`: one row per shown `Row`, each choice a small `Toggle` with id
/// `Choice::id`, tooltip `Choice::tooltip`, checked per `Pick::checked`, disabled when
/// `read_only`. A click calls `BoardEditor::restyle(pick.patch(fill_style), ..)`.
pub(crate) fn style_card(
    rows: StyleSummary,
    read_only: bool,
    fill_style: FillStyle,
    editor: WeakEntity<BoardEditor>,
) -> impl IntoElement {
    StyleCard {
        rows,
        read_only,
        fill_style,
        editor,
    }
}

/// The card's state for one frame; it renders with the theme, which only `App` holds.
#[derive(IntoElement)]
struct StyleCard {
    rows: StyleSummary,
    read_only: bool,
    fill_style: FillStyle,
    editor: WeakEntity<BoardEditor>,
}

impl RenderOnce for StyleCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let shown = appearance(theme.mode);
        // Headings sit in a narrow left column rather than above each row, to keep the card short.
        let rows = ROWS.iter().filter(|r| r.shown(&self.rows)).map(|row| {
            let toggles = row.choices().iter().map(|choice| {
                let on = choice.pick.checked(&self.rows);
                let ink = if on {
                    theme.primary_foreground
                } else {
                    theme.foreground
                };
                let (editor, patch) = (self.editor.clone(), choice.pick.patch(self.fill_style));
                Toggle::new(choice.id())
                    .small()
                    .tooltip(choice.tooltip())
                    .checked(on)
                    // As on the toolbar: the kit's checked fill is nearly the card's own colour.
                    .when(on, |t| {
                        t.bg(theme.primary).text_color(theme.primary_foreground)
                    })
                    .disabled(self.read_only)
                    .child(glyph(choice, theme, ink, shown))
                    .on_click(move |_, window, cx| {
                        // A board closed under the click has nothing left to restyle.
                        let _ = editor.update(cx, |e, cx| e.restyle(patch, window, cx));
                    })
            });
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .w(px(64.))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(row.heading()),
                )
                .children(toggles)
        });
        div()
            .id("style-card")
            .aria_label("Style")
            .test_support()
            .occlude()
            .absolute()
            .left_2()
            .top(px(58.))
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_sm()
            .children(rows)
    }
}

/// What a toggle shows: a colour swatch, a width bar, a dash pattern drawn in `ink`, or the
/// choice's slug as text.
fn glyph(choice: &Choice, theme: &Theme, ink: Hsla, shown: Appearance) -> AnyElement {
    match choice.pick {
        Pick::Stroke(c) => colour_swatch(Some(c), theme, shown),
        Pick::Fill(c) => colour_swatch(c, theme, shown),
        Pick::Width(w) => div()
            .w_4()
            .h(px(f32::from(w) / 10.))
            .bg(ink)
            .into_any_element(),
        Pick::Dash(d) => dash(d, ink),
        Pick::FillStyle(_) | Pick::Roughness(_) | Pick::StartHead(_) | Pick::EndHead(_) => {
            div().text_xs().child(choice.slug).into_any_element()
        }
    }
}

/// A 16 px bordered square painted as the canvas shows `colour`; empty for no colour.
fn colour_swatch(colour: Option<Colour>, theme: &Theme, shown: Appearance) -> AnyElement {
    div()
        .size_4()
        .rounded_sm()
        .border_1()
        .border_color(theme.border)
        .when_some(colour, |d, c| d.bg(swatch(c, shown)))
        .into_any_element()
}

/// A 16 px wide sample of `dash`: one bar, three short bars, or four 2 px dots.
fn dash(dash: Dash, ink: Hsla) -> AnyElement {
    let (count, width) = match dash {
        Dash::Solid => (1, 16.),
        Dash::Dashed => (3, 4.),
        Dash::Dotted => (4, 2.),
        // A pattern newer than this card draws as a plain line.
        _ => (1, 16.),
    };
    div()
        .w_4()
        .flex()
        .justify_between()
        .children((0..count).map(|_| div().w(px(width)).h(px(2.)).bg(ink)))
        .into_any_element()
}
