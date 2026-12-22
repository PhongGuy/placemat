//! [`Batch`]: edits applied straight to a loaded board, for callers with no window to repaint
//! and no undo to offer.

use super::{Edit, EditError, Side, change, put, text};
use crate::board::{Access, Board, Loaded};
use crate::scene::TextMeasure;

/// A loaded board taking edits with no scene, no undo history and no selection. Each edit
/// changes the board exactly as [`super::Document::apply`] would.
#[non_exhaustive]
#[derive(Debug)]
pub struct Batch {
    board: Board,
    access: Access,
}

impl Batch {
    /// A batch over a loaded board.
    pub fn new(loaded: Loaded) -> Self {
        Self {
            board: loaded.board,
            access: loaded.access,
        }
    }

    /// Applies `e` and returns whether any element changed. A refused edit leaves the board
    /// untouched, and a read-only board refuses every edit with [`EditError::ReadOnly`].
    pub fn apply(&mut self, e: Edit, m: &dyn TextMeasure) -> Result<bool, EditError> {
        if matches!(self.access, Access::ReadOnly { .. }) {
            return Err(EditError::ReadOnly);
        }
        let changes = match e {
            Edit::Translate { ids, dx, dy } => change::translated(&self.board, &ids, dx, dy, m)?,
            Edit::Delete { ids } => change::deleted(&self.board, &ids, m),
            Edit::Insert { elements } => change::inserted(&self.board, elements)?,
            Edit::Resize { id, geometry } => change::resized(&self.board, &id, &geometry)?,
            Edit::Style { ids, patch } => change::styled(&self.board, &ids, &patch),
            Edit::SetText { id, text } => text::texted(&self.board, &id, &text, m)?,
        };
        if changes.is_empty() {
            return Ok(false);
        }
        put(&mut self.board, &changes, Side::After)?;
        Ok(true)
    }

    /// The board as edited so far.
    pub fn board(&self) -> &Board {
        &self.board
    }

    /// The edited board, ending the batch.
    pub fn into_board(self) -> Board {
        self.board
    }
}
