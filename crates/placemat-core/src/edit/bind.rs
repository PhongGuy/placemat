//! Choosing the shape an arrow end binds to.

use super::Document;
use crate::board::{Anchor, ArrowEnd, Boxed, Element, ElementId, Kind, Point, Size};
use crate::scene::anchor::{facing, snap};
use crate::scene::{Rect, TextMeasure};

/// How near, in screen pixels, an outline must be for an arrow end to bind to it.
pub const BIND_DISTANCE_PX: f64 = 15.0;

/// The topmost rect, ellipse, diamond or text not in `skip` whose `snap` distance (world
/// units) is within BIND_DISTANCE_PX / zoom, with the anchor `at` snaps to.
pub fn bind_target(
    doc: &Document,
    at: (f64, f64),
    zoom: f64,
    skip: &[ElementId],
    measure: &dyn TextMeasure,
) -> Option<(ElementId, Anchor)> {
    // The scene culls to shapes whose bounds touch the reach square, in paint order, so the
    // last one that snaps within reach is the topmost.
    let reach = BIND_DISTANCE_PX / zoom;
    let near = Rect::new(at.0 - reach, at.1 - reach, at.0 + reach, at.1 + reach);
    doc.scene()
        .visible(near)
        .filter(|v| !skip.contains(v.id))
        .filter_map(|v| {
            let s = snap(&doc.board().get(v.id)?.kind, at, measure)?;
            (s.distance <= reach).then(|| (v.id.clone(), s.anchor))
        })
        .last()
}

/// The anchors for an arrow from `from` to `to`: the midpoints of the two sides that face each
/// other, as the fractions `ArrowEnd::Bound` stores. `None` when either element cannot be bound
/// to (a line, arrow or freehand stroke) or has a zero side (an empty text included).
pub fn facing_anchors(
    from: &Element,
    to: &Element,
    m: &dyn TextMeasure,
) -> Option<(Anchor, Anchor)> {
    facing(&from.kind, &to.kind, m)
}

/// The anchor for an arrow between `target` and the free point `at`: the midpoint of the side
/// of `target` that faces `at`. `None` as in [`facing_anchors`].
pub fn facing_anchor(target: &Element, at: Point, m: &dyn TextMeasure) -> Option<Anchor> {
    // The point stands in as a unit box. The target goes first because `facing` breaks a tie
    // toward the first shape's right side.
    let point = Kind::Rect(Boxed::new(at, Size::new(1, 1)));
    facing(&target.kind, &point, m).map(|(anchor, _)| anchor)
}

/// Whether every bound end of `e` passes [`end_bindable`] against its other end. Anything
/// but an arrow passes.
pub(super) fn bindable<'a>(
    e: &Element,
    find: impl Fn(&ElementId) -> Option<&'a Element> + Copy,
) -> bool {
    let Kind::Arrow(a) = &e.kind else {
        return true;
    };
    [(&a.from, &a.to), (&a.to, &a.from)]
        .into_iter()
        .all(|(end, other)| match end {
            ArrowEnd::Bound { target, .. } => end_bindable(&e.id, target, other, find),
            ArrowEnd::Free(_) => true,
        })
}

/// Whether arrow `arrow`'s end may bind to `target`: `find` finds it as a rect, ellipse,
/// diamond or text, it is not the arrow itself, and `other` end is not bound to it.
pub(super) fn end_bindable<'a>(
    arrow: &ElementId,
    target: &ElementId,
    other: &ArrowEnd,
    find: impl Fn(&ElementId) -> Option<&'a Element>,
) -> bool {
    let shared = matches!(other, ArrowEnd::Bound { target: t, .. } if t == target);
    let kind_ok = find(target).is_some_and(|el| {
        matches!(
            el.kind,
            Kind::Rect(_) | Kind::Ellipse(_) | Kind::Diamond(_) | Kind::Text(_)
        )
    });
    target != arrow && !shared && kind_ok
}
