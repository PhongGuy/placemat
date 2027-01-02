//! Text layout for free text and box and arrow labels: lines capped in number and length, and
//! the block measured through the injected [`TextMeasure`], sanitised. A box label that does not
//! fit its shape is then broken into rows, each a line of its own; free text and arrow labels
//! keep their stored lines.

use super::{Label, LabelLine, TextMeasure};
use crate::board::{Align, FontFamily, LABEL_FONT};
use crate::font::overhang_em;
use crate::text::{self, Piece};
use std::ops::Range;

mod breaks;
mod in_shape;
mod kit;

pub(super) use in_shape::in_shape;
pub use in_shape::{WrappedLabel, wrapped_label};

/// The size of a box or arrow label's font, in world units.
pub(super) const LABEL_SIZE: f32 = LABEL_FONT.size as f32 / 10.0;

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
/// has text, ends in `…` followed by the tag of the first hidden code point it hides. Each
/// word of the whole text that mixes lookalike scripts is ranged on the line that shows it,
/// and one that is cut or dropped, wholly or in part, is ranged on the `…` that stands for it.
pub(crate) fn layout(
    text: &str,
    size: f32,
    family: FontFamily,
    m: &dyn TextMeasure,
) -> (Vec<LabelLine>, f32, f32) {
    // Each line carries its byte offset in the raw text, so the detector's ranges, found once
    // on the whole text, can be made line-local; a stripped '\r' still counts in the offset.
    let mut next = 0;
    let mut source = text.split('\n').map(|raw| {
        let start = next;
        next += raw.len() + 1;
        (start, raw.strip_suffix('\r').unwrap_or(raw))
    });
    let kept: Vec<(usize, &str)> = source.by_ref().take(LINES_MAX).collect();
    let flagged: Vec<Range<usize>> = text::lookalike_words(text).collect();
    // What the dropped lines hide is shown on the last kept line: whether any has text, and
    // the first hidden code point among them.
    let (mut dropped, mut dropped_hidden) = (false, None);
    for (_, d) in source {
        dropped |= !d.is_empty();
        dropped_hidden = dropped_hidden.or_else(|| text::first_hidden_past(d, 0));
    }
    let last = kept.len().saturating_sub(1);
    let lines: Vec<LabelLine> = kept
        .iter()
        .enumerate()
        .map(|(n, &(start, l))| {
            let capped: String = l.chars().take(CHARS_MAX).collect();
            // Keep the part of each flagged word that falls on the shown text of this line.
            let end = start + capped.len();
            let local: Vec<Range<usize>> = flagged
                .iter()
                .map(|r| r.start.max(start)..r.end.min(end))
                .filter(|r| r.start < r.end)
                .map(|r| r.start - start..r.end - start)
                .collect();
            let mut line = LabelLine::marked(&capped, &local);
            let cut = capped.len() < l.len();
            let (below, below_hidden) = if n == last {
                (dropped, dropped_hidden)
            } else {
                (false, None)
            };
            if cut || below {
                // What the mark stands for: this line's cut tail and, on the last kept line,
                // every dropped line after it. A flagged word reaching in there marks the mark.
                let tail_end = if n == last {
                    text.len()
                } else {
                    start + l.len()
                };
                let lookalike = flagged.iter().any(|r| r.start < tail_end && end < r.end);
                line.mark_cut(
                    text::first_hidden_past(l, CHARS_MAX).or(below_hidden),
                    lookalike,
                );
            }
            line
        })
        .collect();
    let (w, h) = block(&lines, size, family, m);
    (lines, w, h)
}

/// The width of the widest of `lines` and the height of all of them, sanitised.
fn block(lines: &[LabelLine], size: f32, family: FontFamily, m: &dyn TextMeasure) -> (f32, f32) {
    let w = lines
        .iter()
        .map(|l| sane(m.line_width(&l.text, size, family)))
        .fold(0.0, f32::max);
    let h = sane(sane(m.line_height(size, family)) * lines.len() as f32);
    (w, h)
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
    /// A label over `lines` laid out in a block `width` wide, its glyph and marked-char
    /// counts and its overhang taken here so no frame walks the text.
    pub(crate) fn new(
        lines: Vec<LabelLine>,
        world_size: f32,
        family: FontFamily,
        at: (f64, f64),
        width: f32,
        align: Align,
    ) -> Label {
        let glyphs = lines
            .iter()
            .map(|l| l.text.chars().filter(|&c| !text::is_blank(c)).count())
            .fold(0, usize::saturating_add);
        // Every char under a flagged range, tag and cut-mark chars included.
        let marks = lines
            .iter()
            .flat_map(|l| l.lookalike.iter().filter_map(|r| l.text.get(r.clone())))
            .map(|s| s.chars().count())
            .fold(0, usize::saturating_add);
        let overhang = lines
            .iter()
            .map(|l| overhang_em(&l.text, family))
            .fold(0.0, f32::max)
            * world_size;
        Label {
            lines,
            world_size,
            family,
            at,
            align,
            width,
            overhang,
            glyphs,
            marks,
        }
    }
}

