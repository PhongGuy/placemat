//! The undo history: a stack of committed entries with a cursor, so undone entries stay
//! redoable until the next commit drops them.

use std::collections::{BTreeMap, VecDeque};

use super::{Selection, StateId};
use crate::board::{Element, ElementId};

/// One element's snapshot on either side of an edit; `None` means absent.
#[derive(Debug, Clone)]
pub(crate) struct Change {
    pub(crate) before: Option<Element>,
    pub(crate) after: Option<Element>,
}

/// One committed edit: its per-element changes, the selection around it and the state ids it
/// moves between.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub(crate) changes: BTreeMap<ElementId, Change>,
    pub(crate) before: Selection,
    pub(crate) after: Selection,
    pub(crate) prior: StateId,
    pub(crate) state: StateId,
    pub(crate) bytes: usize,
}

/// Entries oldest first; the first `cursor` are undoable and the rest redoable.
#[derive(Debug)]
pub(crate) struct History {
    entries: VecDeque<Entry>,
    cursor: usize,
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
}

impl History {
    /// An empty history holding at most `max_entries` entries and `max_bytes` bytes.
    pub(crate) fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            cursor: 0,
            bytes: 0,
            max_entries,
            max_bytes,
        }
    }

    /// Commits `e`: the redo stack goes, then the oldest entries go while either cap is
    /// exceeded, though the newest entry always stays.
    pub(crate) fn push(&mut self, e: Entry) {
        for dropped in self.entries.drain(self.cursor..) {
            self.bytes -= dropped.bytes;
        }
        self.bytes += e.bytes;
        self.entries.push_back(e);
        while self.entries.len() > 1
            && (self.entries.len() > self.max_entries || self.bytes > self.max_bytes)
        {
            if let Some(old) = self.entries.pop_front() {
                self.bytes -= old.bytes;
            }
        }
        self.cursor = self.entries.len();
    }

    /// Steps back over the newest undoable entry and returns it.
    pub(crate) fn undo(&mut self) -> Option<&Entry> {
        self.cursor = self.cursor.checked_sub(1)?;
        self.entries.get(self.cursor)
    }

    /// Steps forward over the oldest redoable entry and returns it.
    pub(crate) fn redo(&mut self) -> Option<&Entry> {
        let e = self.entries.get(self.cursor)?;
        self.cursor += 1;
        Some(e)
    }

    /// How many entries can be undone.
    pub(crate) fn len(&self) -> usize {
        self.cursor
    }

    /// The estimated size of every stored entry, undoable or redoable.
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, History};
    use crate::edit::{Selection, StateId};
    use std::collections::BTreeMap;

    fn entry(n: u64, bytes: usize) -> Entry {
        Entry {
            changes: BTreeMap::new(),
            before: Selection::default(),
            after: Selection::default(),
            prior: StateId(n),
            state: StateId(n + 1),
            bytes,
        }
    }

    #[test]
    fn the_byte_cap_evicts_oldest_first() {
        let mut h = History::new(100, 1000);
        for n in 0..5 {
            h.push(entry(n, 300));
        }
        assert_eq!(h.len(), 3);
        assert!(h.bytes() <= 1000);
        assert_eq!(h.undo().map(|e| e.state), Some(StateId(5)));
    }

    #[test]
    fn an_oversized_entry_is_kept_alone() {
        let mut h = History::new(100, 1000);
        h.push(entry(0, 300));
        h.push(entry(1, 5000));
        assert_eq!(h.len(), 1);
        assert_eq!(h.undo().map(|e| e.state), Some(StateId(2)));
        assert!(h.undo().is_none());
    }

    #[test]
    fn redo_entries_count_until_dropped() {
        let mut h = History::new(100, 1000);
        h.push(entry(0, 300));
        h.push(entry(1, 300));
        h.undo();
        assert_eq!(h.bytes(), 600);
        h.push(entry(5, 300));
        assert_eq!(h.bytes(), 600);
    }
}
