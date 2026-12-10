//! Exporting the shown board as an SVG or PNG file: the format, the name the save dialog
//! suggests, and the run that renders a board and writes it through the atomic save.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use placemat_core::board::{Board, SaveError, Saved, save_bytes};
use placemat_core::export::{self, ExportError, Options, Stats};

/// The file format an export writes.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// A vector SVG with labels as glyph outlines.
    Svg,
    /// A raster PNG at [`PNG_SCALE`].
    Png,
}

impl Format {
    /// The file extension for the format, without the dot: "svg" or "png".
    pub fn extension(self) -> &'static str {
        match self {
            Format::Svg => "svg",
            Format::Png => "png",
        }
    }
}

/// The scale a PNG export draws at: two pixels per world unit.
pub const PNG_SCALE: u8 = 2;

/// "<board file stem>.<ext>", or "Untitled.<ext>" for a board without a file.
pub fn default_name(file: Option<&Path>, format: Format) -> String {
    let stem = file
        .and_then(Path::file_stem)
        .map_or_else(|| "Untitled".into(), |s| s.to_string_lossy());
    format!("{stem}.{}", format.extension())
}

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
    let (bytes, stats) = match format {
        Format::Svg => {
            let mut out = Vec::new();
            let stats = export::svg(board, &options, &mut out).map_err(Failure::Export)?;
            (out, stats)
        }
        Format::Png => {
            let png = export::png_until(board, PNG_SCALE, &options, &cancelled)
                .map_err(Failure::Export)?;
            (png, Stats::default())
        }
    };
    // The last stop point: save_bytes makes its temp file only inside itself, so returning
    // here leaves the disk untouched.
    if cancelled() {
        return Err(Failure::Export(ExportError::Cancelled));
    }
    let saved = save_bytes(path, &bytes).map_err(Failure::Save)?;
    Ok((saved, stats))
}