impl LabelLine {
    /// One source line expanded for display, with no cap: each hidden code point becomes its
    /// tag, recorded as a byte range, and each tab one space.
    pub fn new(line: &str) -> LabelLine {
        LabelLine::marked(line, &[])
    }

    /// `line` expanded as [`LabelLine::new`] expands it, with each of `flagged` (source byte
    /// ranges of `line`, ascending and disjoint, on char boundaries) mapped to the display
    /// bytes it becomes.
    pub(crate) fn marked(line: &str, flagged: &[Range<usize>]) -> LabelLine {
        let mut out = String::with_capacity(line.len());
        let mut hidden = Vec::new();
        let mut lookalike = Vec::with_capacity(flagged.len());
        // Walk the pieces with the source offset beside the display offset. Text keeps its
        // byte length, so an offset inside it shifts; a tag stands whole for its one char.
        let (mut ranges, mut open) = (flagged.iter().peekable(), None);
        let mut src = 0;
        for piece in text::pieces(line) {
            let shown_from = out.len();
            let (src_end, is_text) = match piece {
                Piece::Text(t) => {
                    out.extend(t.chars().map(text::shown));
                    (src + t.len(), true)
                }
                Piece::Hidden(c) => {
                    out.push_str(&text::tag(c));
                    hidden.push(shown_from..out.len());
                    (src + c.len_utf8(), false)
                }
            };
            // Open each range that starts in this piece and close each that ends in it; one
            // that runs on stays open for a later piece.
            while let Some(r) = ranges.peek() {
                if open.is_none() && r.start < src_end {
                    // A tag is one source char, so a range starting on it starts at offset 0.
                    open = Some(shown_from + r.start.saturating_sub(src));
                }
                let (Some(from), true) = (open, r.end <= src_end) else {
                    break;
                };
                let to = if is_text {
                    shown_from + r.end.saturating_sub(src)
                } else {
                    out.len()
                };
                lookalike.push(from..to);
                open = None;
                ranges.next();
            }
            src = src_end;
        }
        LabelLine {
            text: out,
            hidden,
            lookalike,
            continues: false,
        }
    }

    /// The stretch `at` of the display text as a line of its own, its ranges cut to it.
    pub(super) fn part(&self, at: Range<usize>) -> LabelLine {
        // The ranges ascend, so a row finds its first by search and stops at the first past it.
        let cut = |ranges: &[Range<usize>]| {
            let first = ranges.partition_point(|r| r.end <= at.start);
            let rest = ranges.get(first..).unwrap_or_default().iter();
            rest.take_while(|r| r.start < at.end)
                .map(|r| r.start.max(at.start)..r.end.min(at.end))
                .filter(|r| r.start < r.end)
                .map(|r| r.start - at.start..r.end - at.start)
                .collect()
        };
        LabelLine {
            text: self.text.get(at.clone()).unwrap_or_default().to_owned(),
            hidden: cut(&self.hidden),
            lookalike: cut(&self.lookalike),
            continues: self.continues,
        }
    }

    /// Ends the line with the cut mark and, when the cut text hides `hidden`, its tag; when
    /// `lookalike`, the cut mark's three bytes join the lookalike ranges, merged into a range
    /// that ends where the mark starts.
    fn mark_cut(&mut self, hidden: Option<char>, lookalike: bool) {
        let mark = self.text.len();
        self.text.push(CUT_MARK);
        if lookalike {
            // The ranges end at or before the mark, so only the last can touch it; growing
            // that one keeps a word and its cut tail one range.
            match self.lookalike.last_mut() {
                Some(r) if r.end == mark => r.end = self.text.len(),
                _ => self.lookalike.push(mark..self.text.len()),
            }
        }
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
