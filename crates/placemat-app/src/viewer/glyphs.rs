//! The pure half of painting a label line at its exact size: a line shaped at its smaller
//! raster size is laid out at the exact size by scaling its metrics and glyph positions, and
//! GPUI's own `LineLayout::paint` then draws the raster glyphs at those positions. A row that
//! the shaper would read in another direction than its paragraph is shaped inside a [`Frame`].

use std::sync::Arc;

use gpui_kit::{DecorationRun, LineLayout, ShapedGlyph, ShapedRun, SharedString, TextRun, point};
use placemat_core::scene::{LabelLine, glyph_px};
use unicode_bidi::{Direction, get_base_direction};

/// The direction a row is made to read in, by a pair of Unicode embedding marks around it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    /// Between U+202A and U+202C.
    LeftToRight,
    /// Between U+202B and U+202C.
    RightToLeft,
}

/// Ends either frame.
const POP: char = '\u{202C}';
/// The bytes each of the three marks takes.
const MARK_LEN: usize = POP.len_utf8();

/// The direction of the first strong letter of `line`, a tag's own letters left out: they stand
/// for a code point that is not read.
fn base(line: &LabelLine) -> Direction {
    let mut at = 0;
    for tag in &line.hidden {
        let shown = line.text.get(at..tag.start).unwrap_or_default();
        let found = get_base_direction(shown);
        if found != Direction::Mixed {
            return found;
        }
        at = tag.end;
    }
    get_base_direction(line.text.get(at..).unwrap_or_default())
}

/// The frame each of `lines` is shaped in, None for a line to shape as it is. A paragraph, one
/// source line and the rows that continue it, reads in the direction of its first strong
/// letter, or left to right without one.
pub fn frames(lines: &[LabelLine]) -> Vec<Option<Frame>> {
    let mut frames = Vec::with_capacity(lines.len());
    for paragraph in lines.chunk_by(|_, next| next.continues) {
        let strong = paragraph.iter().map(base).find(|d| *d != Direction::Mixed);
        let rtl = strong == Some(Direction::Rtl);
        // Windows reads every text left to right, so a right-to-left paragraph is framed even
        // where a row's own letters would do. A row with a tag is not: GPUI colours runs by
        // rising index, and a frame could turn the row.
        frames.extend(paragraph.iter().map(|line| {
            let turns = rtl || base(line) == Direction::Rtl;
            let frame = if rtl {
                Frame::RightToLeft
            } else {
                Frame::LeftToRight
            };
            (turns && line.hidden.is_empty()).then_some(frame)
        }));
    }
    frames
}

/// `line` laid out at the exact size `px` by `shape`, which shapes a text and its runs at the
/// raster size. Inside a `frame`, `shape` gets the marks too, and the layout given back has
/// none of them: its glyphs, indices and length are those of `line.text`.
pub fn shape_row(
    line: &LabelLine,
    frame: Option<Frame>,
    runs: &[TextRun],
    px: f32,
    shape: impl FnOnce(SharedString, &[TextRun]) -> Arc<LineLayout>,
) -> LineLayout {
    let Some(frame) = frame else {
        return scaled(&shape(SharedString::from(line.text.clone()), runs), px);
    };
    let (text, runs) = framed(&line.text, frame, runs);
    let layout = shape(SharedString::from(text), &runs);
    scaled(&unframed(&layout, line.text.len()), px)
}

/// `text` between the marks of `frame`, the first and the last of its `runs` taking them in.
fn framed(text: &str, frame: Frame, runs: &[TextRun]) -> (String, Vec<TextRun>) {
    let open = match frame {
        Frame::LeftToRight => '\u{202A}',
        Frame::RightToLeft => '\u{202B}',
    };
    let mut runs = runs.to_vec();
    if let Some(first) = runs.first_mut() {
        first.len += MARK_LEN;
    }
    if let Some(last) = runs.last_mut() {
        last.len += MARK_LEN;
    }
    (format!("{open}{text}{POP}"), runs)
}

/// The `layout` of a framed text of `len` bytes without the marks' glyphs, its indices and
/// length those of the text alone. The marks have no width, so nothing moves sideways. The font
/// they are found in counts in the ascent and descent, which can lift a lone word under a pixel.
fn unframed(layout: &LineLayout, len: usize) -> LineLayout {
    let text = MARK_LEN..MARK_LEN + len;
    let bare = |run: &ShapedRun| ShapedRun {
        font_id: run.font_id,
        glyphs: run
            .glyphs
            .iter()
            .filter(|g| text.contains(&g.index))
            .map(|g| ShapedGlyph {
                index: g.index - MARK_LEN,
                ..g.clone()
            })
            .collect(),
    };
    LineLayout {
        font_size: layout.font_size,
        width: layout.width,
        ascent: layout.ascent,
        descent: layout.descent,
        runs: layout
            .runs
            .iter()
            .map(bare)
            .filter(|run| !run.glyphs.is_empty())
            .collect(),
        len,
    }
}

/// `layout` shaped at its raster size, laid out at the exact size `px`: width, ascent,
/// descent and every glyph position scaled by `px / layout.font_size`; font size, runs'
/// fonts, glyph ids, indices, emoji flags and length kept.
pub fn scaled(layout: &LineLayout, px: f32) -> LineLayout {
    let raster = f32::from(layout.font_size);
    // A zero raster size has nothing to scale from; keep the layout as shaped.
    let s = if raster > 0.0 { px / raster } else { 1.0 };
    let runs = layout
        .runs
        .iter()
        .map(|run| ShapedRun {
            font_id: run.font_id,
            glyphs: run
                .glyphs
                .iter()
                .map(|g| ShapedGlyph {
                    position: point(g.position.x * s, g.position.y * s),
                    ..g.clone()
                })
                .collect(),
        })
        .collect();
    LineLayout {
        font_size: layout.font_size,
        width: layout.width * s,
        ascent: layout.ascent * s,
        descent: layout.descent * s,
        runs,
        len: layout.len,
    }
}

/// The decoration runs GPUI paints `runs` with: the same lengths, colours and backgrounds,
/// no underline or strikethrough.
pub fn decorations(runs: &[TextRun]) -> Vec<DecorationRun> {
    runs.iter()
        .map(|run| DecorationRun {
            len: u32::try_from(run.len).unwrap_or(u32::MAX),
            color: run.color,
            background_color: run.background_color,
            underline: None,
            strikethrough: None,
        })
        .collect()
}

/// The size `label_lines` shapes a label of exact size `px` at: `glyph_px` at the window's
/// scale factor, settled unless the canvas is moving.
pub fn raster_px(px: f32, scale_factor: f64, moving: bool) -> f32 {
    glyph_px(px, scale_factor as f32, !moving)
}
