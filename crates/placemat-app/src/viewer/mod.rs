//! The board viewer: a board file opened off the UI thread and shown on a pan-and-zoom canvas
//! that paints each visible shape hand-drawn and publishes one accessibility leaf per shape.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::{Action, App, KeyBinding, KeyBindingContextPredicate, actions};
use placemat_core::edit::ToolKind;

use crate::console;

pub mod budget;
pub mod clipboard;
#[cfg_attr(not(test), expect(dead_code, reason = "the planner uses it next"))]
mod cut;
#[cfg_attr(not(test), expect(dead_code, reason = "the planner uses it next"))]
mod cuts;
pub mod editor;
pub mod element;
mod fills;
pub(crate) mod findings;
pub mod frame;
pub mod glyphs;
pub mod handles;
pub mod input;
pub mod measure;
pub mod notice;
pub mod open;
mod outline;
mod outline_cache;
pub mod paint;
pub mod palette;
mod prices;
mod style_card;
pub mod text_edit;
mod toolbar;

actions!(
    placemat,
    [
        /// Fits the whole board to the canvas again.
        FitBoard,
        /// Asks for a board file through the system dialog and opens it.
        OpenBoard,
        /// Deletes the selected elements.
        DeleteSelection,
        /// Takes back the newest edit.
        Undo,
        /// Reapplies the newest undone edit.
        Redo,
        /// Cancels the gesture in progress, or clears the selection when idle.
        Cancel,
        /// Saves the board over its file, or asks for one when it has none.
        SaveBoard,
        /// Replaces the shown board with a new, empty one that has no file yet.
        NewBoard,
        /// Asks for a new file and saves the board there; the window then follows that file.
        SaveBoardAs,
        /// Quits the app, once any unsaved changes are saved or let go.
        Quit,
        /// Asks for a file and exports the board there as an SVG.
        ExportSvg,
        /// Asks for a file and exports the board there as a PNG.
        ExportPng,
        /// Picks the select tool.
        PickSelect,
        /// Picks the rectangle tool.
        PickRect,
        /// Picks the diamond tool.
        PickDiamond,
        /// Picks the ellipse tool.
        PickEllipse,
        /// Picks the arrow tool.
        PickArrow,
        /// Picks the line tool.
        PickLine,
        /// Picks the text tool.
        PickText,
        /// Picks the pen tool.
        PickPen,
        /// Opens the text editor on the one selected text, box or arrow.
        EditSelection,
        /// Copies the selected shapes to the clipboard as board text.
        CopySelection,
        /// Copies the selected shapes to the clipboard, then deletes them.
        CutSelection,
        /// Adds the shapes on the clipboard to the board, offset into view.
        Paste,
        /// Adds a copy of the selected shapes beside them, leaving the clipboard alone.
        DuplicateSelection
    ]
);

