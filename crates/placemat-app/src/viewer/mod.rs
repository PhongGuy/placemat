//! The board viewer: a board file opened off the UI thread and shown on a pan-and-zoom canvas
//! that paints each visible shape hand-drawn and publishes one accessibility leaf per shape.

use std::rc::Rc;

use gpui_kit::{Action, App, KeyBinding, KeyBindingContextPredicate, actions};

pub mod budget;
pub mod editor;
pub mod element;
pub mod frame;
pub mod input;
pub mod measure;
pub mod notice;
pub mod open;
pub mod paint;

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
        Quit
    ]
);

/// The key context the main view declares; the viewer's keys are bound inside it.
pub const KEY_CONTEXT: &str = "MainView";

/// The key context the board editor declares; its edit keys work only while it has focus.
pub(crate) const EDITOR_CONTEXT: &str = "BoardEditor";

/// The key that fits the board to the canvas.
const FIT_KEY: &str = "secondary-0";

/// The key that opens a board file.
const OPEN_KEY: &str = "secondary-o";

/// The board editor's keystrokes and the actions they dispatch, bound by `init` in the
/// `BoardEditor` context.
pub fn board_bindings() -> Vec<(&'static str, Box<dyn Action>)> {
    vec![
        ("delete", Box::new(DeleteSelection)),
        ("backspace", Box::new(DeleteSelection)),
        ("secondary-z", Box::new(Undo)),
        ("secondary-shift-z", Box::new(Redo)),
        ("ctrl-y", Box::new(Redo)),
        ("escape", Box::new(Cancel)),
    ]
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
    ]
}

/// Binds the viewer's keys: fit, open, new, the saves and quit to the main view, so they work
/// from anywhere inside it whether or not a click has focused the board, and the edit keys to
/// the board editor. A key that fails to load is reported and skipped; the rest still bind.
pub fn init(cx: &mut App) {
    bind(KEY_CONTEXT, main_bindings(), cx);
    bind(EDITOR_CONTEXT, board_bindings(), cx);
}

/// Binds each pair inside `context`, or app-wide if the context fails to parse.
fn bind(context: &str, actions: Vec<(&str, Box<dyn Action>)>, cx: &mut App) {
    let context = match KeyBindingContextPredicate::parse(context) {
        Ok(context) => Some(Rc::new(context)),
        Err(err) => {
            eprintln!("placemat: key binding context {context} skipped, keys bind app-wide: {err}");
            None
        }
    };
    for (key, action) in actions {
        // `secondary-` means Cmd or Ctrl only once the host OS is known, which `load` reads and
        // `KeyBinding::new` does not.
        match KeyBinding::load(key, action, context.clone(), false, None, cx) {
            Ok(binding) => cx.bind_keys([binding]),
            Err(err) => eprintln!("placemat: key binding {key} skipped: {err}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{KeyBindingContextPredicate, Keystroke, OperatingSystem};

    use super::{EDITOR_CONTEXT, KEY_CONTEXT, board_bindings, main_bindings};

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
            let keys = main_bindings().into_iter().chain(board_bindings());
            for key in keys.map(|(key, _)| key) {
                for stroke in key.split_whitespace() {
                    let parsed = Keystroke::parse_with_os(stroke, os);
                    assert!(parsed.is_ok(), "{key} on {os:?}: {parsed:?}");
                }
            }
        }
    }
}
