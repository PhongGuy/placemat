//! Exporting the shown board as an SVG or PNG file: the format, the name the save dialog
//! suggests, and the run that renders a board and writes it through the atomic save.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use placemat_core::board::{Board, SaveError, Saved, save_bytes};
use placemat_core::export::{ExportError, Options, Stats, render};
pub use placemat_core::export::{Format, PNG_SCALE, default_name};

/// Why an export run wrote nothing.
#[non_exhaustive]
#[derive(Debug)]
pub enum Failure {
    /// The board could not be exported.
    Export(ExportError),
    /// The export was made but could not be written.
    Save(SaveError),
}

/// Exports `board` and writes it to `path` through `save_bytes`, unless `cancel` is set first.
///
/// # Errors
/// `Export` when the board cannot be exported, before any file is touched, and
/// `Export(Cancelled)` when `cancel` was set before the write; `Save` when the write fails.
pub fn run(
    board: &Board,
    format: Format,
    path: &Path,
    cancel: &AtomicBool,
) -> Result<(Saved, Stats), Failure> {
    let options = Options::default();
    let cancelled = || cancel.load(Ordering::Relaxed);
    let (bytes, stats) =
        render(board, format, PNG_SCALE, &options, &cancelled).map_err(Failure::Export)?;
    // The last stop point: save_bytes makes its temp file only inside itself, so returning
    // here leaves the disk untouched.
    if cancelled() {
        return Err(Failure::Export(ExportError::Cancelled));
    }
    let saved = save_bytes(path, &bytes).map_err(Failure::Save)?;
    Ok((saved, stats))
}
