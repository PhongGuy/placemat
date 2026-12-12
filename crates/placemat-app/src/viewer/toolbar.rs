//! The floating tool strip over the canvas.

use gpui_kit::component::button::Toggle;
use gpui_kit::component::{ActiveTheme as _, Disableable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window, div,
};
use placemat_core::edit::ToolKind;

use crate::viewer::editor::BoardEditor;
use crate::viewer::{TOOLS, tool_label};

/// The floating tool strip: one toggle per `TOOLS` row, the active one checked, creation
/// tools disabled on a read-only board. A click picks the tool on `editor`.
pub(crate) fn toolbar(
    active: ToolKind,
    read_only: bool,
    editor: WeakEntity<BoardEditor>,
) -> impl IntoElement {
    Toolbar {
        active,
        read_only,
        editor,
    }
}

/// The strip's state for one frame; it renders with the theme, which only `App` holds.
#[derive(IntoElement)]
struct Toolbar {
    active: ToolKind,
    read_only: bool,
    editor: WeakEntity<BoardEditor>,
}

impl RenderOnce for Toolbar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let toggles = TOOLS.iter().map(|tool| {
            let (kind, editor) = (tool.kind, self.editor.clone());
            Toggle::new(tool.id)
                .icon(tool.icon)
                .tooltip(tool_label(kind))
                .checked(kind == self.active)
                // The kit's checked fill is nearly the strip's own colour; primary stands out.
                .when(kind == self.active, |toggle| {
                    toggle
                        .bg(theme.primary)
                        .text_color(theme.primary_foreground)
                })
                .disabled(self.read_only && kind != ToolKind::Select)
                .on_click(move |_, window, cx| {
                    // A board closed under the click has nothing left to pick a tool on.
                    let _ = editor.update(cx, |e, cx| e.pick(kind, window, cx));
                })
        });
        // While a text session is open a toggle must not take the focus on press: the pick
        // decides where it goes, and a refused commit leaves it in the input.
        let session = self.editor.clone();
        // A full-width row only centres the strip; the strip alone occludes, so a press on it
        // never reaches the canvas while the rest of the row stays drawable.
        div()
            .absolute()
            .top_2()
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("toolbar")
                    .aria_label("Tools")
                    .test_support()
                    .occlude()
                    .capture_any_mouse_down(move |_, window, cx| {
                        let editing = session
                            .upgrade()
                            .is_some_and(|e| e.read(cx).text_input().is_some());
                        if editing {
                            window.prevent_default();
                        }
                    })
                    .flex()
                    .gap_1()
                    .p_1()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .shadow_sm()
                    .children(toggles),
            )
    }
}
