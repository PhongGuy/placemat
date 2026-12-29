//! The recovery copies a window can offer.

use std::path::Path;
use std::sync::Arc;

use placemat_core::recovery::Found;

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
}

impl Offers {
    /// Puts `offers` behind those there, so the one on screen does not change under the pointer.
    pub fn add(&mut self, offers: Vec<Offer>) {
        self.waiting.extend(offers);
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
}
