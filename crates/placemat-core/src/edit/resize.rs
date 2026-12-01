//! The resize gesture's maths: which handle a press grabs, the draft a drag makes from the
//! element as it was, and the geometry that draft commits.

use super::Document;
use super::handle::{Geometry, Handle, handles};
use super::tool::{HIT_MARGIN_PX, offset};
use crate::board::{Element, Kind, Point, Size};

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
    _shift: bool,
) -> Option<Element> {
    let mut draft = base.clone();
    match &mut draft.kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => {
            // Move the grabbed edges of the normalised box, then normalise again as creation
            // does, so a drag past the opposite edge flips and every side keeps one unit.
            let (mut l, mut r) = edges(b.at.x, b.size.w);
            let (mut t, mut bt) = edges(b.at.y, b.size.h);
            let (dx, dy) = offset(start, at);
            let (west, east, north, south) = sides(handle)?;
            if west {
                l = l.saturating_add(dx);
            }
            if east {
                r = r.saturating_add(dx);
            }
            if north {
                t = t.saturating_add(dy);
            }
            if south {
                bt = bt.saturating_add(dy);
            }
            b.at = Point::new(l.min(r), t.min(bt));
            b.size = Size::new(
                r.saturating_sub(l).saturating_abs().max(1),
                bt.saturating_sub(t).saturating_abs().max(1),
            );
        }
        Kind::Line(_) | Kind::Arrow(_) | Kind::Text(_) | Kind::Freedraw(_) => return None,
    }
    Some(draft)
}

/// The geometry `draft` commits for `handle`, or None when it has none to write.
pub(crate) fn geometry_of(draft: &Element, _handle: Handle) -> Option<Geometry> {
    match &draft.kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => Some(Geometry::Box {
            at: b.at,
            size: b.size,
        }),
        Kind::Line(_) | Kind::Arrow(_) | Kind::Text(_) | Kind::Freedraw(_) => None,
    }
}

/// The low and high edges of a side starting at `at` with signed length `len`.
fn edges(at: i32, len: i32) -> (i32, i32) {
    let end = at.saturating_add(len);
    (at.min(end), at.max(end))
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
