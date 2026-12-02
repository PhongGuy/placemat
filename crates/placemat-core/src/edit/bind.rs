//! Choosing the shape an arrow end binds to.

use super::Document;
use crate::board::{Anchor, ElementId};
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
