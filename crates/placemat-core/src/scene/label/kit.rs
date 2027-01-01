//! How the kit's textarea breaks a line, and the width at which its rows are the scene's.
//! Unlike the scene, the kit counts the blanks after a row's text and can start a row with one.

use std::ops::Range;

use super::breaks::{Breaks, after, next};

/// What is added to the widest row when no row could take more: one em of the label font.
const EM: f64 = 20.0;
/// How far past the wrap width the editor may be when no width gives the scene's rows.
const PAST_WRAP: f64 = 8.0;

/// The rows the kit's textarea breaks `line` into at `width`: each ends at the last opportunity,
/// else the last cluster, whose whole width fits, trailing blanks counted; at least one cluster.
pub(super) fn kit_rows(line: &Breaks, width: f64) -> Vec<usize> {
    let (mut rows, mut from) = (Vec::new(), 0);
    while from < line.len() {
        from = line.row_end(from, |end| line.width(from..end) <= width);
        rows.push(from);
    }
    if rows.is_empty() {
        rows.push(0);
    }
    rows
}

/// The widths at which the kit should give `rows`, one list per line; the end is infinite when no
/// row could take more. It can be empty, and the kit can still break elsewhere inside it.
pub(super) fn kit_range(lines: &[Breaks], rows: &[Vec<usize>]) -> Range<f64> {
    let (mut low, mut high) = (0.0_f64, f64::INFINITY);
    for (line, ends) in lines.iter().zip(rows) {
        let starts = std::iter::once(&0).chain(ends);
        for (&start, &end) in starts.zip(ends) {
            let (clusters, words) = (line.clusters(), line.opportunities());
            // A cluster alone has its row however narrow the editor is.
            if after(clusters, end) - after(clusters, start) > 1 {
                low = low.max(line.width(start..end));
            }
            let pieces = if words.binary_search(&end).is_ok() {
                words
            } else {
                clusters
            };
            if let Some(more) = next(pieces, end) {
                high = high.min(line.width(start..more));
            }
        }
    }
    low..high
}

/// The width to wrap the editor at, and whether the kit's rule there gives core's rows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct EditorWidth {
    pub(super) width: f32,
    pub(super) matches: bool,
}

/// The width at which the kit gives `rows`, which are core's, broken at `wrap`. Where there is
/// none, one near `wrap` at which the kit's own rows hold as the width moves a little.
pub(super) fn editor_width(lines: &[Breaks], rows: &[Vec<usize>], wrap: f64) -> EditorWidth {
    let at = |width: f64| {
        let narrowed = width as f32;
        let width = if narrowed.is_finite() {
            narrowed
        } else {
            wrap as f32
        };
        // Checked at the width handed out, since rounding can move a row's end.
        let kit = lines.iter().map(|line| kit_rows(line, f64::from(width)));
        EditorWidth {
            width,
            matches: kit.eq(rows.iter().cloned()),
        }
    };
    let range = kit_range(lines, rows);
    let narrowest = range.start;
    if let Some(middle) = middle(range) {
        let found = at(middle);
        if found.matches || !(middle as f32).is_finite() {
            return found;
        }
    }
    let near = narrowest.min(wrap + PAST_WRAP);
    let kit: Vec<_> = lines.iter().map(|line| kit_rows(line, near)).collect();
    at(middle(kit_range(lines, &kit)).unwrap_or(near))
}

/// A width well inside `range`, or None when it is empty.
fn middle(range: Range<f64>) -> Option<f64> {
    if range.is_empty() {
        None
    } else if range.end.is_infinite() {
        Some(range.start + EM)
    } else {
        Some(f64::midpoint(range.start, range.end))
    }
}

#[cfg(test)]
mod tests;
