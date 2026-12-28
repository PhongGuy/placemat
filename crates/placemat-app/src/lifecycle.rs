//! The UI-free parts of a board's file lifecycle: what the window title says, the name a
//! board is saved under, how the window answers a change on disk, what a save confirms first
//! and why it failed, and the warning for a board too large for a team server.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use placemat_core::board::{DiskCheck, DiskStamp, Expect, LIMITS, SaveError, WriteError};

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
/// Trailing dots on a UTF-8 name are dropped first, unless the name is only dots.
pub fn with_board_extension(path: &Path) -> PathBuf {
    // Trim all trailing dots in one step; looping `with_extension` would walk `...` to `..`.
    let trimmed = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.trim_end_matches('.'))
        .filter(|n| !n.is_empty())
        .map(|n| path.with_file_name(n));
    let path = trimmed.as_deref().unwrap_or(path);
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
    /// A gesture is running; drop the loaded board and keep the old stamp, so the poll sees
    /// the change again and reloads once the editor is idle.
    Retry,
}

/// How a reload ends once its read finished, `loaded` or not, on a board that was or was not
/// `edited` while it loaded and is or is not `idle` now. A failed read keeps the board; a
/// gesture in progress outranks edits, since asking mid-drag would cut the gesture off.
pub fn reload_landing(loaded: bool, edited: bool, idle: bool) -> Landing {
    match (loaded, idle, edited) {
        (false, _, _) => Landing::Keep,
        (true, false, _) => Landing::Retry,
        (true, true, true) => Landing::Ask,
        (true, true, false) => Landing::Show,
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
    /// The file could not be compared with what Placemat last saw; ask before replacing it.
    AskUnchecked,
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
        // The workspace lint wants the known variants named beside the non-exhaustive wildcard.
        DiskCheck::Same | DiskCheck::Touched(_) | DiskCheck::Missing | _ => SaveStep::Write,
    }
}

/// The step before saving to `now` when the file could not be compared with the known stamp.
/// A save never reads what it replaces, so an unseen file is asked about as unchecked; a moved
/// link is still asked about first.
pub fn before_unchecked_save(confirmed: &Path, now: &Path) -> SaveStep {
    if now == confirmed {
        SaveStep::AskUnchecked
    } else {
        SaveStep::AskRetarget
    }
}

/// The question a save asks before it writes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SavePrompt {
    /// The headline.
    pub message: String,
    /// The line under it.
    pub detail: String,
    /// The label of the button that saves; the other button is Cancel.
    pub confirm: &'static str,
}

/// The prompt for `step` on a board named `name` whose path resolves to `now`, or None for a
/// step that writes at once.
pub fn save_prompt(step: SaveStep, name: &str, now: &Path) -> Option<SavePrompt> {
    // Each inserted name is cleaned on its own, so the fixed words stay exactly as written.
    let name = notice::clean(name);
    let (message, detail, confirm) = match step {
        SaveStep::Write => return None,
        SaveStep::AskRetarget => (
            format!("Save to {}?", notice::clean(&now.display().to_string())),
            format!("{name} now points to a different file."),
            "Save",
        ),
        SaveStep::AskOverwrite => (
            format!("{name} changed on disk since you opened it."),
            "Saving replaces those changes.".to_owned(),
            "Overwrite",
        ),
        SaveStep::AskUnchecked => (
            format!("{name} could not be checked for outside changes."),
            "Saving anyway replaces the file with this board.".to_owned(),
            "Save Anyway",
        ),
    };
    Some(SavePrompt {
        message,
        detail,
        confirm,
    })
}

/// The owned twin of [`Expect`], so an open prompt can hold what its save expects.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Expected {
    /// The resolved file the board's path must still lead to.
    pub target: PathBuf,
    /// What was last seen in `target`; None when no content was seen there.
    pub stamp: Option<DiskStamp>,
    /// The user accepted that `target` cannot be read.
    pub unread_ok: bool,
}

impl Expected {
    /// Expects `target` to hold what `stamp` was taken of, and to be readable.
    pub fn new(target: PathBuf, stamp: Option<DiskStamp>) -> Self {
        Self {
            target,
            stamp,
            unread_ok: false,
        }
    }

    /// Expects the file `stamp` was taken of, as it was then.
    pub fn seen(stamp: DiskStamp) -> Self {
        Self::new(stamp.target().to_path_buf(), Some(stamp))
    }

    /// The same expectation, borrowed for the core's guarded save.
    pub fn as_expect(&self) -> Expect<'_> {
        let mut expect = Expect::new(&self.target, self.stamp.as_ref());
        expect.unread_ok = self.unread_ok;
        expect
    }
}

/// The question a refused save asks, and what the save it confirms expects.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SaveQuestion {
    /// The headline.
    pub message: String,
    /// The line under it.
    pub detail: String,
    /// The label of the button that saves; the other button is Cancel.
    pub confirm: &'static str,
    /// What the save expects once the user confirms.
    pub retry: Expected,
}

