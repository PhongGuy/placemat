//! The geometry a resize writes into an element, and the rule for writing it.

use crate::board::{ArrowEnd, Element, Kind, Point, Size};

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
    /// One end of a line or of an arrow whose end is free.
    End {
        /// Which end moves.
        end: LineEnd,
        /// The end's world position in tenths of a unit.
        to: Point,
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
            match slot {
                ArrowEnd::Free(p) => *p = Point::new(unit(to.x), unit(to.y)),
                ArrowEnd::Bound { .. } => return None,
            }
        }
        (Kind::Rect(_) | Kind::Ellipse(_) | Kind::Diamond(_), Geometry::End { .. })
        | (Kind::Line(_) | Kind::Arrow(_), Geometry::Box { .. })
        | (Kind::Text(_) | Kind::Freedraw(_), Geometry::Box { .. } | Geometry::End { .. }) => {
            return None;
        }
    }
    Some(copy)
}

/// Tenths rounded to the nearest whole unit, unclamped so the board's range check still sees
/// an end past the coordinate range.
fn unit(tenths: i32) -> i32 {
    (f64::from(tenths) / 10.0).round() as i32
}
