//! The resize gesture's maths: which handle a press grabs, the draft a drag makes from the
//! element as it was, and the geometry that draft commits.

use super::create::end;
use super::handle::{Geometry, Handle, LineEnd, handles};
use super::tool::{HIT_MARGIN_PX, offset};
use super::{Document, snapped};
use crate::board::{ArrowEnd, COORD_MAX, Element, Kind, POINT_MAX, Point, Size};

/// The element whose handles show: the only one selected, on a writable board.
pub(crate) fn target(doc: &Document) -> Option<&Element> {
    let mut ids = doc.selection().iter();
    match (ids.next(), ids.next()) {
        (Some(id), None) if !doc.is_read_only() => doc.board().get(id),
        _ => None,
    }
}

/// The handle of `e` a press at `at` grabs at `zoom`: within the hit margin of its centre on
/// both axes, the nearest centre winning, so a short line's overlapping ends stay apart.
pub(crate) fn hit(e: &Element, at: (f64, f64), zoom: f64) -> Option<Handle> {
    let reach = HIT_MARGIN_PX / zoom;
    let mut best: Option<(Handle, f64)> = None;
    for (h, (x, y)) in handles(e, zoom) {
        let (dx, dy) = (at.0 - x, at.1 - y);
        if dx.abs() > reach || dy.abs() > reach {
            continue;
        }
        let d = dx.hypot(dy);
        // Strictly nearer only, so a tie keeps the handle declared first.
        if best.is_none_or(|(_, b)| d < b) {
            best = Some((h, d));
        }
    }
    best.map(|(h, _)| h)
}

/// `base` with `handle` dragged from `start` to `at`, derived afresh from `base` so the draft
/// never drifts; None when the handle does not suit the element.
pub(crate) fn resized(
    base: &Element,
    handle: Handle,
    start: (f64, f64),
    at: (f64, f64),
    shift: bool,
) -> Option<Element> {
    let mut draft = base.clone();
    match &mut draft.kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => {
            let (west, east, north, south) = sides(handle)?;
            let (dx, dy) = offset(start, at);
            let x = Axis::new(b.at.x, b.size.w, west, east, dx);
            let y = Axis::new(b.at.y, b.size.h, north, south, dy);
            let ((ax, w), (ay, h)) = if shift {
                ratio(&x, &y)
            } else {
                (x.free(), y.free())
            };
            b.at = Point::new(ax, ay);
            b.size = Size::new(w, h);
        }
        Kind::Line(p) => {
            // Work in tenths relative to the origin; the snap pivots on the neighbouring vertex.
            let which = line_end(handle)?;
            let i = slot(which, p.points.len())?;
            let neighbour = match which {
                LineEnd::Start => p.points.get(1),
                LineEnd::End => i.checked_sub(1).and_then(|j| p.points.get(j)),
            }
            .map(|q| (f64::from(q.x), f64::from(q.y)));
            let base_point = *p.points.get(i)?;
            let tenths = |from: f64, to: f64| ((to - from) * 10.0).round();
            let moved = (
                f64::from(base_point.x) + tenths(start.0, at.0),
                f64::from(base_point.y) + tenths(start.1, at.1),
            );
            let moved = match neighbour {
                Some(n) if shift && n != moved => end(base, n, moved, true),
                Some(_) | None => moved,
            };
            let max = f64::from(POINT_MAX);
            let clamp = |v: f64| v.round().clamp(-max, max) as i32;
            *p.points.get_mut(i)? = Point::new(clamp(moved.0), clamp(moved.1));
        }
        Kind::Arrow(a) => {
            let (own, other) = match line_end(handle)? {
                LineEnd::Start => (&mut a.from, &a.to),
                LineEnd::End => (&mut a.to, &a.from),
            };
            let ArrowEnd::Free(p) = own else {
                return None;
            };
            let (dx, dy) = offset(start, at);
            let moved = (
                f64::from(p.x) + f64::from(dx),
                f64::from(p.y) + f64::from(dy),
            );
            // Shift snaps only about a free other end; a bound one has no fixed point here.
            let moved = match other {
                ArrowEnd::Free(o) if shift => {
                    let o = (f64::from(o.x), f64::from(o.y));
                    if o == moved {
                        moved
                    } else {
                        end(base, o, moved, true)
                    }
                }
                ArrowEnd::Free(_) | ArrowEnd::Bound { .. } => moved,
            };
            *p = snapped(moved);
        }
        Kind::Text(_) | Kind::Freedraw(_) => return None,
    }
    Some(draft)
}

