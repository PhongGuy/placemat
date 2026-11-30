//! The UI-free parts of a board's file lifecycle: what the window title says.

use crate::viewer::notice;

/// The app's name, which ends every title.
const APP: &str = "Placemat";

/// The window title: the app alone while no board is shown, else the board's file name (or
/// `Untitled`, cleaned of hidden code points) before the app, starred while it has unsaved
/// changes.
pub fn title(name: Option<&str>, dirty: bool, has_board: bool) -> String {
    if !has_board {
        return APP.to_owned();
    }
    let name = notice::clean(name.unwrap_or("Untitled"));
    let star = if dirty { "*" } else { "" };
    format!("{star}{name} - {APP}")
}
