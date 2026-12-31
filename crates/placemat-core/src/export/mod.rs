//! Exporting a board as an image: an SVG of every element under a byte and node cap, or that
//! SVG rasterised as a PNG within pixel limits. The export lays text out with the bundled
//! faces, so a file reads the same on every machine.

mod png;
mod svg;
#[cfg(test)]
mod tests;

use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::board::{Board, Colour};
use crate::scene::Rect;

/// The file format an export writes.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// A vector SVG with labels as glyph outlines.
    Svg,
    /// A raster PNG.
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

    /// The format whose extension is `ext`, in any ASCII case; `None` for any other.
    pub fn from_extension(ext: &OsStr) -> Option<Format> {
        [Format::Svg, Format::Png]
            .into_iter()
            .find(|f| ext.eq_ignore_ascii_case(f.extension()))
    }
}

/// The scale a PNG export draws at by default: two pixels per world unit.
pub const PNG_SCALE: u8 = 2;

/// `file`'s file name with its extension replaced by `format`'s, or `Untitled.<ext>` when
/// there is no file or it has no file name.
pub fn default_name(file: Option<&Path>, format: Format) -> PathBuf {
    let name = file
        .and_then(Path::file_name)
        .map_or_else(|| PathBuf::from("Untitled"), PathBuf::from);
    name.with_extension(format.extension())
}

/// The largest SVG the export writes, in bytes.
// The measured worst text board with headroom.
pub const SVG_BYTES_MAX: usize = 144 << 20;

/// The most usvg nodes an SVG may build before it is rasterised: 90% of usvg's parse limit.
pub const PNG_NODES_MAX: usize = 900_000;

/// The longest side of a PNG export, in pixels.
pub const PNG_SIDE_MAX: u32 = 16_384;

/// The most pixels a PNG export may hold: 64 Mpx, so a 4000-unit board fits at 2x.
pub const PNG_PIXELS_MAX: u64 = 64 << 20;

/// The largest SVG a PNG export writes before rasterising it, in bytes.
pub const PNG_SVG_BYTES_MAX: usize = 144 << 20;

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

/// The part of a board a view shows and the longest side, in pixels, it is fitted to.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// The world region shown; `None` frames the whole board as the export does.
    pub region: Option<Rect>,
    /// The longest pixel side; 0 counts as 1.
    pub max_side: u32,
    /// The most bytes the PNG may have; `None` sets no limit.
    pub bytes_max: Option<usize>,
}

impl View {
    /// A view of `region`, or of the whole board for `None`, fitted to `max_side` pixels, with
    /// no limit on its bytes.
    pub fn new(region: Option<Rect>, max_side: u32) -> Self {
        Self {
            region,
            max_side,
            bytes_max: None,
        }
    }
}

/// What a rendered view shows.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    /// Pixels per world unit, at most 2.
    pub scale: f64,
    /// The world region in the image, as the SVG's viewBox writes it.
    pub region: Rect,
    /// The image width in pixels.
    pub width: u32,
    /// The image height in pixels.
    pub height: u32,
    /// The elements that meet the region.
    pub drawn: usize,
}

/// `board` seen through `view` as a PNG: the region (or the whole board framed as [`png`]
/// frames it) at a scale of at most 2 that fits its longest side to `view.max_side`, culled to
/// the region and held to the PNG caps. Elements are drawn one at a time, each built in full
/// only while it is drawn. A PNG over `view.bytes_max` is encoded once more, slower and often
/// smaller. `stop` is asked once the pixel caps hold, before each element the view meets and
/// before each encoding: `drawn + 2` times in all, `drawn + 3` with the second encoding.
///
/// # Errors
/// `Empty` for a whole board with nothing to draw, `TooLarge` past a pixel limit (decided
/// before `stop` is first asked) or past [`PNG_SVG_BYTES_MAX`] or [`PNG_NODES_MAX`] (counted
/// while drawing, so it can come after some elements are drawn; the image is discarded) or when
/// both encodings are over `view.bytes_max`, `Render` when rasterising fails, `Cancelled` once
/// `stop` says yes.
pub fn render_view(
    board: &Board,
    view: &View,
    options: &Options,
    stop: &dyn Fn() -> bool,
) -> Result<(Vec<u8>, Shown), ExportError> {
    png::view(
        board,
        view,
        options,
        PNG_SVG_BYTES_MAX,
        PNG_NODES_MAX,
        png::BATCH_BYTES_MIN,
        stop,
    )
}

