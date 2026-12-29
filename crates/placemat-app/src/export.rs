//! Exporting the shown board as an SVG or PNG file: the format, the name the save dialog
//! suggests, and the run that renders a board and writes it through the atomic save.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use placemat_core::board::{Board, SaveError, Saved, save_bytes};
use placemat_core::export::{ExportError, Options, Stats, render, svg_fits};
pub use placemat_core::export::{Format, PNG_SCALE, default_name};

/// Why an export run wrote nothing.
#[non_exhaustive]
#[derive(Debug)]
pub enum Failure {
    /// The board could not be exported.
    Export(ExportError),
    /// The board is past a PNG's limits and, by the core's own check, too large for an SVG as
    /// well; the error is the PNG's.
    TooLargeForAny(ExportError),
    /// The export was made but could not be written.
    Save(SaveError),
    /// The file would lie in the recovery folder, so nothing was tried.
    AmongCopies,
}

/// Exports `board` and writes it to `path` through `save_bytes`, unless `cancel` is set first.
///
/// # Errors
/// `Export` when the board cannot be exported, before any file is touched, `TooLargeForAny`
/// when a PNG is refused for its size and an SVG would be too, and `Export(Cancelled)` when
/// `cancel` was set before the write; `Save` when the write fails.
pub fn run(
    board: &Board,
    format: Format,
    path: &Path,
    cancel: &AtomicBool,
) -> Result<(Saved, Stats), Failure> {
    let options = Options::default();
    let cancelled = || cancel.load(Ordering::Relaxed);
    let (bytes, stats) = render(board, format, PNG_SCALE, &options, &cancelled)
        .map_err(|e| refused(e, board, format, &options, &cancelled))?;
    // The last stop point: save_bytes makes its temp file only inside itself, so returning
    // here leaves the disk untouched.
    if cancelled() {
        return Err(Failure::Export(ExportError::Cancelled));
    }
    let saved = save_bytes(path, &bytes).map_err(Failure::Save)?;
    Ok((saved, stats))
}

/// The failure an export refused with `e` ends as. A PNG refused for its size is tried as an
/// SVG first, so the notice suggests one only when it fits. `cancelled` is asked on both sides
/// of that pass: it takes a while, and a cancel must leave no notice.
fn refused(
    e: ExportError,
    board: &Board,
    format: Format,
    options: &Options,
    cancelled: &dyn Fn() -> bool,
) -> Failure {
    if format != Format::Png || !matches!(e, ExportError::TooLarge { .. }) {
        return Failure::Export(e);
    }
    if cancelled() {
        return Failure::Export(ExportError::Cancelled);
    }
    let fits = svg_fits(board, options);
    if cancelled() {
        Failure::Export(ExportError::Cancelled)
    } else if fits {
        Failure::Export(e)
    } else {
        Failure::TooLargeForAny(e)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use placemat_core::export::Cap;

    use super::*;

    #[test]
    fn a_cancel_while_the_svg_is_tried_still_cancels() {
        let e = ExportError::TooLarge {
            width: 20_000,
            height: 200,
            cap: Cap::Pixels,
        };
        // Not cancelled when first asked, cancelled by the time the SVG has been tried.
        let asked = Cell::new(0);
        let cancelled = || asked.replace(asked.get() + 1) > 0;
        let failure = refused(
            e,
            &Board::new(),
            Format::Png,
            &Options::default(),
            &cancelled,
        );
        assert!(
            matches!(failure, Failure::Export(ExportError::Cancelled)),
            "{failure:?}"
        );
        assert_eq!(asked.get(), 2);
    }
}
