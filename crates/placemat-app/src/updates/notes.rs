//! The What's new cache as plain Rust, generic over the fetch payload `P` and the fetched
//! notes `N`: keyed by the offered version, it hands out one fetch per offer and drops a
//! result that arrives after its offer was replaced.

use std::mem;

/// What the dialog can show for the current offer.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotesView<'a, N> {
    /// The notes are not fetched yet, or the fetch is still running.
    Loading,
    /// The fetched notes.
    Loaded(&'a N),
    /// The fetch failed for this offer.
    Failed,
}

/// Where the current offer's notes stand.
#[derive(Debug)]
enum Slot<P, N> {
    Unlisted,
    Ready(P),
    Loading,
    Loaded(N),
    Failed,
}

/// The release notes for the offered version: whether it lists any, the one fetch it
/// allows, and the result once it lands.
#[non_exhaustive]
#[derive(Debug)]
pub struct Notes<P, N> {
    version: Option<String>,
    slot: Slot<P, N>,
}

impl<P, N> Default for Notes<P, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P, N> Notes<P, N> {
    /// An empty cache, before any offer.
    pub fn new() -> Self {
        Self {
            version: None,
            slot: Slot::Unlisted,
        }
    }

    /// Records that `version` is offered with notes fetched through `payload`, or none.
    /// The same version again keeps whatever the cache holds; another version resets it.
    pub fn offered(&mut self, version: &str, payload: Option<P>) {
        if self.version.as_deref() == Some(version) {
            return;
        }
        self.version = Some(version.to_owned());
        self.slot = payload.map_or(Slot::Unlisted, Slot::Ready);
    }

    /// Whether `version` is the current offer and it lists notes.
    pub fn listed(&self, version: &str) -> bool {
        self.version.as_deref() == Some(version) && !matches!(self.slot, Slot::Unlisted)
    }

    /// The one fetch the current offer allows, as its version and payload; `None` when
    /// nothing is listed or the fetch already started.
    pub fn start(&mut self) -> Option<(String, P)>
    where
        P: Clone,
    {
        // Move the payload out so a second call finds Loading and fetches nothing.
        match mem::replace(&mut self.slot, Slot::Loading) {
            Slot::Ready(payload) => Some((self.version.clone()?, payload)),
            other @ (Slot::Unlisted | Slot::Loading | Slot::Loaded(_) | Slot::Failed) => {
                self.slot = other;
                None
            }
        }
    }

    /// Lands a fetch result for `version`, `None` meaning it failed. Ignored unless that
    /// version's fetch is running, so a result for a replaced offer never shows.
    pub fn finished(&mut self, version: &str, notes: Option<N>) {
        if self.version.as_deref() != Some(version) || !matches!(self.slot, Slot::Loading) {
            return;
        }
        self.slot = notes.map_or(Slot::Failed, Slot::Loaded);
    }

    /// What the dialog shows for the current offer, or `None` when it lists no notes.
    pub fn view(&self) -> Option<NotesView<'_, N>> {
        match &self.slot {
            Slot::Unlisted => None,
            Slot::Ready(_) | Slot::Loading => Some(NotesView::Loading),
            Slot::Loaded(notes) => Some(NotesView::Loaded(notes)),
            Slot::Failed => Some(NotesView::Failed),
        }
    }
}
