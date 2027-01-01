//! How each op set paints, decided once so the screen and the export agree: its stored colour,
//! whether it fills or strokes, and the width floors that keep a stroke visible at any zoom.

use crate::board::{Colour, Dash, Fill, Kind, Stroke};

use super::{INK_SIZE_FACTOR, SetKind};

/// The width thin ink paints at: its spine stroked this many logical px wide.
pub const HAIRLINE_PX: f32 = 1.0;

/// The narrowest stroke, in logical px as stroked, whose caps paint round; narrower strokes keep
/// butt caps.
pub const ROUND_CAP_MIN_PX: f32 = 3.0;

/// Whether a stroke `width_px` logical px wide paints round caps; false for NaN.
pub fn round_caps(width_px: f32) -> bool {
    width_px >= ROUND_CAP_MIN_PX
}

/// A stroke `width_tenths` tenths of a world unit wide, in canvas pixels at `zoom`; never under 1.
pub fn stroke_px(width_tenths: u16, zoom: f64) -> f32 {
    (f64::from(width_tenths) / 10.0 * zoom).max(1.0) as f32
}

/// How much wider, in tenths of a world unit, a dashed or dotted stroke draws than it is stored.
pub(crate) const DASH_WIDEN_TENTHS: u16 = 5;

/// The width `stroke`'s outline draws at, in tenths of a world unit: a dashed or dotted stroke
/// draws in one rough pass, so it widens by [`DASH_WIDEN_TENTHS`] to weigh as much as a solid one.
pub(crate) fn drawn_tenths(stroke: &Stroke) -> u16 {
    match stroke.dash {
        Dash::Solid => stroke.width,
        Dash::Dashed | Dash::Dotted => stroke.width.saturating_add(DASH_WIDEN_TENTHS),
    }
}

/// A sketch (hachure) line, half the stroke width as roughr draws it; never under 0.5 px.
pub fn sketch_px(width_tenths: u16, zoom: f64) -> f32 {
    (f64::from(width_tenths) / 20.0 * zoom).max(0.5) as f32
}

/// Whether ink `width_tenths` wide, as the core sizes it, is under 1 logical px across at
/// `zoom`, where a fill would fade and its spine stroke paints instead.
pub fn ink_thin(width_tenths: u16, zoom: f64) -> bool {
    (f64::from(width_tenths) / 10.0).max(0.1) * f64::from(INK_SIZE_FACTOR) * zoom < 1.0
}

/// A box's fill; every other kind has none.
pub fn fill_of(kind: &Kind) -> Fill {
    match kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => b.fill,
        Kind::Line(_) | Kind::Arrow(_) | Kind::Text(_) | Kind::Freedraw(_) => Fill::None,
    }
}

/// Whether a set fills its region or strokes its path.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    /// Filled by the even-odd rule, or nonzero when `nonzero`.
    Fill {
        /// Fill by the nonzero winding rule rather than even-odd.
        nonzero: bool,
    },
    /// Stroked `width` px wide with bevel joins; round caps from [`ROUND_CAP_MIN_PX`] up on screen,
    /// always in the export; `dashed` when the element's dash applies.
    Stroke {
        /// The stroke width in logical px, already floored.
        width: f32,
        /// Whether the element's dash style applies.
        dashed: bool,
    },
}

/// Everything about how one set paints at a zoom.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SetStyle {
    /// The stored colour; the app maps it through `Colour::shown`.
    pub colour: Colour,
    /// Fill or stroke, and how.
    pub paint: Paint,
    /// Thin ink: paint the geometry's spine instead of the set's own ops.
    pub spine: bool,
}

/// How a set paints at `zoom`, with whether thin ink paints its spine; needs no fill. Outlines
/// take the drawn width, half a unit wider when dashed; the sketch keeps half the stored width.
pub fn set_paint(kind: SetKind, stroke: &Stroke, zoom: f64) -> (Paint, bool) {
    let line = |width, dashed| Paint::Stroke { width, dashed };
    let outline = stroke_px(drawn_tenths(stroke), zoom);
    match kind {
        // A rough ellipse's fill is two loops, one over the other: even-odd would leave it empty.
        SetKind::Fill => (Paint::Fill { nonzero: true }, false),
        SetKind::Solid => (Paint::Fill { nonzero: false }, false),
        SetKind::Ink if ink_thin(stroke.width, zoom) => (line(HAIRLINE_PX, false), true),
        // Ink is one self-crossing outline, so a loop in the stroke stays solid only by winding.
        SetKind::Ink => (Paint::Fill { nonzero: true }, false),
        SetKind::Sketch => (line(sketch_px(stroke.width, zoom), false), false),
        SetKind::Undashed => (line(outline, false), false),
        SetKind::Stroke => (line(outline, true), false),
    }
}

/// The stored colour a set paints in; None for a fill or sketch set on an unfilled box.
pub fn set_colour(kind: SetKind, stroke: &Stroke, fill: Fill) -> Option<Colour> {
    match kind {
        SetKind::Fill | SetKind::Sketch => match fill {
            Fill::Colour { colour, .. } => Some(colour),
            Fill::None => None,
        },
        SetKind::Stroke | SetKind::Undashed | SetKind::Solid | SetKind::Ink => Some(stroke.colour),
    }
}

/// Both together; None exactly when `set_colour` is None.
pub fn set_style(kind: SetKind, stroke: &Stroke, fill: Fill, zoom: f64) -> Option<SetStyle> {
    let colour = set_colour(kind, stroke, fill)?;
    let (paint, spine) = set_paint(kind, stroke, zoom);
    Some(SetStyle {
        colour,
        paint,
        spine,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_round_from_the_threshold_up() {
        assert!(
            !round_caps(ROUND_CAP_MIN_PX - 0.01),
            "just under keeps butt caps"
        );
        assert!(round_caps(ROUND_CAP_MIN_PX), "the threshold rounds");
        assert!(round_caps(600.0), "a wide stroke rounds");
        assert!(!round_caps(HAIRLINE_PX), "a hairline keeps butt caps");
        assert!(!round_caps(f32::NAN), "NaN keeps butt caps");
    }
}
