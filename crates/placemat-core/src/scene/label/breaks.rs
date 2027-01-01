//! Where a line of a label may break, and the rows it breaks into.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation as _;

use super::sane;
use crate::board::FontFamily;
use crate::scene::{LabelLine, TextMeasure};
use crate::text::is_blank;

/// One display line ready to break: where a row may end, and how wide any stretch of it is.
/// Offsets are bytes of the line's display text.
pub(super) struct Breaks {
    /// The start of the text and the end of each cluster, ascending.
    stops: Vec<Stop>,
    clusters: Vec<usize>,
    opportunities: Vec<usize>,
}

/// What is known at one cluster boundary, so any stretch is measured by a subtraction.
#[derive(Clone, Copy, Default)]
struct Stop {
    at: usize,
    /// The width of all the text before.
    before: f64,
    /// The end of the last cluster before that is not blank, else 0.
    text_end: usize,
    /// The start of the first cluster from here on that is not blank, else the text's end.
    text_start: usize,
}

impl Breaks {
    /// Reads `line`, measuring each char alone at `size` in `family`.
    pub(super) fn new(
        line: &LabelLine,
        size: f32,
        family: FontFamily,
        m: &dyn TextMeasure,
    ) -> Breaks {
        let text = line.text.as_str();
        let inside_a_tag = |at: usize| {
            let past = line.hidden.partition_point(|tag| tag.end <= at);
            line.hidden.get(past).is_some_and(|tag| tag.start < at)
        };
        let clusters: Vec<usize> = text
            .grapheme_indices(true)
            .map(|(start, cluster)| start + cluster.len())
            .filter(|&end| !inside_a_tag(end))
            .collect();
        let opportunities = unicode_linebreak::linebreaks(text)
            .map(|(at, _)| at)
            .filter(|at| clusters.binary_search(at).is_ok())
            .collect();

        let mut last = Stop {
            text_start: text.len(),
            ..Stop::default()
        };
        let mut stops = Vec::with_capacity(clusters.len() + 1);
        stops.push(last);
        let mut buffer = [0; 4];
        for &end in &clusters {
            let (start, cluster) = (last.at, text.get(last.at..end).unwrap_or_default());
            for c in cluster.chars() {
                let wide = m.line_width(c.encode_utf8(&mut buffer), size, family);
                last.before += f64::from(sane(wide));
            }
            last.at = end;
            if !cluster.chars().all(is_blank) {
                last.text_end = end;
                // The stops since the text before all wait for this cluster's start.
                let waiting = stops.iter_mut().rev();
                for stop in waiting.take_while(|s| s.text_start == text.len()) {
                    stop.text_start = start;
                }
            }
            stops.push(last);
        }
        Breaks {
            stops,
            clusters,
            opportunities,
        }
    }

    /// The byte length of the text.
    pub(super) fn len(&self) -> usize {
        self.clusters.last().copied().unwrap_or(0)
    }

    /// The ends of the clusters: graphemes, with a hidden character's tag kept whole. Ascending.
    pub(super) fn clusters(&self) -> &[usize] {
        &self.clusters
    }

    /// The line-break opportunities that are also cluster ends, the text's end included. Ascending.
    pub(super) fn opportunities(&self) -> &[usize] {
        &self.opportunities
    }

    /// The width of `at`, blanks included.
    pub(super) fn width(&self, at: Range<usize>) -> f64 {
        self.stop(at.end).before - self.stop(at.start).before
    }

    /// `at` without the blank clusters at its ends; empty when it has nothing else.
    pub(super) fn shown(&self, at: Range<usize>) -> Range<usize> {
        let (start, end) = (self.stop(at.start).text_start, self.stop(at.end).text_end);
        if start < end {
            start..end
        } else {
            at.start..at.start
        }
    }

    /// The width of the widest stretch between two opportunities, as shown.
    pub(super) fn longest(&self) -> f64 {
        let starts = std::iter::once(&0).chain(&self.opportunities);
        starts
            .zip(&self.opportunities)
            .map(|(&start, &end)| self.width(self.shown(start..end)))
            .fold(0.0, f64::max)
    }

    /// The end of each row when what a row shows may be `width` wide. At least one row.
    pub(super) fn rows(&self, width: f64) -> Vec<usize> {
        let mut rows = Vec::new();
        let mut text = self.stop(0).text_start;
        while text < self.len() {
            let end = self.row_end(text, |end| self.width(self.shown(text..end)) <= width);
            // The blanks after a row's text hang on it, so the next row starts with text.
            text = self.stop(end).text_start;
            rows.push(text);
        }
        if rows.is_empty() {
            rows.push(self.len());
        }
        rows
    }

    /// Where a row from `start` ends: the last opportunity that `fits`, else the last cluster
    /// that does, else the first cluster. `fits` must not hold again once it has failed.
    pub(super) fn row_end(&self, start: usize, fits: impl Fn(usize) -> bool) -> usize {
        let last = |ends: &[usize]| {
            let past = ends.get(after(ends, start)..).unwrap_or_default();
            past.iter().copied().take_while(|&end| fits(end)).last()
        };
        last(&self.opportunities)
            .or_else(|| last(&self.clusters))
            .or_else(|| next(&self.clusters, start))
            .unwrap_or(self.len())
    }

    /// The boundary at `at`, or the last one before it.
    fn stop(&self, at: usize) -> Stop {
        let after = self.stops.partition_point(|s| s.at <= at);
        let stop = self.stops.get(after.saturating_sub(1));
        stop.copied().unwrap_or_default()
    }
}

/// The index in `ends`, which ascend, of the first past `at`.
pub(super) fn after(ends: &[usize], at: usize) -> usize {
    ends.partition_point(|&end| end <= at)
}

/// The first of `ends`, which ascend, past `at`.
pub(super) fn next(ends: &[usize], at: usize) -> Option<usize> {
    ends.get(after(ends, at)).copied()
}

#[cfg(test)]
mod tests;