/// The geometry `draft` commits for `handle`, or None when it has none to write.
pub(crate) fn geometry_of(draft: &Element, handle: Handle) -> Option<Geometry> {
    match &draft.kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => Some(Geometry::Box {
            at: b.at,
            size: b.size,
        }),
        Kind::Line(p) => {
            let end = line_end(handle)?;
            let q = p.points.get(slot(end, p.points.len())?)?;
            // World tenths of the end: the origin in tenths plus the point.
            let world = |o: i32, v: i32| o.checked_mul(10)?.checked_add(v);
            let to = Point::new(world(p.at.x, q.x)?, world(p.at.y, q.y)?);
            Some(Geometry::End { end, to })
        }
        Kind::Arrow(a) => {
            let end = line_end(handle)?;
            let point = match end {
                LineEnd::Start => &a.from,
                LineEnd::End => &a.to,
            };
            match point {
                ArrowEnd::Free(q) => Some(Geometry::End {
                    end,
                    to: Point::new(q.x.checked_mul(10)?, q.y.checked_mul(10)?),
                }),
                ArrowEnd::Bound { .. } => None,
            }
        }
        Kind::Text(_) | Kind::Freedraw(_) => None,
    }
}

/// The line end a handle grabs; None for a box handle.
fn line_end(h: Handle) -> Option<LineEnd> {
    match h {
        Handle::Start => Some(LineEnd::Start),
        Handle::End => Some(LineEnd::End),
        Handle::Nw
        | Handle::N
        | Handle::Ne
        | Handle::E
        | Handle::Se
        | Handle::S
        | Handle::Sw
        | Handle::W => None,
    }
}

/// The index of `end` among `len` points; None for a line with no points.
fn slot(end: LineEnd, len: usize) -> Option<usize> {
    match end {
        LineEnd::Start => (len > 0).then_some(0),
        LineEnd::End => len.checked_sub(1),
    }
}

/// One axis of a box under a handle, in i64 so no edge overflows before the final clamp.
struct Axis {
    /// The normalised base edges.
    lo: i64,
    hi: i64,
    /// The base length, at least one so a zero side still scales.
    len: i64,
    /// The edge the handle moves (`Some(true)` for the high one) and the pointer's travel.
    moves: Option<bool>,
    delta: i64,
}

impl Axis {
    fn new(at: i32, len: i32, low: bool, high: bool, delta: i32) -> Self {
        let (a, b) = (i64::from(at), i64::from(at) + i64::from(len));
        let (lo, hi) = (a.min(b), a.max(b));
        let moves = match (low, high) {
            (true, false) => Some(false),
            (false, true) => Some(true),
            (true, true) | (false, false) => None,
        };
        let delta = i64::from(delta);
        Self {
            lo,
            hi,
            len: (hi - lo).max(1),
            moves,
            delta,
        }
    }

    /// The edge that stays, and +1 when the moved edge grows outward to the high side.
    fn fixed(&self, high: bool) -> (i64, i64) {
        if high { (self.lo, 1) } else { (self.hi, -1) }
    }

    /// The signed scale: the span from the fixed edge to the moved one over the base length,
    /// negative once the moved edge has crossed the fixed one.
    fn scale(&self) -> Option<f64> {
        let high = self.moves?;
        let (fixed, out) = self.fixed(high);
        let moved = if high { self.hi } else { self.lo } + self.delta;
        Some(((moved - fixed) * out) as f64 / self.len as f64)
    }

