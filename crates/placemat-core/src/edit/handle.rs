//! Resize handles: where a selected element's grips sit, the geometry a resize writes into
//! an element, and the rule for writing it.

use super::tool::HIT_MARGIN_PX;
use crate::board::{Anchor, ArrowEnd, Board, Element, ElementId, End, Kind, Point, Size};
use crate::scene::{TextMeasure, resolve};

/// How far a selection outline sits outside its element's box, in screen pixels.
pub const OUTLINE_GAP_PX: f64 = 4.0;
/// The shortest side, in screen pixels, that still shows its edge handles.
pub const EDGE_HANDLE_MIN_PX: f64 = 24.0;

/// A grip on a selected element: a box corner or edge midpoint, or a line or arrow end.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Handle {
    /// The top-left corner.
    Nw,
    /// The top edge's midpoint.
    N,
    /// The top-right corner.
    Ne,
    /// The right edge's midpoint.
    E,
    /// The bottom-right corner.
    Se,
    /// The bottom edge's midpoint.
    S,
    /// The bottom-left corner.
    Sw,
    /// The left edge's midpoint.
    W,
    /// A line's first point, or an arrow's `from`.
    Start,
    /// A line's last point, or an arrow's `to`.
    End,
}

/// World-space handle centres of `element` at `zoom`, in declaration order. A box's sit on
/// its outline, the normalised box grown by [`OUTLINE_GAP_PX`] screen pixels, and an edge
/// handle is left out when its side is under [`EDGE_HANDLE_MIN_PX`] on screen. Lines get
/// both ends, and text and freehand none. Arrows get both ends too: a free one at its point,
/// a bound one where it resolves against `board`, measuring text targets with `measure`.
pub fn handles(
    element: &Element,
    board: &Board,
    measure: &dyn TextMeasure,
    zoom: f64,
) -> Vec<(Handle, (f64, f64))> {
    match &element.kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => box_handles(b.at, b.size, zoom),
        Kind::Line(p) => {
            // Points are tenths relative to the origin; dividing in f64 keeps them exact.
            let world = |q: &Point| {
                let x = f64::from(p.at.x) + f64::from(q.x) / 10.0;
                (x, f64::from(p.at.y) + f64::from(q.y) / 10.0)
            };
            match (p.points.first(), p.points.last()) {
                (Some(a), Some(b)) => vec![(Handle::Start, world(a)), (Handle::End, world(b))],
                _ => Vec::new(),
            }
        }
        Kind::Arrow(a) => vec![
            (Handle::Start, resolve(&a.from, board, measure)),
            (Handle::End, resolve(&a.to, board, measure)),
        ],
        Kind::Text(_) | Kind::Freedraw(_) => Vec::new(),
    }
}

/// The eight grips of the box at `at` with extent `size`, normalised first because a loaded
/// size may be zero or negative.
fn box_handles(at: Point, size: Size, zoom: f64) -> Vec<(Handle, (f64, f64))> {
    let (x0, x1) = span(at.x, size.w);
    let (y0, y1) = span(at.y, size.h);
    let g = OUTLINE_GAP_PX / zoom;
    let (l, r, t, b) = (x0 - g, x1 + g, y0 - g, y1 + g);
    let (cx, cy) = ((l + r) / 2.0, (t + b) / 2.0);
    let wide = (x1 - x0) * zoom >= EDGE_HANDLE_MIN_PX;
    let tall = (y1 - y0) * zoom >= EDGE_HANDLE_MIN_PX;
    [
        (Handle::Nw, (l, t), true),
        (Handle::N, (cx, t), wide),
        (Handle::Ne, (r, t), true),
        (Handle::E, (r, cy), tall),
        (Handle::Se, (r, b), true),
        (Handle::S, (cx, b), wide),
        (Handle::Sw, (l, b), true),
        (Handle::W, (l, cy), tall),
    ]
    .into_iter()
    .filter_map(|(h, c, shown)| shown.then_some((h, c)))
    .collect()
}