/// What a finished export reports.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Characters no bundled face could draw, marks included; one that draws nothing anyway, such
    /// as a joiner, does not count.
    pub missing_glyphs: usize,
    /// The nodes the writer counted: one per SVG element written, plus the root.
    pub nodes: usize,
}

/// Which limit stopped an export.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    /// The node cap or the SVG byte cap: too much detail; a smaller region helps.
    Detail,
    /// The side or pixel limits of a PNG.
    Pixels,
    /// The view's own limit on the PNG's bytes, [`View::bytes_max`].
    Bytes,
}

/// Why an export failed.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// The board has nothing to draw.
    #[error("the board is empty")]
    Empty,
    /// The export would pass a size cap; the image would be `width` by `height`, in world units
    /// for an SVG and in pixels for a PNG.
    #[error("the board is too large to export ({width} x {height})")]
    TooLarge {
        /// The image width, rounded up.
        width: u32,
        /// The image height, rounded up.
        height: u32,
        /// The limit that stopped the export.
        cap: Cap,
    },
    /// Writing the output failed.
    #[error("writing the export failed: {0}")]
    Io(#[from] std::io::Error),
    /// Rasterising the SVG failed.
    #[error("rendering the export failed")]
    Render,
    /// `stop` asked the export to give up; nothing was produced.
    #[error("the export was cancelled")]
    Cancelled,
}

/// Writes `board` as an SVG to `out`, under [`SVG_BYTES_MAX`].
///
/// # Errors
/// `Empty` for a board with nothing to draw, `TooLarge` past the cap, `Io` when `out` fails.
pub fn svg(board: &Board, options: &Options, out: &mut impl Write) -> Result<Stats, ExportError> {
    write_svg(board, options, out, SVG_BYTES_MAX, usize::MAX)
}

/// Whether [`svg`] would succeed for `board`. It costs one full SVG pass, written to nowhere
/// and stopped at the cap, so ask only once another export was refused.
pub fn svg_fits(board: &Board, options: &Options) -> bool {
    svg(board, options, &mut std::io::sink()).is_ok()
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

/// The board drawn at `scale` (clamped to 1..=2) as a PNG, within [`PNG_SIDE_MAX`] and
/// [`PNG_PIXELS_MAX`]; it is never downscaled to fit.
///
/// # Errors
/// `Empty` for a board with nothing to draw, `TooLarge` with the pixel size past a limit or
/// past [`PNG_SVG_BYTES_MAX`] or [`PNG_NODES_MAX`], `Render` when rasterising fails.
pub fn png(board: &Board, scale: u8, options: &Options) -> Result<Vec<u8>, ExportError> {
    render_png(board, scale, options, PNG_SVG_BYTES_MAX, PNG_NODES_MAX)
}

/// [`png`] with its caps given: the SVG is written under `cap` bytes and `nodes` nodes, and
/// past either it is `TooLarge` with the pixel size.
pub(crate) fn render_png(
    board: &Board,
    scale: u8,
    options: &Options,
    cap: usize,
    nodes: usize,
) -> Result<Vec<u8>, ExportError> {
    png::render(
        board,
        scale,
        options,
        cap,
        nodes,
        png::BATCH_BYTES_MIN,
        &|| false,
    )
    .map(|(png, _)| png)
}

/// [`png`] that gives up with `Cancelled` once `stop` returns true at a stop point: after the
/// size caps are checked, before each element and before encoding.
///
/// # Errors
/// Those of [`png`], every cap decided before `stop` is first asked, and `Cancelled`.
pub fn png_until(
    board: &Board,
    scale: u8,
    options: &Options,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<u8>, ExportError> {
    render(board, Format::Png, scale, options, stop).map(|(png, _)| png)
}

/// `board` in `format`: the [`svg`] bytes (`scale` and `stop` unused), or the [`png_until`]
/// bytes at `scale` with the stats of the SVG pass beneath them.
///
/// # Errors
/// Those of [`svg`] or [`png_until`].
pub fn render(
    board: &Board,
    format: Format,
    scale: u8,
    options: &Options,
    stop: &dyn Fn() -> bool,
) -> Result<(Vec<u8>, Stats), ExportError> {
    match format {
        Format::Svg => {
            let mut out = Vec::new();
            let stats = svg(board, options, &mut out)?;
            Ok((out, stats))
        }
        Format::Png => png::render(
            board,
            scale,
            options,
            PNG_SVG_BYTES_MAX,
            PNG_NODES_MAX,
            png::BATCH_BYTES_MIN,
            stop,
        ),
    }
}