/// The question for a save of the board `name` that expected `tried` and was refused with `e`, or
/// None when `e` is a failure rather than a refusal.
pub fn refusal_question(name: &str, tried: &Expected, e: &SaveError) -> Option<SaveQuestion> {
    // Each retry expects what was found with this refusal, so a later change asks again. Only
    // Save Anyway accepts an unreadable file, and only for the file it was asked about.
    match e {
        SaveError::Moved { now, seen } => Some(save_to_question(
            name,
            Expected::new(now.clone(), seen.as_deref().cloned()),
        )),
        SaveError::Changed(found) => Some(SaveQuestion {
            message: format!(
                "{} changed on disk since you opened it.",
                notice::clean(name)
            ),
            detail: "Saving replaces those changes.".to_owned(),
            confirm: "Overwrite",
            retry: Expected::seen(found.as_ref().clone()),
        }),
        SaveError::Unchecked(_) => Some(SaveQuestion {
            message: format!(
                "{} could not be checked for outside changes.",
                notice::clean(name)
            ),
            detail: "Saving anyway replaces the file with this board.".to_owned(),
            confirm: "Save Anyway",
            retry: Expected {
                unread_ok: true,
                ..tried.clone()
            },
        }),
        // The workspace lint wants the known variants named beside the non-exhaustive wildcard.
        SaveError::Write(_) | SaveError::Io(_) | SaveError::NotAFile | SaveError::Withdrawn | _ => {
            None
        }
    }
}

/// The question to ask before saving the board `name` when `stamp`, what the window last took in,
/// is of another file than the `chosen` one. None while `stamp` names the `chosen` file.
pub fn unchosen_question(name: &str, chosen: &Path, stamp: &DiskStamp) -> Option<SaveQuestion> {
    (stamp.target() != chosen).then(|| save_to_question(name, Expected::seen(stamp.clone())))
}

/// Asks whether the board `name` may be saved to the file `retry` expects, which the user never
/// chose.
fn save_to_question(name: &str, retry: Expected) -> SaveQuestion {
    // The name and the path are cleaned apart, so the fixed words stay exactly as written.
    SaveQuestion {
        message: format!(
            "Save to {}?",
            notice::clean(&retry.target.display().to_string())
        ),
        detail: format!("{} now points to a different file.", notice::clean(name)),
        confirm: "Save",
        retry,
    }
}

/// The banner text for a save to the file `name` that failed with `e`, cleaned. A board too
/// new to write is refused whatever the target, so that refusal names `open`, the shown board.
pub fn save_error_text(name: &str, open: &str, e: &SaveError) -> String {
    if let SaveError::Write(WriteError::ReadOnly { .. }) = e {
        return notice::clean(&format!(
            "Could not save: {open} was made by a newer Placemat, so it is read-only."
        ));
    }
    // A refused save is usually the folder, since a save replaces the file by renaming into it.
    let why = match e {
        SaveError::Io(io) if io.kind() == ErrorKind::PermissionDenied => {
            "it or its folder is read-only.".to_owned()
        }
        SaveError::Io(io) if io.kind() == ErrorKind::ReadOnlyFilesystem => {
            "it is on a read-only drive.".to_owned()
        }
        SaveError::NotAFile => {
            "it is not a regular file, or it is a link that cannot be followed.".to_owned()
        }
        // The core's own wording would repeat "save", so the bare I/O error follows the name.
        SaveError::Io(io) => io.to_string(),
        SaveError::Write(_) | _ => e.to_string(),
    };
    notice::clean(&format!("Could not save {name}: {why}"))
}

/// One mebibyte, the unit the over-cap warning speaks in.
const MIB: usize = 1 << 20;

/// The warning for a board of `bytes` saved as `name`, or None at or under `LIMITS.team_bytes`.
pub fn over_cap_text(name: &str, bytes: usize) -> Option<String> {
    if bytes <= LIMITS.team_bytes {
        return None;
    }
    // Tenths of a MiB rounded to nearest, in integers so no float cast is needed.
    let tenths = bytes.saturating_mul(10).saturating_add(MIB / 2) / MIB;
    Some(format!(
        "{} is {}.{} MiB, over the {} MiB a team server accepts. It is saved here, but a team \
         server will refuse it.",
        notice::clean(name),
        tenths / 10,
        tenths % 10,
        LIMITS.team_bytes / MIB
    ))
}

/// The line a save adds when its directory sync failed.
pub const UNCONFIRMED_TEXT: &str =
    "Saved, but the system could not confirm it reached the disk. Saving again retries.";

/// The save warning for a board of `bytes` saved as `name`: the over-cap line, then the
/// unconfirmed line when `unconfirmed`, joined by a newline; None when neither applies.
pub fn save_warning_text(name: &str, bytes: usize, unconfirmed: bool) -> Option<String> {
    let lines: Vec<String> = over_cap_text(name, bytes)
        .into_iter()
        .chain(unconfirmed.then(|| UNCONFIRMED_TEXT.to_owned()))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}
