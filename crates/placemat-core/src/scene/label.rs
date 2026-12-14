//! Text layout for free text and box and arrow labels: lines capped in number and length, and
//! the block measured through the injected [`TextMeasure`], sanitised.

use super::{Label, LabelLine, TextMeasure};
use crate::board::{Align, FontFamily};
use crate::text::{self, Piece};

/// The most lines a block keeps; later lines are dropped.
pub(crate) const LINES_MAX: usize = crate::board::TEXT_LINES_MAX;
/// The most characters a line keeps; the rest is cut.
pub(crate) const CHARS_MAX: usize = crate::board::TEXT_LINE_CHARS_MAX;

/// The mark that ends a line whose source goes on past what is shown.
const CUT_MARK: char = '\u{2026}';

/// The first [`LINES_MAX`] lines (split on '\n', a trailing '\r' dropped), each cut to
/// [`CHARS_MAX`] source chars and then expanded for display, and the block's width (widest
/// display line) and height (lines * line height), measured in `family`; a non-finite or
/// negative measurement counts as 0. A cut line, and the last kept line when a dropped line
/// has text, ends in `…` followed by the tag of the first hidden code point it hides.
pub(crate) fn layout(
    text: &str,
    size: f32,
    family: FontFamily,
    m: &dyn TextMeasure,
) -> (Vec<LabelLine>, f32, f32) {
    let mut source = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l));
    let kept: Vec<&str> = source.by_ref().take(LINES_MAX).collect();
    // What the dropped lines hide is shown on the last kept line: whether any has text, and
    // the first hidden code point among them.
    let (mut dropped, mut dropped_hidden) = (false, None);
    for d in source {
        dropped |= !d.is_empty();
        dropped_hidden = dropped_hidden.or_else(|| first_hidden_past(d, 0));
    }
    let last = kept.len().saturating_sub(1);
    let lines: Vec<LabelLine> = kept
        .iter()
        .enumerate()
        .map(|(n, l)| {
            let capped: String = l.chars().take(CHARS_MAX).collect();
            let mut line = LabelLine::new(&capped);
            let cut = capped.len() < l.len();
            let (below, below_hidden) = if n == last {
                (dropped, dropped_hidden)
            } else {
                (false, None)
            };
            if cut || below {
                line.mark_cut(first_hidden_past(l, CHARS_MAX).or(below_hidden));
            }
            line
        })
        .collect();
    let w = lines
        .iter()
        .map(|l| sane(m.line_width(&l.text, size, family)))
        .fold(0.0, f32::max);
    let h = sane(sane(m.line_height(size, family)) * lines.len() as f32);
    (lines, w, h)
}

/// The first hidden code point of `line` at or after char `from`. The whole line is read so
/// a context-kept code point just past `from` is judged by what stands before it.
fn first_hidden_past(line: &str, from: usize) -> Option<char> {
    let mut at = 0;
    text::pieces(line).find_map(|p| match p {
        Piece::Text(t) => {
            at += t.chars().count();
            None
        }
        Piece::Hidden(c) => {
            at += 1;
            (at > from).then_some(c)
        }
    })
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

    /// Ends the line with the cut mark and, when the cut text hides `hidden`, its tag.
    fn mark_cut(&mut self, hidden: Option<char>) {
        self.text.push(CUT_MARK);
        if let Some(c) = hidden {
            let start = self.text.len();
            self.text.push_str(&text::tag(c));
            self.hidden.push(start..self.text.len());
        }
    }
}

/// A measurement the layout can trust: finite and non-negative, else 0.
fn sane(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}

#[cfg(test)]
mod tests;
