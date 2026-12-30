//! What each turn of the recovery timer, and the quit, do about the shown board's copy. Decides
//! only: no window, no files and no clock.

use placemat_core::recovery::Status;

/// What the window shows, as far as its copy goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown<K> {
    /// Nothing that could be lost, so a copy may go.
    Settled,
    /// A board that is neither copied nor let go of: a copy that is there stays.
    LeaveAlone,
    /// Work that is to have a copy. The key tells one state of it from the next.
    Unsaved(K),
}

/// What is to be done about the copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Leave everything as it is.
    Nothing,
    /// Let go of the copy.
    Clear,
    /// Copy the shown board.
    Copy,
}

/// What is known of the copies asked for so far, by the keys of what they hold.
#[derive(Debug)]
pub struct Turns<K> {
    /// The state the current copy holds, once a turn has found it made.
    copied: Option<K>,
    /// The state of the copy asked for whose end no turn has seen yet.
    running: Option<K>,
    /// The state the user chose to let go of.
    given_up: Option<K>,
}

impl<K> Default for Turns<K> {
    fn default() -> Self {
        Self {
            copied: None,
            running: None,
            given_up: None,
        }
    }
}

impl<K: Clone + PartialEq> Turns<K> {
    /// Notes how the last copy ended, which `status` tells, and says what to do about `shown`.
    /// After [`Act::Copy`] that state counts as being copied, after [`Act::Clear`] none does.
    pub fn turn(&mut self, status: &Status, shown: &Shown<K>) -> Act {
        // A status this build does not know may mean a copy that still runs.
        let busy = match status {
            Status::Idle => {
                if let Some(key) = self.running.take() {
                    self.copied = Some(key);
                }
                false
            }
            // The entry may be another window's by now, and the copy made before went with it.
            Status::Failed(_) => {
                self.forget();
                false
            }
            Status::Working | _ => true,
        };
        match shown {
            Shown::Settled => {
                self.forget();
                Act::Clear
            }
            Shown::LeaveAlone => Act::Nothing,
            Shown::Unsaved(key) => {
                if busy || self.is_given_up(key) || self.copied.as_ref() == Some(key) {
                    return Act::Nothing;
                }
                self.running = Some(key.clone());
                Act::Copy
            }
        }
    }

    /// What the quit does about `shown`. An unsaved board is copied whatever was copied before,
    /// so that its last copy never depends on a key being right.
    #[must_use]
    pub fn at_quit(&self, shown: &Shown<K>) -> Act {
        match shown {
            Shown::Settled => Act::Clear,
            Shown::Unsaved(key) if !self.is_given_up(key) => Act::Copy,
            Shown::LeaveAlone | Shown::Unsaved(_) => Act::Nothing,
        }
    }

    /// Whether a turn has found a copy made, and neither a failure nor [`forget`](Self::forget)
    /// came after it.
    #[must_use]
    pub fn has_copy(&self) -> bool {
        self.copied.is_some()
    }

    /// Counts no copy, made or running, as one of the shown board. What was given up stays so.
    pub fn forget(&mut self) {
        self.copied = None;
        self.running = None;
    }

    /// Has the state `key` not copied again, until it is taken back or another is given up.
    pub fn give_up(&mut self, key: K) {
        self.given_up = Some(key);
    }

    /// Has the state that was given up copied like any other again.
    pub fn take_back(&mut self) {
        self.given_up = None;
    }

    fn is_given_up(&self, key: &K) -> bool {
        self.given_up.as_ref() == Some(key)
    }
}
