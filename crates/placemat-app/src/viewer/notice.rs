//! The banner text for a board that failed to open, was repaired, or is read-only, and for an
//! export's outcome, and the tickets that let only the latest open land. Every text passes
//! [`clean`], because loader messages and file names echo bytes from the file system.

use std::path::Path;

use gpui_kit::SharedString;

use placemat_core::board::{End, LIMITS, OpenError, SaveError, Saved, Warning};
use placemat_core::export::{ExportError, PNG_PIXELS_MAX, PNG_SIDE_MAX, Stats};
use placemat_core::text::{self, Piece};

use crate::export::{Failure, Format};

/// The most chars one banner line shows, the closing ellipsis included.
pub const NOTICE_CHARS: usize = 240;

/// How many repairs the warnings banner lists before it counts the rest.
pub const WARNING_LINES: usize = 5;

/// Banner text under construction.
struct Bounded {
    /// The text so far.
    out: String,
    /// How many chars `out` holds.
    count: usize,
    /// The byte length of the last cut that leaves room for the ellipsis.
    fit: usize,
}

impl Bounded {
    /// Appends `unit`; false once the text passes [`NOTICE_CHARS`], after cutting it back to
    /// `fit` and closing it with the ellipsis.
    fn push(&mut self, unit: &str) -> bool {
        self.out.push_str(unit);
        self.count += unit.chars().count();
        if self.count > NOTICE_CHARS {
            self.out.truncate(self.fit);
            self.out.push('\u{2026}');
            return false;
        }
        if self.count < NOTICE_CHARS {
            self.fit = self.out.len();
        }
        true
    }
}

/// Turns newlines and tabs into spaces, shows hidden code points as `<U+XXXX>` tags, and cuts
/// the result to [`NOTICE_CHARS`] chars ending in an ellipsis when it is longer, never inside
/// a tag.
pub fn clean(s: &str) -> String {
    // Expand one unit, a shown char or a whole tag, at a time and stop at the first one past
    // the bound, so a 16 MiB loader message is never expanded whole. `if let`, not `match`:
    // `Piece` is non-exhaustive here and the workspace warns on wildcard enum arms.
    let mut b = Bounded {
        out: String::new(),
        count: 0,
        fit: 0,
    };
    let mut buf = [0; 4];
    for piece in text::pieces(s) {
        let more = if let Piece::Text(t) = piece {
            t.chars().all(|c| {
                let c = if c == '\n' { ' ' } else { text::shown(c) };
                b.push(c.encode_utf8(&mut buf))
            })
        } else if let Piece::Hidden(c) = piece {
            b.push(&text::tag(c))
        } else {
            true
        };
        if !more {
            break;
        }
    }
    b.out
}

/// "Could not open <file name>: <error>", cleaned; the file name falls back to the whole path.
pub fn error_text(path: &Path, e: &OpenError) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    clean(&format!("Could not open {}: {e}", name.to_string_lossy()))
}

/// The repairs the warnings banner lists: the first [`WARNING_LINES`] cleaned sentences, and
/// how many more there were.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WarningList {
    /// One cleaned sentence per shown repair, in load order.
    pub items: Vec<SharedString>,
    /// How many repairs follow the shown ones.
    pub more: usize,
}

impl WarningList {
    /// The banner's accessible name: one line per item, then "and N more" when some are not
    /// shown.
    pub fn label(&self) -> String {
        let mut lines: Vec<&str> = self.items.iter().map(AsRef::as_ref).collect();
        let more = format!("and {} more", self.more);
        if self.more > 0 {
            lines.push(&more);
        }
        lines.join("\n")
    }
}

/// The list for `warnings`; `None` when there are none.
pub fn warning_list(warnings: &[Warning]) -> Option<WarningList> {
    if warnings.is_empty() {
        return None;
    }
    let items = warnings
        .iter()
        .take(WARNING_LINES)
        .map(|w| clean(&warning_line(w)).into())
        .collect();
    let more = warnings.len().saturating_sub(WARNING_LINES);
    Some(WarningList { items, more })
}

/// The sentence for one repair, before cleaning.
fn warning_line(w: &Warning) -> String {
    match w {
        Warning::DuplicateId { original, renamed } => {
            format!("Repeated id {original} renamed to {renamed}")
        }
        Warning::DanglingBinding { arrow, end, target } => {
            let side = match end {
                End::From => "start",
                End::To | _ => "end",
            };
            format!("Arrow {arrow}: its {side} was bound to missing {target} and is now free")
        }
        Warning::SeedClamped { id } => {
            format!("The seed of {id} was out of range and was clamped")
        }
        Warning::InvalidZ { id } => format!("Malformed z key on {id} replaced; it paints last"),
        Warning::OverTeamLimit { bytes } => format!(
            "The file is {} KiB, over the {} KiB a team shares comfortably",
            bytes.div_ceil(1024),
            LIMITS.team_bytes / 1024
        ),
        Warning::NewerData { elements: 0 } => {
            "Data from a newer Placemat is kept as it is".to_owned()
        }
        Warning::NewerData { elements } => {
            let noun = if *elements == 1 {
                "element"
            } else {
                "elements"
            };
            format!("Data from a newer Placemat on {elements} {noun} is kept as it is")
        }
        _ => "The board was repaired while loading".to_owned(),
    }
}

/// The read-only banner for a board whose file declares the newer version `found`.
pub fn readonly_text(found: u32) -> String {
    format!("This board was made by a newer Placemat (version {found}), so it opened read-only.")
}

