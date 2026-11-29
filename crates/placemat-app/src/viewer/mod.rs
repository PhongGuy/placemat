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
        OpenBoard
    ]
);

/// The key context the main view declares; the viewer's keys are bound inside it.
pub const KEY_CONTEXT: &str = "MainView";

/// The key that fits the board to the canvas.
const FIT_KEY: &str = "secondary-0";

/// The key that opens a board file.
const OPEN_KEY: &str = "secondary-o";

/// Binds the viewer's keys to the main view, so the fit and open keys work from anywhere inside
/// it, whether or not a click has focused the board. A key that fails to load is reported and
/// skipped; the rest still bind.
pub fn init(cx: &mut App) {
    let context = match KeyBindingContextPredicate::parse(KEY_CONTEXT) {
        Ok(context) => Some(Rc::new(context)),
        Err(err) => {
            eprintln!(
                "placemat: key binding context {KEY_CONTEXT} skipped, keys bind app-wide: {err}"
            );
            None
        }
    };
    let actions: [(&str, Box<dyn Action>); 2] = [
        (FIT_KEY, Box::new(FitBoard)),
        (OPEN_KEY, Box::new(OpenBoard)),
    ];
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

    use super::{FIT_KEY, KEY_CONTEXT, OPEN_KEY};

    #[test]
    fn key_context_parses() {
        assert!(KeyBindingContextPredicate::parse(KEY_CONTEXT).is_ok());
    }

    #[test]
    fn every_key_parses_on_each_desktop_os() {
        for os in [
            OperatingSystem::Mac,
            OperatingSystem::Windows,
            OperatingSystem::Linux,
        ] {
            for key in [FIT_KEY, OPEN_KEY] {
                for stroke in key.split_whitespace() {
                    let parsed = Keystroke::parse_with_os(stroke, os);
                    assert!(parsed.is_ok(), "{key} on {os:?}: {parsed:?}");
                }
            }
        }
    }
}
