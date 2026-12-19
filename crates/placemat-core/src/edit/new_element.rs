//! Building blocks for a new element: the one step that gives it its id, seed and paint key,
//! and the size of a box that holds its label.

use std::f64::consts::SQRT_2;

use super::DEFAULT_BOX_SIDE;
use crate::board::{Board, COORD_MAX, Element, Kind, LABEL_FONT, LimitReached, Rng, Size, Stroke};
use crate::scene::{TextMeasure, label_size};
use crate::text::normalise_newlines;

/// World units kept clear on each side of a fitted box's label: half the label font size.
pub const LABEL_FIT_PAD: i32 = LABEL_FONT.size as i32 / 20;

/// The outline of a box element.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxShape {
    /// A rectangle.
    Rect,
    /// An ellipse.
    Ellipse,
    /// A diamond.
    Diamond,
}

/// The size of a `shape` box that holds `label`. A blank label gives the default square.
pub fn fit_label(shape: BoxShape, label: &str, m: &dyn TextMeasure) -> Size {
    let label = normalise_newlines(label);
    if label.trim().is_empty() {
        return Size::new(DEFAULT_BOX_SIDE, DEFAULT_BOX_SIDE);
    }
    // Excalidraw's container rule for bound text: the padded block as it is in a rectangle,
    // times sqrt(2) in an ellipse and 2 in a diamond, which keeps its corners inside both.
    let factor = match shape {
        BoxShape::Rect => 1.0,
        BoxShape::Ellipse => SQRT_2,
        BoxShape::Diamond => 2.0,
    };
    // Both steps are clamped into the coordinate range before the cast, so a wild measurement
    // cannot wrap.
    let top = f64::from(COORD_MAX);
    let side = |block: f32, least: i32| {
        let padded = f64::from(block).ceil().clamp(0.0, top) + f64::from(2 * LABEL_FIT_PAD);
        ((padded * factor).ceil().clamp(1.0, top) as i32).max(least)
    };
    let (w, h) = label_size(&label, m);
    Size::new(side(w, DEFAULT_BOX_SIDE), side(h, 1))
}

/// A new element of `kind` in `stroke`: the paint key is checked before `rng` moves, then the
/// id is drawn, then the seed.
pub(super) fn mint(
    board: &Board,
    rng: &mut Rng,
    kind: Kind,
    stroke: Stroke,
) -> Result<Element, LimitReached> {
    let z = board.next_z()?;
    let (id, seed) = (rng.element_id(board), rng.seed());
    let mut element = Element::new(id, seed, z, kind);
    element.stroke = stroke;
    Ok(element)
}
