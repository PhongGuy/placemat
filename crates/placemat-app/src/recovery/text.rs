//! Every text about recovery copies. A `name` arrives cleaned; paths and reasons are cleaned here,
//! each on its own, so that a long one is cut without losing the words around it.

use std::io;
use std::path::Path;
use std::time::Duration;

use placemat_core::recovery::{Found, Unread};

use super::Kind;
use crate::viewer::notice::clean;

/// The answers to [`discard_question`]. Cancel comes first, so that Discard, which nothing undoes,
/// is never the default choice by position.
pub const DISCARD_ANSWERS: [&str; 2] = ["Cancel", "Discard"];

/// Says why a recovery copy opened like any other file has none of its own.
pub const BY_HAND: &str = "This is a recovery copy, so it opened as Untitled. Save it under a new \
                           name to keep it.";

/// Refuses a save or an export into the recovery folder.
pub const AMONG_COPIES: &str = "This folder holds Placemat's recovery copies, which are removed \
                                when they are no longer needed. Choose another folder.";

/// How long ago `age` is, in its largest whole unit up to days: "just now", "3 minutes ago".
pub fn age_text(age: Duration) -> String {
    let minutes = age.as_secs() / 60;
    let (n, unit) = match minutes {
        0 => return "just now".to_owned(),
        1..60 => (minutes, "minute"),
        60..1440 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    let plural = if n == 1 { "" } else { "s" };
    format!("{n} {unit}{plural} ago")
}

/// The offer of the copy `file` of the board `name`, with `more` offers waiting behind it. `age`
/// is `None` when the copy has no usable past time; only a [`Kind::Ready`] offer says it.
pub fn offer_text(
    kind: Kind,
    name: &str,
    age: Option<Duration>,
    file: &Path,
    more: usize,
) -> String {
    let mut text = match kind {
        Kind::Ready => {
            let made = age.map_or_else(String::new, |age| {
                format!(" This copy was made {}.", age_text(age))
            });
            format!("Placemat closed before {name} was saved.{made}")
        }
        Kind::Newer => {
            format!("A newer Placemat kept a copy of {name}. Open that version to restore it.")
        }
        Kind::Damaged => format!(
            "The recovery copy of {name} could not be read. It is kept at {}.",
            clean(&file.to_string_lossy())
        ),
    };
    if more > 0 {
        text.push_str(&format!(" {more} more after this one."));
    }
    text
}

/// The name to show for the board of `found`, cleaned: what its last line says, "an untitled
/// board" when that names none or an empty one, and "a board" when the line could not be read.
pub fn copy_name(found: &Found) -> String {
    match (found.name(), found.time()) {
        (None, None) => "a board".to_owned(),
        (name, _) => shown_name(name),
    }
}

/// `name` cleaned, or "an untitled board" when there is none or it is empty.
pub(crate) fn shown_name(name: Option<&str>) -> String {
    match name {
        Some(name) if !name.is_empty() => clean(name),
        _ => "an untitled board".to_owned(),
    }
}

/// Says that the copies `unread` could not be opened: the first in full, the rest by number.
/// `None` when there are none.
pub(crate) fn unread_text(unread: &[Unread]) -> Option<String> {
    let (first, rest) = unread.split_first()?;
    let mut text = format!(
        "A recovery copy could not be opened: {}. It is kept at {}.",
        reason(&first.error.to_string()),
        clean(&first.file.to_string_lossy())
    );
    if !rest.is_empty() {
        text.push_str(&format!(" {} more could not be opened.", rest.len()));
    }
    Some(text)
}

/// Says that the recovery folder could not be looked through, because of `e`.
pub fn look_failed_text(e: &io::Error) -> String {
    let why = reason(&e.to_string());
    format!("Placemat could not look for recovery copies: {why}.")
}

/// Says that no copy of the shown board can be kept, because of `why`.
pub fn cannot_keep_text(why: &str) -> String {
    let why = reason(why);
    format!("Placemat cannot keep recovery copies: {why}. Save often until this is fixed.")
}

/// Says why the restored board `name` has no file.
pub fn moved_text(name: &str) -> String {
    format!(
        "Placemat could not confirm that {name} is unchanged since this copy was made, so it \
         opened as Untitled. Save it under a new name."
    )
}

/// Says that the copy of `name` is still there, because of `why`.
pub fn stuck_text(name: &str, why: &str) -> String {
    let why = reason(why);
    format!(
        "The recovery copy of {name} could not be removed: {why}. It may be offered again at the \
         next start."
    )
}

/// Says that the copy `file` of the board `name` could not be read just now, because of `e`, and
/// that Restore is the way to try again.
pub fn read_failed_text(name: &str, e: &io::Error, file: &Path) -> String {
    format!(
        "The recovery copy of {name} could not be read: {}. It is kept at {}. Restore tries again.",
        reason(&e.to_string()),
        clean(&file.to_string_lossy())
    )
}

/// Says that the copy of `name` was not found when it was asked for. It may only be out of reach: a
/// network share that drops says the same.
pub fn gone_text(name: &str) -> String {
    format!("The recovery copy of {name} could not be found.")
}

/// The question Discard asks before it removes the copy of `name`.
pub fn discard_question(name: &str) -> String {
    format!("Discard the recovery copy of {name}?")
}

/// `why`, cleaned and without a closing full stop, since the sentence around it adds one.
pub(crate) fn reason(why: &str) -> String {
    let why = why.trim_end();
    clean(why.strip_suffix('.').unwrap_or(why))
}
