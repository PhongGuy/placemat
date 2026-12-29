//! The recovery copies a window can offer.

/// What a recovery copy is to this build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    /// Its board can be restored.
    Ready,
    /// A newer Placemat made it, so only that version can restore it.
    Newer,
    /// It could not be read as a board.
    Damaged,
}
