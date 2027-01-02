//! A box label inside its shape: whether it fits as it is stored, and else its rows.

use std::f64::consts::FRAC_1_SQRT_2;

use super::breaks::Breaks;
use super::kit::{EditorWidth, editor_width};
use super::{LABEL_SIZE, block, layout};
use crate::board::{Element, LABEL_FONT};
use crate::scene::rough::{Shape, shape_of};
use crate::scene::{LINE_HEIGHT_EM, LabelLine, TextMeasure};

/// The space kept clear in a row's chord, both sides together.
const PAD: f64 = 10.0;
/// The narrowest a label is wrapped, so a small shape does not turn it into a column of letters.
const NARROWEST: f64 = 60.0;
/// How often the row count may grow before the label takes the shape's least chord.
const PASSES: usize = 16;

/// Whether a label's `block`, centred, lies inside the outline of a `shape` of `size`.
pub(super) fn fits(shape: Shape, size: (f64, f64), block: (f64, f64)) -> bool {
    let (across, down) = (block.0 / size.0, block.1 / size.1);
    match shape {
        Shape::Rect => across <= 1.0 && down <= 1.0,
        Shape::Ellipse => across * across + down * down <= 1.0,
        Shape::Diamond => across + down <= 1.0,
    }
}

/// The width to wrap `rows` rows at, where `longest` is the widest piece that cannot break.
pub(super) fn wrap_width(shape: Shape, size: (f64, f64), rows: usize, longest: f64) -> f64 {
    let (w, h) = size;
    let down = (row_height() * rows as f64 / h).min(1.0);
    // The chord at the block's top edge, never less than the widest inscribed rectangle's.
    let chord = match shape {
        Shape::Rect => w,
        Shape::Ellipse => w * (1.0 - down * down).sqrt().max(FRAC_1_SQRT_2),
        Shape::Diamond => w * (1.0 - down).max(0.5),
    };
    // A word is kept whole if the shape is as wide, though it may then cross the outline.
    let word = if longest <= w { longest } else { chord };
    (chord - PAD).max(word).max(NARROWEST)
}

/// A row's height by the line height every label is painted with.
fn row_height() -> f64 {
    f64::from(LABEL_SIZE * LINE_HEIGHT_EM)
}

/// A box label laid out in its shape.
pub(in crate::scene) struct Laid {
    /// The lines to draw: the source lines when the label fits, else the rows.
    pub(in crate::scene) lines: Vec<LabelLine>,
    /// The widest line, in world units.
    pub(in crate::scene) width: f32,
    /// The height of the block, in world units.
    pub(in crate::scene) height: f32,
    /// How the lines were broken; None when the label is laid out as it is stored.
    pub(super) wrap: Option<Wrap>,
}

/// The source lines, core's rows of each, and the width they were broken at.
pub(super) struct Wrap {
    pub(super) lines: Vec<Breaks>,
    pub(super) rows: Vec<Vec<usize>>,
    pub(super) width: f64,
}

/// `text` in the label font inside `shape`; a box with a zero side never wraps.
pub(in crate::scene) fn in_shape(
    text: &str,
    shape: Shape,
    size: (f64, f64),
    m: &dyn TextMeasure,
) -> Laid {
    let family = LABEL_FONT.family;
    let (stored, width, height) = layout(text, LABEL_SIZE, family, m);
    let flat = size.0 <= 0.0 || size.1 <= 0.0;
    if flat || fits(shape, size, (f64::from(width), f64::from(height))) {
        return Laid {
            lines: stored,
            width,
            height,
            wrap: None,
        };
    }
    let breaks = stored.iter().map(|l| Breaks::new(l, LABEL_SIZE, family, m));
    let wrap = broken(breaks.collect(), shape, size);
    let mut lines = Vec::new();
    for ((line, breaks), ends) in stored.iter().zip(&wrap.lines).zip(&wrap.rows) {
        let starts = std::iter::once(&0).chain(ends);
        let rows = starts.zip(ends).map(|(&start, &end)| start..end);
        // Where the row breaks says whether it is a later one; what it shows may start past 0 on
        // the first, which drops its leading blanks.
        lines.extend(rows.map(|row| LabelLine {
            continues: row.start > 0,
            ..line.part(breaks.shown(row))
        }));
    }
    let (width, height) = block(&lines, LABEL_SIZE, family, m);
    Laid {
        lines,
        width,
        height,
        wrap: Some(wrap),
    }
}

/// A box label broken into rows, for an editor over it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct WrappedLabel {
    /// The rows as the scene draws them.
    pub rows: Vec<LabelLine>,
    /// The width, in world units, to wrap the editor at.
    pub width: f32,
    /// Whether the kit's rule at `width` gives `rows`.
    pub matches: bool,
}

/// How `e`'s label would be laid out if it read `text`. None when it would be drawn as it is
/// stored: it lies inside the outline, it is empty, or `e` is no box or a flat one.
pub fn wrapped_label(e: &Element, text: &str, m: &dyn TextMeasure) -> Option<WrappedLabel> {
    let (shape, b) = shape_of(e).filter(|_| !text.is_empty())?;
    let size = (f64::from(b.size.w).abs(), f64::from(b.size.h).abs());
    let laid = in_shape(text, shape, size, m);
    let wrap = laid.wrap?;
    let EditorWidth { width, matches } = editor_width(&wrap.lines, &wrap.rows, wrap.width);
    Some(WrappedLabel {
        rows: laid.lines,
        width,
        matches,
    })
}

/// Breaks `lines` at the width their own number of rows allows. More rows leave less width in an
/// ellipse or a diamond, so the count grows until it holds.
fn broken(lines: Vec<Breaks>, shape: Shape, size: (f64, f64)) -> Wrap {
    let longest = lines.iter().map(Breaks::longest).fold(0.0, f64::max);
    let at = |count: usize| {
        let width = wrap_width(shape, size, count, longest);
        let rows: Vec<Vec<usize>> = lines.iter().map(|l| l.rows(width)).collect();
        (rows, width)
    };
    let mut count = lines.len();
    for _ in 0..PASSES {
        let (rows, width) = at(count);
        let got = rows.iter().map(Vec::len).sum();
        if got <= count {
            return Wrap { lines, rows, width };
        }
        count = got;
    }
    // Rows that fill the height leave the least chord there is.
    let (rows, width) = at((size.1 / row_height()).ceil() as usize);
    Wrap { lines, rows, width }
}

#[cfg(test)]
mod tests;
