//! The pen's capture math: a filtered, smoothed point buffer per stroke, and the
//! simplification that runs once on release.

// Nothing outside the tests calls these until the pen joins the tool set.
#![cfg_attr(not(test), allow(dead_code))]

use super::snapped;
use crate::board::{Board, LIMITS, Path, Point};
use crate::scene::INK_SIZE_FACTOR;

/// Upstream's streamline lerp at streamline 0.5: 0.15 + (1 - 0.5) * 0.85.
pub(crate) const CAPTURE_LERP: f64 = 0.575;

/// The most points a new stroke may take on `board`: min(points_per_element, points_left()).
pub(crate) fn cap(board: &Board) -> usize {
    LIMITS.points_per_element.min(board.points_left())
}

/// The simplification tolerance in world units for `zoom` and a stroke `width` in tenths.
pub(crate) fn tolerance(zoom: f64, width: u16) -> f64 {
    // Half a screen pixel, never more than an eighth of the ink, never under the tenths grid.
    // Chained min and max rather than clamp, which panics when the eighth falls under the floor.
    let size = (f64::from(width) / 10.0).max(0.1) * f64::from(INK_SIZE_FACTOR);
    (0.5 / zoom).min(size / 8.0).max(0.1)
}

/// Iterative Ramer-Douglas-Peucker: a subsequence of `points` keeping the first and last.
pub(crate) fn simplify(points: &[(f64, f64)], tolerance: f64) -> Vec<(f64, f64)> {
    // Mark the points to keep with an explicit span stack, so 10,000 points cannot overflow it.
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut spans = vec![(0, n - 1)];
    while let Some((a, b)) = spans.pop() {
        let (pa, pb) = (points[a], points[b]);
        let (mut far, mut at) = (0.0, a);
        for (i, p) in points.iter().enumerate().take(b).skip(a + 1) {
            let d = to_segment(*p, pa, pb);
            if d > far {
                (far, at) = (d, i);
            }
        }
        if far > tolerance {
            keep[at] = true;
            spans.push((a, at));
            spans.push((at, b));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

/// Distance from `p` to the segment `a`-`b`.
fn to_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// One stroke being drawn: the captured points in world units, smoothed toward the pointer.
#[derive(Clone, Debug)]
pub(crate) struct Ink {
    /// The snapped press the committed path is relative to.
    origin: Point,
    /// The last pointer position taken, which the one-pixel filter measures from.
    raw: (f64, f64),
    points: Vec<(f64, f64)>,
    cap: usize,
}

impl Ink {
    /// A stroke pressed at `at` holding at most `cap` points (cap >= 1); its origin is `snapped(at)`.
    pub(crate) fn new(at: (f64, f64), cap: usize) -> Self {
        Self {
            origin: snapped(at),
            raw: at,
            points: vec![at],
            cap: cap.max(1),
        }
    }

    /// Takes a move at `at` when it is at least 1/zoom from the last taken raw position and the
    /// cap allows; appends the lerped point. True when a point was appended.
    pub(crate) fn push(&mut self, at: (f64, f64), zoom: f64) -> bool {
        let far_enough = (at.0 - self.raw.0).hypot(at.1 - self.raw.1) >= 1.0 / zoom;
        let Some(&last) = self.points.last() else {
            return false;
        };
        if self.points.len() >= self.cap || !far_enough {
            return false;
        }
        self.raw = at;
        self.points.push((
            last.0 + (at.0 - last.0) * CAPTURE_LERP,
            last.1 + (at.1 - last.1) * CAPTURE_LERP,
        ));
        true
    }

    /// How many points are captured.
    pub(crate) fn len(&self) -> usize {
        self.points.len()
    }

    /// The captured points as a path: tenths relative to the origin, rounded, consecutive repeats dropped.
    pub(crate) fn path(&self) -> Path {
        tenths(self.origin, &self.points)
    }

    /// The committed path: the raw release point (when given) appended unless it equals the
    /// last captured point, replacing it at the cap; simplified at tolerance(zoom, width), then
    /// as `path`.
    pub(crate) fn finish(mut self, at: Option<(f64, f64)>, zoom: f64, width: u16) -> Path {
        // The release ends the stroke under the pointer rather than at the streamline's lag.
        if let Some(at) = at
            && self.points.last() != Some(&at)
        {
            if self.points.len() >= self.cap {
                self.points.pop();
            }
            self.points.push(at);
        }
        tenths(self.origin, &simplify(&self.points, tolerance(zoom, width)))
    }
}

/// `points` in tenths relative to `origin`, with points that round together merged. Values out
/// of range saturate and are left for `Board::insert` to refuse.
fn tenths(origin: Point, points: &[(f64, f64)]) -> Path {
    let tenth = |v: f64, o: i32| ((v - f64::from(o)) * 10.0).round() as i32;
    let mut out: Vec<Point> = points
        .iter()
        .map(|&(x, y)| Point::new(tenth(x, origin.x), tenth(y, origin.y)))
        .collect();
    out.dedup();
    Path::new(origin, out)
}

#[cfg(test)]
mod tests;