/// The cleaned banner text for an export to `path` in `format`; `None` for a clean success.
/// A failed write is worded here, so an export never reads as a failed board save.
pub fn export_text(
    path: &Path,
    format: Format,
    outcome: &Result<(Saved, Stats), Failure>,
) -> Option<String> {
    let name = file_name(path);
    let text = match outcome {
        Ok((saved, _)) if saved.unconfirmed.is_some() => format!(
            "Exported {name}, but the disk did not confirm the write. Export again to be sure."
        ),
        Ok(_) => return None,
        Err(Failure::Export(ExportError::Empty)) => {
            "Nothing to export: the board is empty.".to_owned()
        }
        // Core reports the pixel size for every PNG cap; inside the pixel limits it was the
        // node or byte cap that stopped it, so the size is not the reason.
        Err(Failure::Export(ExportError::TooLarge { width, height })) => match format {
            Format::Png if over_pixel_limits(*width, *height) => format!(
                "Could not export {name}: {width} x {height} px is too large for a PNG. \
                 Export it as SVG instead."
            ),
            Format::Png => format!(
                "Could not export {name}: it is too detailed or too large for a PNG. \
                 Export it as SVG instead."
            ),
            Format::Svg => format!("Could not export {name}: the SVG would be too large."),
        },
        Err(Failure::Export(ExportError::Render)) => {
            format!("Could not export {name}: the image could not be drawn.")
        }
        // The io error alone: both wrappers' own wording speaks of something else.
        Err(Failure::Export(ExportError::Io(e)) | Failure::Save(SaveError::Io(e))) => {
            format!("Could not export {name}: {e}")
        }
        // The user asked for the stop, so there is nothing to tell them.
        Err(Failure::Export(ExportError::Cancelled)) => return None,
        Err(Failure::Export(e)) => format!("Could not export {name}: {e}"),
        Err(Failure::Save(e)) => format!("Could not export {name}: {e}"),
    };
    Some(clean(&text))
}

/// The note an export's `outcome` leaves: its kind and [`export_text`]. Once another board
/// replaced the one the export was taken from (`same_board` false), a success says nothing,
/// as it belonged to the board that is gone; a failure still shows and names its file.
/// `stopping` means the user asked the export to stop: a success that landed anyway warns
/// that it was written (over an unconfirmed write's wording), and a cancel says nothing.
pub fn export_note(
    path: &Path,
    format: Format,
    outcome: &Result<(Saved, Stats), Failure>,
    same_board: bool,
    stopping: bool,
) -> Option<(NoteKind, String)> {
    if !same_board && outcome.is_ok() {
        return None;
    }
    if stopping && outcome.is_ok() {
        let text = format!(
            "Export finished before it could stop: {} was written.",
            file_name(path)
        );
        return Some((NoteKind::Warning, clean(&text)));
    }
    export_text(path, format, outcome).map(|text| (export_kind(outcome), text))
}

/// How an export note is shown: a warning for an empty board, an unconfirmed write or an export
/// that finished before Cancel could stop it, a failure for anything else.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    /// Nothing went wrong that another export would fix differently.
    Warning,
    /// The export wrote nothing.
    Failure,
}

/// Whether a `width` by `height` PNG passes a side or the pixel limit.
fn over_pixel_limits(width: u32, height: u32) -> bool {
    width > PNG_SIDE_MAX
        || height > PNG_SIDE_MAX
        || u64::from(width) * u64::from(height) > PNG_PIXELS_MAX
}

/// The kind of note [`export_text`] gives for `outcome`.
pub fn export_kind(outcome: &Result<(Saved, Stats), Failure>) -> NoteKind {
    match outcome {
        Ok(_) | Err(Failure::Export(ExportError::Empty)) => NoteKind::Warning,
        Err(_) => NoteKind::Failure,
    }
}

/// "Exporting {name}\u{2026}" with `{name}` the cleaned file name of `path`.
pub fn progress_text(path: &Path) -> String {
    clean(&format!("Exporting {}\u{2026}", file_name(path)))
}

/// The file name of `path` for a banner, falling back to the whole path; not yet cleaned.
fn file_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}

/// One open's place in the order opens were started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Ticket(u64);

/// Issues open tickets so a result can tell whether a later open has superseded it.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct Tickets {
    latest: u64,
    /// The newest user open still loading; a file poll stands down while it is set.
    opening: Option<u64>,
}

impl Tickets {
    /// Starts a new open, superseding every ticket issued before it.
    pub fn issue(&mut self) -> Ticket {
        self.latest = self.latest.wrapping_add(1);
        Ticket(self.latest)
    }

    /// Whether `t` belongs to the most recently started open.
    pub fn is_latest(&self, t: Ticket) -> bool {
        t.0 == self.latest
    }

    /// Starts a user open: issues a ticket as `issue` does and records it as the open loading.
    pub fn issue_open(&mut self) -> Ticket {
        let t = self.issue();
        self.opening = Some(t.0);
        t
    }

    /// Ends the open `t`, landed, failed or superseded; clears the record only when `t` is it.
    pub fn settle(&mut self, t: Ticket) {
        if self.opening == Some(t.0) {
            self.opening = None;
        }
    }

    /// Whether a user open is still loading.
    pub fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    /// The error banner text for a file dialog the platform could not show. The failure is
    /// the latest open event, so every open started before it no longer lands.
    pub fn dialog_failed(&mut self, e: &dyn std::fmt::Display) -> String {
        self.issue();
        clean(&format!("Could not show the file dialog: {e}"))
    }
}