    /// The axis with its edge moved freely: clamp the edge to the range, then shorten a side
    /// longer than the range from the moved edge.
    fn free(&self) -> (i32, i32) {
        let Some(high) = self.moves else {
            return finish(self.lo, self.hi);
        };
        let (fixed, _) = self.fixed(high);
        let mut moved = (if high { self.hi } else { self.lo } + self.delta).clamp(-MAX, MAX);
        if (moved - fixed).abs() > MAX {
            moved = fixed + (moved - fixed).signum() * MAX;
        }
        finish(fixed.min(moved), fixed.max(moved))
    }

    /// The largest scale this axis takes before an edge or its side leaves the range, when it
    /// grows in direction `dir` from its fixed edge, or about its centre when it has none.
    fn limit(&self, dir: i64) -> f64 {
        let reach = match self.moves {
            Some(high) => {
                let (fixed, out) = self.fixed(high);
                MAX - out * dir * fixed
            }
            None => {
                let twice_centre = self.lo + self.hi;
                (2 * MAX + twice_centre).min(2 * MAX - twice_centre)
            }
        };
        (reach.min(MAX) as f64 / self.len as f64).max(0.0)
    }

    /// The axis at scale `s` (at least zero) growing in direction `dir`: from the fixed edge
    /// when it moves, else about its base centre with the new length rounded once.
    fn scaled(&self, s: f64, dir: i64) -> (i32, i32) {
        let span = (s * self.len as f64).round() as i64;
        match self.moves {
            Some(high) => {
                let (fixed, out) = self.fixed(high);
                let moved = fixed + out * dir * span;
                finish(fixed.min(moved), fixed.max(moved))
            }
            None => {
                let span = span.max(1);
                let lo = self.lo + (self.hi - self.lo - span).div_euclid(2);
                finish(lo, lo + span)
            }
        }
    }
}

/// `COORD_MAX` widened for edge arithmetic.
const MAX: i64 = COORD_MAX as i64;

/// The two axes with Shift held: one scale for both, the larger for a corner, lowered to the
/// most constrained side so the ratio holds at the range limit. Each axis keeps its sign.
fn ratio(x: &Axis, y: &Axis) -> ((i32, i32), (i32, i32)) {
    let (sx, sy) = (x.scale(), y.scale());
    let dir = |s: Option<f64>| if s.is_some_and(|v| v < 0.0) { -1 } else { 1 };
    let (gx, gy) = (dir(sx), dir(sy));
    let wanted = sx.map_or(0.0, f64::abs).max(sy.map_or(0.0, f64::abs));
    let s = wanted.min(x.limit(gx)).min(y.limit(gy));
    (x.scaled(s, gx), y.scaled(s, gy))
}

/// The `(at, size)` of edges `lo..hi`, clamped to the range as a guard against rounding at
/// the limit, with a side of at least one.
fn finish(lo: i64, hi: i64) -> (i32, i32) {
    let lo = lo.clamp(-MAX, MAX);
    let hi = hi.clamp(lo, lo + MAX);
    let side = (hi - lo).max(1);
    (to_i32(lo), to_i32(side))
}

/// An edge already clamped to the range, as the board's i32.
fn to_i32(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
}

/// Which box edges a handle moves, as (west, east, north, south); None for a line end.
fn sides(h: Handle) -> Option<(bool, bool, bool, bool)> {
    match h {
        Handle::Nw => Some((true, false, true, false)),
        Handle::N => Some((false, false, true, false)),
        Handle::Ne => Some((false, true, true, false)),
        Handle::E => Some((false, true, false, false)),
        Handle::Se => Some((false, true, false, true)),
        Handle::S => Some((false, false, false, true)),
        Handle::Sw => Some((true, false, false, true)),
        Handle::W => Some((true, false, false, false)),
        Handle::Start | Handle::End => None,
    }
}
