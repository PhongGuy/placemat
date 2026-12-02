//! Choosing the shape an arrow end binds to.

use super::Document;
use crate::board::{Anchor, ArrowEnd, Element, ElementId, Kind};
use crate::scene::anchor::snap;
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

/// Whether every bound end of `e` may bind where it points: the target is found by `find`,
/// is a rect, ellipse, diamond or text, is not `e` itself, and is not the other end's target.
/// Anything but an arrow passes.
pub(super) fn bindable<'a>(e: &Element, find: impl Fn(&ElementId) -> Option<&'a Element>) -> bool {
    let Kind::Arrow(a) = &e.kind else {
        return true;
    };
    let target = |end: &ArrowEnd| match end {
        ArrowEnd::Bound { target, .. } => Some(target.clone()),
        ArrowEnd::Free(_) => None,
    };
    let (from, to) = (target(&a.from), target(&a.to));
    if from.is_some() && from == to {
        return false;
    }
    [from, to].into_iter().flatten().all(|t| {
        t != e.id
            && find(&t).is_some_and(|el| {
                matches!(
                    el.kind,
                    Kind::Rect(_) | Kind::Ellipse(_) | Kind::Diamond(_) | Kind::Text(_)
                )
            })
    })
}
