//! One box's fill lines apart from its outline: the key they are generated from, and the build.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::coord::{Coord, Precision, local_extent};
use super::{Shape, Style, diamond, fill_set, finite, line_fill, options, outlined};
use crate::board::{Dash, Element, FillStyle, Seed};
use crate::scene::OpSet;

/// Everything a line-filled box's fill lines are generated from, so equal keys build equal
/// lines. Its place and colours are not in it: a move or a recolour keeps the key.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FillKey {
    shape: Shape,
    w: u32,
    h: u32,
    fill: FillStyle,
    /// The stroke width in tenths.
    width: u16,
    /// The stored roughness in tenths.
    roughness: u16,
    dash: Dash,
    seed: Seed,
}

impl FillKey {
    /// The key of the fill lines a full build of `e` draws; None when it draws none.
    pub(crate) fn of(e: &Element) -> Option<FillKey> {
        let (shape, b, fill) = line_fill(e)?;
        Some(FillKey {
            shape,
            w: b.size.w.unsigned_abs(),
            h: b.size.h.unsigned_abs(),
            fill,
            width: e.stroke.width,
            roughness: e.stroke.roughness,
            dash: e.stroke.dash,
            seed: e.seed,
        })
    }

    /// The fill lines, bit for bit the [`SetKind::Sketch`](crate::scene::SetKind::Sketch) set a
    /// full build of the element puts first. None when generation panics or gives a value that
    /// is not finite.
    #[must_use]
    pub fn build(&self) -> Option<OpSet> {
        let (w, h) = (f64::from(self.w), f64::from(self.h));
        let style = Style::stored(self.seed, self.width, self.roughness, self.dash);
        let style = style.sized(w, h, false);
        guarded_set(
            || match Precision::of(local_extent([(w, h)], f64::from(style.width))) {
                Precision::Single => self.lines(w as f32, h as f32, &style),
                Precision::Double => self.lines(w, h, &style),
            },
        )
    }

    /// The fill lines of the `w` x `h` box generated in `F`. The outline is drawn first and
    /// dropped, because the fill carries on from its random stream.
    fn lines<F: Coord>(&self, w: F, h: F, style: &Style) -> OpSet {
        let extent: f64 = w.max(h).into();
        let mut o = options(style, Some(self.fill), extent as f32);
        let (_, polygon) = outlined(self.shape, w, h, &diamond(w, h), &mut o);
        fill_set(w, h, &polygon, &mut o)
    }
}

/// `generate` under `catch_unwind`; None for a panic or a set with a value that is not finite.
pub(crate) fn guarded_set(generate: impl FnOnce() -> OpSet) -> Option<OpSet> {
    let set = catch_unwind(AssertUnwindSafe(generate)).ok()?;
    finite(&set).then_some(set)
}
