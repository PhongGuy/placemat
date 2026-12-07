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