/// One drawing tool as the window offers it: its toolbar id, name, keys and icon.
#[non_exhaustive]
#[derive(Clone, Copy, Debug)]
pub struct ToolEntry {
    /// The tool this entry picks.
    pub kind: ToolKind,
    /// The toolbar button's element id.
    pub id: &'static str,
    /// The tool's name, as its tooltip shows it.
    pub name: &'static str,
    /// Its letter key, then its digit key.
    pub keys: [&'static str; 2],
    /// The toolbar button's icon.
    pub icon: IconName,
}

/// Every tool in toolbar order; the key bindings and the tooltips are both built from it.
pub const TOOLS: [ToolEntry; 8] = [
    ToolEntry {
        kind: ToolKind::Select,
        id: "tool-select",
        name: "Select",
        keys: ["v", "1"],
        icon: IconName::MousePointer2,
    },
    ToolEntry {
        kind: ToolKind::Rect,
        id: "tool-rect",
        name: "Rectangle",
        keys: ["r", "2"],
        icon: IconName::Square,
    },
    ToolEntry {
        kind: ToolKind::Diamond,
        id: "tool-diamond",
        name: "Diamond",
        keys: ["d", "3"],
        icon: IconName::Diamond,
    },
    ToolEntry {
        kind: ToolKind::Ellipse,
        id: "tool-ellipse",
        name: "Ellipse",
        keys: ["o", "4"],
        icon: IconName::Circle,
    },
    ToolEntry {
        kind: ToolKind::Arrow,
        id: "tool-arrow",
        name: "Arrow",
        keys: ["a", "5"],
        icon: IconName::MoveUpRight,
    },
    ToolEntry {
        kind: ToolKind::Line,
        id: "tool-line",
        name: "Line",
        keys: ["l", "6"],
        icon: IconName::Minus,
    },
    ToolEntry {
        kind: ToolKind::Text,
        id: "tool-text",
        name: "Text",
        keys: ["t", "7"],
        icon: IconName::Type,
    },
    ToolEntry {
        kind: ToolKind::Pen,
        id: "tool-pen",
        name: "Pen",
        keys: ["p", "8"],
        icon: IconName::Pencil,
    },
];

/// The action that picks `kind`.
fn pick_action(kind: ToolKind) -> Box<dyn Action> {
    match kind {
        ToolKind::Rect => Box::new(PickRect),
        ToolKind::Diamond => Box::new(PickDiamond),
        ToolKind::Ellipse => Box::new(PickEllipse),
        ToolKind::Arrow => Box::new(PickArrow),
        ToolKind::Line => Box::new(PickLine),
        ToolKind::Text => Box::new(PickText),
        ToolKind::Pen => Box::new(PickPen),
        // Select, and any tool the core adds before the window offers it.
        ToolKind::Select | _ => Box::new(PickSelect),
    }
}

/// The key context the main view declares; the viewer's keys are bound inside it.
pub const KEY_CONTEXT: &str = "MainView";

/// The key context the board editor declares; its edit keys work only while it has focus.
pub(crate) const EDITOR_CONTEXT: &str = "BoardEditor";

/// Where the board's edit and tool keys bind: inside the board editor, but never while a text
/// input inside it has the focus, so those keys type there instead.
pub(crate) const EDITOR_KEYS: &str = "BoardEditor && !Input";

/// The key that fits the board to the canvas.
const FIT_KEY: &str = "secondary-0";

/// The key that opens a board file.
const OPEN_KEY: &str = "secondary-o";

/// The board editor's keystrokes and the actions they dispatch, bound by `init` under
/// `EDITOR_KEYS`.
pub fn board_bindings() -> Vec<(&'static str, Box<dyn Action>)> {
    vec![
        ("delete", Box::new(DeleteSelection)),
        ("backspace", Box::new(DeleteSelection)),
        ("secondary-z", Box::new(Undo)),
        ("secondary-shift-z", Box::new(Redo)),
        ("ctrl-y", Box::new(Redo)),
        ("escape", Box::new(Cancel)),
        ("enter", Box::new(EditSelection)),
        ("secondary-c", Box::new(CopySelection)),
        ("secondary-x", Box::new(CutSelection)),
        ("secondary-v", Box::new(Paste)),
        ("secondary-d", Box::new(DuplicateSelection)),
    ]
}

/// Each tool's keys and the action they dispatch, bound by `init` under `EDITOR_KEYS`.
pub fn tool_bindings() -> Vec<(&'static str, Box<dyn Action>)> {
    TOOLS
        .iter()
        .flat_map(|t| t.keys.map(|key| (key, pick_action(t.kind))))
        .collect()
}

/// "Rectangle (R or 2)": the tool's name and its keys, as the tooltip shows them.
pub fn tool_label(kind: ToolKind) -> String {
    TOOLS
        .iter()
        .find(|t| t.kind == kind)
        .map_or_else(String::new, |t| {
            let [letter, digit] = t.keys;
            format!("{} ({} or {digit})", t.name, letter.to_uppercase())
        })
}

/// The window's keystrokes and the actions they dispatch, bound by `init` in the `MainView`
/// context so they work whether or not a click has focused the board.
pub fn main_bindings() -> Vec<(&'static str, Box<dyn Action>)> {
    vec![
        (FIT_KEY, Box::new(FitBoard)),
        (OPEN_KEY, Box::new(OpenBoard)),
        ("secondary-s", Box::new(SaveBoard)),
        ("secondary-n", Box::new(NewBoard)),
        ("secondary-shift-s", Box::new(SaveBoardAs)),
        ("secondary-q", Box::new(Quit)),
        ("secondary-e", Box::new(ExportSvg)),
        ("secondary-shift-e", Box::new(ExportPng)),
    ]
}

/// Binds the viewer's keys: fit, open, new, the saves, the exports and quit to the main view, so
/// they work from anywhere inside it whether or not a click has focused the board, and the edit
/// and tool keys to the board editor while no text input in it has the focus. A key that fails
/// to load is reported and skipped; the rest still bind.
pub fn init(cx: &mut App) {
    bind(KEY_CONTEXT, main_bindings(), cx);
    bind(EDITOR_KEYS, board_bindings(), cx);
    bind(EDITOR_KEYS, tool_bindings(), cx);
}

/// Binds each pair inside `context`, or app-wide if the context fails to parse.
fn bind(context: &str, actions: Vec<(&str, Box<dyn Action>)>, cx: &mut App) {
    let context = match KeyBindingContextPredicate::parse(context) {
        Ok(context) => Some(Rc::new(context)),
        Err(err) => {
            console::err(format_args!(
                "placemat: key binding context {context} skipped, keys bind app-wide: {err}"
            ));
            None
        }
    };
    for (key, action) in actions {
        // `secondary-` means Cmd or Ctrl only once the host OS is known, which `load` reads and
        // `KeyBinding::new` does not.
        match KeyBinding::load(key, action, context.clone(), false, None, cx) {
            Ok(binding) => cx.bind_keys([binding]),
            Err(err) => console::err(format_args!("placemat: key binding {key} skipped: {err}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{KeyBindingContextPredicate, KeyContext, Keystroke, OperatingSystem};

    use super::{
        EDITOR_CONTEXT, EDITOR_KEYS, KEY_CONTEXT, board_bindings, main_bindings, tool_bindings,
    };

    #[test]
    fn board_keys_stand_down_while_an_input_has_focus() {
        let keys = KeyBindingContextPredicate::parse(EDITOR_KEYS).unwrap();
        let ctx = |s: &str| KeyContext::parse(s).unwrap();
        assert!(keys.eval(&[ctx("MainView"), ctx("BoardEditor")]));
        let typing = [ctx("MainView"), ctx("BoardEditor"), ctx("Input")];
        assert!(!keys.eval(&typing));
        assert_eq!(keys.depth_of(&typing), None);
    }

    #[test]
    fn key_context_parses() {
        assert!(KeyBindingContextPredicate::parse(KEY_CONTEXT).is_ok());
        assert!(KeyBindingContextPredicate::parse(EDITOR_CONTEXT).is_ok());
    }

    #[test]
    fn every_key_parses_on_each_desktop_os() {
        for os in [
            OperatingSystem::Mac,
            OperatingSystem::Windows,
            OperatingSystem::Linux,
        ] {
            let keys = main_bindings()
                .into_iter()
                .chain(board_bindings())
                .chain(tool_bindings());
            for key in keys.map(|(key, _)| key) {
                for stroke in key.split_whitespace() {
                    let parsed = Keystroke::parse_with_os(stroke, os);
                    assert!(parsed.is_ok(), "{key} on {os:?}: {parsed:?}");
                }
            }
        }
    }
}
