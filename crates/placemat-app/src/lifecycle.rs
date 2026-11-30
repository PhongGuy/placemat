//! The UI-free parts of a board's file lifecycle: what the window title says and the name a
//! board is saved under.

use std::path::{Path, PathBuf};

use crate::viewer::notice;

/// The app's name, which ends every title.
const APP: &str = "Placemat";

/// The extension every board file carries.
const EXTENSION: &str = "board";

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

/// `path` with `.board` appended, unless its extension already reads `board` in any ASCII case.
pub fn with_board_extension(path: &Path) -> PathBuf {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
    {
        return path.to_path_buf();
    }
    let mut named = path.as_os_str().to_owned();
    named.push(".");
    named.push(EXTENSION);
    PathBuf::from(named)
}
