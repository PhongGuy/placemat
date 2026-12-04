//! Exporting a board as an image: an SVG of every element under a byte and node cap. The
//! export lays text out with the bundled faces, so a file reads the same on every machine.

mod svg;
#[cfg(test)]
mod tests;

use std::io::Write;

use crate::board::{Board, Colour};

/// The largest SVG the export writes, in bytes.
// The measured worst text board with headroom.
pub const SVG_BYTES_MAX: usize = 144 << 20;

/// The most usvg nodes an SVG may build before it is rasterised: 90% of usvg's parse limit.
pub const PNG_NODES_MAX: usize = 900_000;

/// How an export frames the board.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// The colour painted behind the board; `None` leaves it transparent.
    pub background: Option<Colour>,
    /// World units of space around the content on each side; a negative or non-finite margin
    /// counts as 0.
    pub margin: f32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            background: Some(Colour::rgb(0xff, 0xff, 0xff)),
            margin: 16.0,
        }
    }
}

/// What a finished export reports.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Characters no bundled face could draw.
    pub missing_glyphs: usize,
    /// The nodes usvg builds from the SVG: its root, one per element written, two per `<use>`.
    pub nodes: usize,
}

/// Why an export failed.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// The board has nothing to draw.
    #[error("the board is empty")]
    Empty,
    /// The export would pass a size cap; the image would be `width` by `height` world units.
    #[error("the board is too large to export ({width} x {height})")]
    TooLarge {
        /// The image width in world units, rounded up.
        width: u32,
        /// The image height in world units, rounded up.
        height: u32,
    },
    /// Writing the output failed.
    #[error("writing the export failed: {0}")]
    Io(#[from] std::io::Error),
    /// Rasterising the SVG failed.
    #[error("rendering the export failed")]
    Render,
}

/// Writes `board` as an SVG to `out`, under [`SVG_BYTES_MAX`].
///
/// # Errors
/// `Empty` for a board with nothing to draw, `TooLarge` past the cap, `Io` when `out` fails.
pub fn svg(board: &Board, options: &Options, out: &mut impl Write) -> Result<Stats, ExportError> {
    write_svg(board, options, out, SVG_BYTES_MAX, usize::MAX)
}

/// [`svg`] with its caps given: at most `cap` bytes and `nodes` usvg nodes.
pub(crate) fn write_svg(
    board: &Board,
    options: &Options,
    out: &mut impl Write,
    cap: usize,
    nodes: usize,
) -> Result<Stats, ExportError> {
    svg::write(board, options, out, cap, nodes)
}
