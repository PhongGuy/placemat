//! The UI-free parts of a board's file lifecycle: what the window title says, the name a
//! board is saved under, how the window answers a change on disk and what a save confirms
//! first.

use std::path::{Path, PathBuf};

use placemat_core::board::{DiskCheck, DiskStamp};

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

/// What the window does about one look at its board's file on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Reaction {
    /// The file is as last seen.
    Nothing,
    /// Only the metadata moved; take the new stamp as the known one.
    Adopt(DiskStamp),
    /// The bytes changed under a clean board; load them in its place.
    Reload(DiskStamp),
    /// The bytes changed under unsaved edits; ask before loading them.
    AskReload(DiskStamp),
    /// The file is gone; say so and keep the board as unsaved.
    Missing,
    /// Something changed but a prompt or a gesture is in the way; look again on the next tick.
    Later,
}

/// The reaction to `check` for a board that is `dirty` or clean. A change or a missing file
/// waits while a prompt is `pending` or the editor is not `idle`; a same or touched file never
/// needs to wait.
pub fn decide(dirty: bool, check: DiskCheck, pending: bool, idle: bool) -> Reaction {
    match check {
        DiskCheck::Same => Reaction::Nothing,
        DiskCheck::Touched(s) => Reaction::Adopt(s),
        _ if pending || !idle => Reaction::Later,
        DiskCheck::Changed(s) if dirty => Reaction::AskReload(s),
        DiskCheck::Changed(s) => Reaction::Reload(s),
        DiskCheck::Missing => Reaction::Missing,
        _ => Reaction::Later,
    }
}

/// How a finished reload ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Landing {
    /// Show the reloaded board in place of the shown one.
    Show,
    /// The board was edited while the file loaded; ask again rather than discard the edits.
    Ask,
    /// The file could not be read; keep the shown board.
    Keep,
}

/// How a reload ends once its read finished, `loaded` or not, on a board that was or was not
/// `edited` while it loaded.
pub fn reload_landing(loaded: bool, edited: bool) -> Landing {
    match (loaded, edited) {
        (false, _) => Landing::Keep,
        (true, true) => Landing::Ask,
        (true, false) => Landing::Show,
    }
}

/// What a save does before it writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SaveStep {
    /// Write at once.
    Write,
    /// The path now resolves to another file than the one confirmed; ask before writing there.
    AskRetarget,
    /// The file changed since Placemat last saw it; ask before replacing that change.
    AskOverwrite,
}

/// The step before saving to `now`, the file the board's path resolves to, when `confirmed` is
/// the file the user last chose and `check` compares it with the known stamp. A moved link is
/// asked about first; a missing or merely touched file is written.
pub fn before_save(confirmed: &Path, now: &Path, check: &DiskCheck) -> SaveStep {
    if now != confirmed {
        return SaveStep::AskRetarget;
    }
    match check {
        DiskCheck::Changed(_) => SaveStep::AskOverwrite,
        DiskCheck::Same | DiskCheck::Touched(_) | DiskCheck::Missing | _ => SaveStep::Write,
    }
}
