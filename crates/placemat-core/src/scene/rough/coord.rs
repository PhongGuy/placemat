//! The float type rough generation runs in: f32 for today's shapes, f64 for far ones.

use std::fmt::{Debug, Display};
use std::ops::MulAssign;

use roughr::{Float, FromPrimitive, Trig};

/// A float roughr can generate over. `MulAssign` and `Display` are what roughr's generator
/// asks of its coordinates beyond `Float`, `Trig` and `FromPrimitive`.
pub(crate) trait Coord:
    Float + Trig + FromPrimitive + MulAssign + Display + Debug + Into<f64> + 'static
{
    /// `v` in this type: rounded to nearest for f32, unchanged for f64.
    fn of(v: f64) -> Self;
}

impl Coord for f32 {
    fn of(v: f64) -> Self {
        v as f32
    }
}

impl Coord for f64 {
    fn of(v: f64) -> Self {
        v
    }
}

/// The largest local extent generated in f32; above it, f32's spacing grows past what a
/// zoomed-in vertex can hide, so generation runs in f64.
pub(crate) const PRECISE_EXTENT: f64 = 65_536.0;

/// The largest absolute coordinate among `points` plus `stroke_width`.
pub(crate) fn local_extent(points: impl IntoIterator<Item = (f64, f64)>, stroke_width: f64) -> f64 {
    let reach = points
        .into_iter()
        .fold(0.0_f64, |m, (x, y)| m.max(x.abs()).max(y.abs()));
    reach + stroke_width
}

/// The float type one element's ops are generated in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Precision {
    /// f32, as every shape within [`PRECISE_EXTENT`] has always been drawn.
    Single,
    /// f64, for a shape reaching past [`PRECISE_EXTENT`].
    Double,
}

impl Precision {
    /// Single iff `extent` is at most [`PRECISE_EXTENT`].
    pub(crate) fn of(extent: f64) -> Self {
        if extent <= PRECISE_EXTENT {
            Self::Single
        } else {
            Self::Double
        }
    }

    /// `v` as this precision holds it: rounded through f32 for Single, unchanged for Double.
    pub(crate) fn round(self, v: f64) -> f64 {
        match self {
            Self::Single => f64::from(v as f32),
            Self::Double => v,
        }
    }
}
