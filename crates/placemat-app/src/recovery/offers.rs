//! The recovery copies a window can offer.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::SharedString;
use placemat_core::recovery::{Found, Stuck};

use super::text::{shown_name, stuck_text};

/// What a recovery copy is to this build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    /// Its board can be restored, or the copy could not be read just now and Restore tries again.
    Ready,
    /// A newer Placemat made it, so only that version can restore it.
    Newer,
    /// It was read and does not load, was cut short, is too large or is not a regular file.
    Damaged,
}

/// A copy to offer. It stays locked against other windows until every clone of `found` is dropped.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Offer {
    /// The copy.
    pub found: Arc<Found>,
    /// What can be done with it.
    pub kind: Kind,
}

impl Offer {
    /// The offer of `found` as `kind`.
    pub fn new(found: Found, kind: Kind) -> Self {
        Self {
            found: Arc::new(found),
            kind,
        }
    }
}

/// The offers of one window, of which the first is shown, and whether one is being worked on.
#[derive(Debug, Default)]
pub struct Offers {
    waiting: Vec<Offer>,
    working: bool,
    /// The copies put away, whose locks are free, so a later look can find them again.
    away: HashSet<PathBuf>,
}

impl Offers {
    /// Puts `offers` behind those there, so the one on screen does not change under the pointer.
    /// Those of copies that were put away are dropped.
    pub fn add(&mut self, offers: Vec<Offer>) {
        let new = offers
            .into_iter()
            .filter(|offer| !self.away.contains(offer.found.file()));
        self.waiting.extend(new);
    }

    /// The offer to show, and how many wait behind it.
    pub fn first(&self) -> Option<(&Offer, usize)> {
        let (first, rest) = self.waiting.split_first()?;
        Some((first, rest.len()))
    }

    /// Starts work on the first offer, which stays in the queue, and returns it. `None` when there
    /// is none, or until [`end`](Self::end) while other work runs.
    pub fn begin(&mut self) -> Option<Offer> {
        if self.working {
            return None;
        }
        let first = self.waiting.first()?.clone();
        self.working = true;
        Some(first)
    }

    /// Ends the work [`begin`](Self::begin) started.
    pub fn end(&mut self) {
        self.working = false;
    }

    /// Makes the first offer one of `kind`, once reading its copy again said so.
    pub fn judge(&mut self, kind: Kind) {
        if let Some(first) = self.waiting.first_mut() {
            first.kind = kind;
        }
    }

    /// Takes the offer of the copy `file` out of the queue, wherever it is. `None` when it is not
    /// there.
    pub fn take(&mut self, file: &Path) -> Option<Offer> {
        let at = self.waiting.iter().position(|o| o.found.file() == file)?;
        Some(self.waiting.remove(at))
    }

    /// Takes the first offer out of the queue for good: [`add`](Self::add) leaves its copy out from
    /// now on. Dropping what this returns lets go of the lock. `None` when there is no offer, or
    /// while work runs.
    pub fn put_away(&mut self) -> Option<Offer> {
        if self.working || self.waiting.is_empty() {
            return None;
        }
        let first = self.waiting.remove(0);
        self.away.insert(first.found.file().to_owned());
        Some(first)
    }
}

/// What to say about the copies that could not be removed, one at a time: a failed Discard first,
/// then the copy the keeper let go of.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct StuckNotes {
    discard: Option<Note>,
    keeper: Option<Note>,
    /// The keeper's copies whose note was dismissed.
    dismissed: HashSet<PathBuf>,
}

/// What is said of one copy that is still there.
#[derive(Debug)]
struct Note {
    file: PathBuf,
    text: SharedString,
}

impl StuckNotes {
    /// Says that Discard could not remove the copy `file` of the board `name`, because of `why`.
    /// Said again after a dismissal, since each Discard was asked for.
    pub fn discard_failed(&mut self, file: &Path, name: &str, why: &str) {
        self.discard = Some(Note {
            file: file.to_owned(),
            text: stuck_text(name, why).into(),
        });
    }

    /// Drops what was said of a failed Discard of the copy `file`, whose offer is gone.
    pub fn offer_gone(&mut self, file: &Path) {
        self.discard.take_if(|note| note.file == file);
    }

    /// Takes over what the keeper could not remove, `None` once nothing is stuck. A copy whose note
    /// was dismissed is not said again. Returns whether the shown text changed.
    pub fn keeper(&mut self, stuck: Option<Stuck>) -> bool {
        let before = self.shown().cloned();
        self.keeper = stuck
            .filter(|stuck| !self.dismissed.contains(&stuck.file))
            .map(|stuck| Note {
                text: stuck_text(&shown_name(stuck.name.as_deref()), &stuck.reason).into(),
                file: stuck.file,
            });
        self.shown() != before.as_ref()
    }

    /// The text to show, if there is one.
    pub fn shown(&self) -> Option<&SharedString> {
        let note = self.discard.as_ref().or(self.keeper.as_ref())?;
        Some(&note.text)
    }

    /// Puts the shown text away, after which the other one shows, if there is one.
    pub fn dismiss(&mut self) {
        if self.discard.take().is_none()
            && let Some(note) = self.keeper.take()
        {
            self.dismissed.insert(note.file);
        }
    }
}