/// The handle of `element` a press at world point `at` grabs at `zoom`: one whose centre lies
/// within [`HIT_MARGIN_PX`] screen pixels on both axes, the nearest centre winning so a short
/// line's overlapping ends stay apart, and a tie keeping the handle declared first. Bound
/// arrow ends are placed as [`handles`] places them.
pub fn handle_at(
    element: &Element,
    board: &Board,
    measure: &dyn TextMeasure,
    at: (f64, f64),
    zoom: f64,
) -> Option<Handle> {
    let reach = HIT_MARGIN_PX / zoom;
    let mut best: Option<(Handle, f64)> = None;
    for (h, (x, y)) in handles(element, board, measure, zoom) {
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

/// The low and high world edges of a side starting at `at` with signed length `len`.
fn span(at: i32, len: i32) -> (f64, f64) {
    let (a, b) = (f64::from(at), f64::from(at) + f64::from(len));
    (a.min(b), a.max(b))
}

/// Which end of a line or arrow.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineEnd {
    /// The first point of a line, or an arrow's `from`.
    Start,
    /// The last point of a line, or an arrow's `to`.
    End,
}

/// The new geometry of one element, as [`super::Edit::Resize`] writes it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Geometry {
    /// A rect, ellipse or diamond's box, in whole world units.
    Box {
        /// The box's corner.
        at: Point,
        /// The box's extent.
        size: Size,
    },
    /// One end of a line or arrow; a bound arrow end is freed there.
    End {
        /// Which end moves.
        end: LineEnd,
        /// The end's world position in tenths of a unit.
        to: Point,
    },
    /// Binds one arrow end to `target` at `anchor`.
    Bind {
        /// Which end binds.
        end: LineEnd,
        /// The element the end follows.
        target: ElementId,
        /// Where on the target's box the end sits, in ten-thousandths.
        anchor: Anchor,
    },
}

/// `e` with `g` written into it, or None when `g` does not fit `e`. Everything but the
/// geometry is copied untouched.
pub(crate) fn reshaped(e: &Element, g: &Geometry) -> Option<Element> {
    let mut copy = e.clone();
    match (&mut copy.kind, g) {
        (Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b), Geometry::Box { at, size }) => {
            b.at = *at;
            b.size = *size;
        }
        (Kind::Line(p), Geometry::End { end, to }) => {
            // Points are tenths relative to the origin; saturating keeps an out-of-range end
            // out of range, so the board's range check refuses it.
            let rel = |v: i32, o: i32| {
                let t = i64::from(v) - i64::from(o) * 10;
                i32::try_from(t).unwrap_or(if t < 0 { i32::MIN } else { i32::MAX })
            };
            let point = Point::new(rel(to.x, p.at.x), rel(to.y, p.at.y));
            let slot = match end {
                LineEnd::Start => p.points.first_mut(),
                LineEnd::End => p.points.last_mut(),
            }?;
            *slot = point;
        }
        (Kind::Arrow(a), Geometry::End { end, to }) => {
            let slot = match end {
                LineEnd::Start => &mut a.from,
                LineEnd::End => &mut a.to,
            };
            *slot = ArrowEnd::Free(Point::new(unit(to.x), unit(to.y)));
        }
        (
            Kind::Arrow(a),
            Geometry::Bind {
                end,
                target,
                anchor,
            },
        ) => {
            let slot = match end {
                LineEnd::Start => &mut a.from,
                LineEnd::End => &mut a.to,
            };
            *slot = ArrowEnd::Bound {
                target: target.clone(),
                anchor: *anchor,
            };
        }
        (
            Kind::Rect(_) | Kind::Ellipse(_) | Kind::Diamond(_),
            Geometry::End { .. } | Geometry::Bind { .. },
        )
        | (Kind::Line(_), Geometry::Box { .. } | Geometry::Bind { .. })
        | (Kind::Arrow(_), Geometry::Box { .. })
        | (Kind::Text(_) | Kind::Freedraw(_), _) => {
            return None;
        }
    }
    // An end placed or bound by hand is fixed there, so a newer build's qualifiers on it go.
    if let (Kind::Arrow(old), Kind::Arrow(new)) = (&e.kind, &copy.kind) {
        let (from, to) = (old.from != new.from, old.to != new.to);
        if from {
            copy.clear_end_entries(End::From);
        }
        if to {
            copy.clear_end_entries(End::To);
        }
    }
    Some(copy)
}

/// Tenths rounded to the nearest whole unit, unclamped so the board's range check still sees
/// an end past the coordinate range.
fn unit(tenths: i32) -> i32 {
    (f64::from(tenths) / 10.0).round() as i32
}
