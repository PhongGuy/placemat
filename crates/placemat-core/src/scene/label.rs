//! Text layout for free text and box and arrow labels: lines capped in number and length, and
//! the block measured through the injected [`TextMeasure`], sanitised.

use super::{Label, LabelLine, TextMeasure};
use crate::board::{Align, FontFamily};
use crate::text::{self, Piece};

/// The most lines a block keeps; later lines are dropped.
pub(crate) const LINES_MAX: usize = crate::board::TEXT_LINES_MAX;
/// The most characters a line keeps; the rest is cut.
pub(crate) const CHARS_MAX: usize = crate::board::TEXT_LINE_CHARS_MAX;

/// The first [`LINES_MAX`] lines (split on '\n', a trailing '\r' dropped), each cut to
/// [`CHARS_MAX`] source chars and then expanded for display, and the block's width (widest
/// display line) and height (lines * line height), measured in `family`; a non-finite or
/// negative measurement counts as 0.
pub(crate) fn layout(
    text: &str,
    size: f32,
    family: FontFamily,
    m: &dyn TextMeasure,
) -> (Vec<LabelLine>, f32, f32) {
    let lines: Vec<LabelLine> = text
        .split('\n')
        .take(LINES_MAX)
        .map(|l| {
            let l = l.strip_suffix('\r').unwrap_or(l);
            let capped: String = l.chars().take(CHARS_MAX).collect();
            LabelLine::new(&capped)
        })
        .collect();
    let w = lines
        .iter()
        .map(|l| sane(m.line_width(&l.text, size, family)))
        .fold(0.0, f32::max);
    let h = sane(sane(m.line_height(size, family)) * lines.len() as f32);
    (lines, w, h)
}

/// Whether `text`, split into lines the way [`layout`] splits it but never cut, would show a
/// hidden-character tag.
pub(crate) fn shows_hidden(text: &str) -> bool {
    text.split('\n').any(|l| {
        let l = l.strip_suffix('\r').unwrap_or(l);
        text::pieces(l).any(|p| matches!(p, Piece::Hidden(_)))
    })
}

impl Label {
    /// A label over laid-out `lines`, its glyph count taken here so no frame walks the text.
    pub(crate) fn new(
        lines: Vec<LabelLine>,
        world_size: f32,
        family: FontFamily,
        at: (f64, f64),
        align: Align,
    ) -> Label {
        let glyphs = lines
            .iter()
            .map(|l| l.text.chars().filter(|c| !c.is_whitespace()).count())
            .fold(0, usize::saturating_add);
        Label {
            lines,
            world_size,
            family,
            at,
            align,
            glyphs,
        }
    }
}

impl LabelLine {
    /// One source line expanded for display, with no cap: each hidden code point becomes its
    /// tag, recorded as a byte range, and each tab one space.
    pub fn new(line: &str) -> LabelLine {
        let mut out = String::with_capacity(line.len());
        let mut hidden = Vec::new();
        for piece in text::pieces(line) {
            match piece {
                Piece::Text(t) => out.extend(t.chars().map(text::shown)),
                Piece::Hidden(c) => {
                    let start = out.len();
                    out.push_str(&text::tag(c));
                    hidden.push(start..out.len());
                }
            }
        }
        LabelLine { text: out, hidden }
    }
}

/// A measurement the layout can trust: finite and non-negative, else 0.
fn sane(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}

#[cfg(test)]
mod tests;
