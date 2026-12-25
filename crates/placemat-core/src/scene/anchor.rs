//! Projecting a pointer onto a bindable shape's outline, as the anchor a bound arrow end keeps.

use super::TextMeasure;
use super::rough::nominal;
use crate::board::{Anchor, ArrowEnd, Element, ElementId, Kind};

/// Where a pointer lands on a shape's outline, and how far it was from it in world units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Snap {
    pub(crate) anchor: Anchor,
    pub(crate) distance: f64,
}

/// The pointer projected onto `kind`'s outline, worked in the normalised fraction frame
/// `f = (p - at) / size` of the signed box `resolve` uses: inside a rect or text box the
/// edge nearest in fractions (ties left, right, top, bottom), outside it the fractions
/// clamped to 0..=1; for an ellipse or diamond the radial point from (0.5, 0.5) in
/// fractions. `distance` is the world distance from the pointer to that unrounded outline
/// point resolved back to world units, zero when the pointer is inside. None for a line,
/// arrow or freehand, or a box or text with a zero side.
pub(crate) fn snap(kind: &Kind, at: (f64, f64), m: &dyn TextMeasure) -> Option<Snap> {
    let boxy = match kind {
        Kind::Rect(_) | Kind::Text(_) => true,
        Kind::Ellipse(_) | Kind::Diamond(_) => false,
        Kind::Line(_) | Kind::Freedraw(_) | Kind::Arrow(_) => return None,
    };
    let (x, y, w, h) = nominal(kind, m)?;
    if w == 0.0 || h == 0.0 || !(w.is_finite() && h.is_finite()) {
        return None;
    }
    let f = ((at.0 - x) / w, (at.1 - y) / h);
    let (on, inside) = if boxy {
        boxed(f)
    } else {
        radial(f, matches!(kind, Kind::Ellipse(_)))
    };
    let distance = if inside {
        0.0
    } else {
        (at.0 - (x + w * on.0)).hypot(at.1 - (y + h * on.1))
    };
    let unit = |v: f64| (v * 10_000.0).round().clamp(0.0, 10_000.0) as u16;
    Some(Snap {
        anchor: Anchor::new(unit(on.0), unit(on.1)),
        distance,
    })
}

/// A box outline point for fractions `f`: the nearest edge from inside, else `f` clamped.
fn boxed(f: (f64, f64)) -> ((f64, f64), bool) {
    let unit = 0.0..=1.0;
    if !(unit.contains(&f.0) && unit.contains(&f.1)) {
        return ((f.0.clamp(0.0, 1.0), f.1.clamp(0.0, 1.0)), false);
    }
    // Strict comparison keeps the earlier edge on a tie: left, right, top, bottom.
    let edges = [
        (f.0, (0.0, f.1)),
        (1.0 - f.0, (1.0, f.1)),
        (f.1, (f.0, 0.0)),
        (1.0 - f.1, (f.0, 1.0)),
    ];
    let mut best = (f64::INFINITY, f);
    for (d, p) in edges {
        if d < best.0 {
            best = (d, p);
        }
    }
    (best.1, true)
}

/// The ellipse or diamond outline point on the ray from the centre through fractions `f`,
/// in the frame where the outline is the unit circle or unit diamond; the centre goes right.
fn radial(f: (f64, f64), ellipse: bool) -> ((f64, f64), bool) {
    let (u, v) = (2.0 * f.0 - 1.0, 2.0 * f.1 - 1.0);
    let norm = if ellipse {
        u.hypot(v)
    } else {
        u.abs() + v.abs()
    };
    if norm == 0.0 {
        return ((1.0, 0.5), true);
    }
    let on = (0.5 + u / norm / 2.0, 0.5 + v / norm / 2.0);
    (on, norm <= 1.0)
}

/// The anchors for an arrow from `from` to `to`: the midpoints of the two sides that face each
/// other. Boxes apart on an axis face along the axis with the larger gap; touching, overlapping
/// or nested boxes face along the larger centre offset; a tie goes horizontal, `from` leaving
/// by its right. None for a line, arrow or freehand, or a box or text with a zero side.
pub(crate) fn facing(from: &Kind, to: &Kind, m: &dyn TextMeasure) -> Option<(Anchor, Anchor)> {
    let (a, b) = (Span::of(from, m)?, Span::of(to, m)?);
    let gap = (
        (b.low.0 - a.high.0).max(a.low.0 - b.high.0),
        (b.low.1 - a.high.1).max(a.low.1 - b.high.1),
    );
    let (ca, cb) = (a.centre(), b.centre());
    let horizontal = if gap.0 > 0.0 || gap.1 > 0.0 {
        gap.0 >= gap.1
    } else {
        (cb.0 - ca.0).abs() >= (cb.1 - ca.1).abs()
    };
    // `from` leaves by its far side (right or bottom) when `to` lies that way, and `to` is
    // entered by the opposite one.
    let far = if horizontal {
        ca.0 <= cb.0
    } else {
        ca.1 <= cb.1
    };
    Some((a.side(horizontal, far), b.side(horizontal, !far)))
}

/// A bindable shape's nominal box: its world extent, and the signs of its stored size, which
/// set the frame anchors are fractions of.
struct Span {
    low: (f64, f64),
    high: (f64, f64),
    positive: (bool, bool),
}

impl Span {
    /// The box of `kind`, under the guards [`snap`] applies.
    fn of(kind: &Kind, m: &dyn TextMeasure) -> Option<Self> {
        if matches!(kind, Kind::Line(_) | Kind::Freedraw(_) | Kind::Arrow(_)) {
            return None;
        }
        let (x, y, w, h) = nominal(kind, m)?;
        if w == 0.0 || h == 0.0 || !(w.is_finite() && h.is_finite()) {
            return None;
        }
        Some(Self {
            low: (x.min(x + w), y.min(y + h)),
            high: (x.max(x + w), y.max(y + h)),
            positive: (w > 0.0, h > 0.0),
        })
    }

    fn centre(&self) -> (f64, f64) {
        (
            (self.low.0 + self.high.0) / 2.0,
            (self.low.1 + self.high.1) / 2.0,
        )
    }

    /// The midpoint of a world side: left or right when `horizontal`, else top or bottom, the
    /// `far` one being right or bottom. A negative stored size mirrors the fraction.
    fn side(&self, horizontal: bool, far: bool) -> Anchor {
        let along = |positive: bool| if far == positive { 10_000 } else { 0 };
        if horizontal {
            Anchor::new(along(self.positive.0), 5_000)
        } else {
            Anchor::new(5_000, along(self.positive.1))
        }
    }
}

/// Per axis, whether writing `after` over `before` normalises a stored negative side.
pub(crate) fn flips(before: &Kind, after: &Kind) -> (bool, bool) {
    let size = |k: &Kind| match k {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => Some(b.size),
        Kind::Line(_) | Kind::Arrow(_) | Kind::Text(_) | Kind::Freedraw(_) => None,
    };
    match (size(before), size(after)) {
        (Some(b), Some(a)) => (b.w < 0 && a.w > 0, b.h < 0 && a.h > 0),
        _ => (false, false),
    }
}

/// `arrow` with every end bound to `target` mirrored (`10000 - f`) on the flipped axes.
pub(crate) fn flipped(arrow: &Element, target: &ElementId, axes: (bool, bool)) -> Element {
    let mut copy = arrow.clone();
    if let Kind::Arrow(a) = &mut copy.kind {
        for end in [&mut a.from, &mut a.to] {
            if let ArrowEnd::Bound { target: t, anchor } = end
                && t == target
            {
                let mirror = |f: u16, on: bool| if on { 10_000u16.saturating_sub(f) } else { f };
                *anchor = Anchor::new(mirror(anchor.x, axes.0), mirror(anchor.y, axes.1));
            }
        }
    }
    copy
}

#[cfg(test)]
mod tests {
    use super::snap;
    use crate::board::{
        Anchor, ArrowEnd, Board, Boxed, Element, ElementId, Kind, Path, Point, Seed, Size, Text,
        ZKey,
    };
    use crate::scene::{FixedAdvance, resolve};

    const STUB: FixedAdvance = FixedAdvance::new(0.5, 1.25);

    fn boxed(at: (i32, i32), size: (i32, i32)) -> Boxed {
        Boxed::new(Point::new(at.0, at.1), Size::new(size.0, size.1))
    }

    /// The anchor and distance `p` snaps to; the distance is compared to 1e-9.
    fn check(kind: &Kind, p: (f64, f64), anchor: (u16, u16), distance: f64) {
        let s = snap(kind, p, &STUB).unwrap();
        assert_eq!(s.anchor, Anchor::new(anchor.0, anchor.1), "{p:?}");
        assert!(
            (s.distance - distance).abs() < 1e-9,
            "{p:?}: {}",
            s.distance
        );
    }

    #[test]
    fn a_rectangle_snaps_inside_to_the_nearest_edge_and_clamps_outside() {
        let r = Kind::Rect(boxed((0, 0), (200, 100)));
        check(&r, (-10.0, 50.0), (0, 5_000), 10.0);
        check(&r, (190.0, 50.0), (10_000, 5_000), 0.0);
        check(&r, (100.0, 5.0), (5_000, 0), 0.0);
        check(&r, (-3.0, -4.0), (0, 0), 5.0);
        // The centre ties every edge; left wins.
        check(&r, (100.0, 50.0), (0, 5_000), 0.0);
    }

    #[test]
    fn a_negative_box_snaps_in_its_signed_frame() {
        let r = Kind::Rect(boxed((200, 100), (-200, -100)));
        check(&r, (-10.0, 50.0), (10_000, 5_000), 10.0);
    }

    #[test]
    fn an_ellipse_or_diamond_snaps_to_the_radial_point() {
        let e = Kind::Ellipse(boxed((0, 0), (200, 100)));
        check(&e, (300.0, 50.0), (10_000, 5_000), 100.0);
        check(&e, (100.0, -50.0), (5_000, 0), 50.0);
        check(&e, (100.0, 50.0), (10_000, 5_000), 0.0);
        let d = Kind::Diamond(boxed((0, 0), (200, 100)));
        check(&d, (100.0, -20.0), (5_000, 0), 20.0);
        check(&d, (150.0, 25.0), (7_500, 2_500), 0.0);
    }

    #[test]
    fn text_snaps_on_its_measured_block() {
        let mut t = Text::new(Point::new(0, 0), "abcd".to_owned());
        t.font.size = 200;
        // 40 by 25 with the stub measure.
        check(&Kind::Text(t), (50.0, 12.5), (10_000, 5_000), 10.0);
    }

    #[test]
    fn unbindable_kinds_and_flat_boxes_do_not_snap() {
        let o = Point::new(0, 0);
        let path = Path::new(o, vec![o, Point::new(1000, 0)]);
        let arrow = crate::board::Arrow::new(ArrowEnd::Free(o), ArrowEnd::Free(Point::new(9, 9)));
        for k in [
            Kind::Line(path.clone()),
            Kind::Freedraw(path),
            Kind::Arrow(arrow),
            Kind::Rect(boxed((0, 0), (0, 100))),
            Kind::Text(Text::new(o, String::new())),
        ] {
            assert!(snap(&k, (0.0, 0.0), &STUB).is_none(), "{k:?}");
        }
    }

    fn named(kind: Kind) -> Element {
        let (id, z) = (ElementId::new("t").unwrap(), ZKey::new("a1").unwrap());
        Element::new(id, Seed::new(1).unwrap(), z, kind)
    }

    #[test]
    fn a_snapped_anchor_stays_on_the_outline_after_any_resize() {
        let mut r = fastrand::Rng::with_seed(16);
        for _ in 0..2000 {
            let mut side = || {
                let v = r.i32(1..=400);
                if r.bool() { -v } else { v }
            };
            let size = (side(), side());
            let before = boxed((r.i32(-500..=500), r.i32(-500..=500)), size);
            let shape = r.u8(..3);
            let kind = |b: Boxed| match shape {
                0 => Kind::Rect(b),
                1 => Kind::Ellipse(b),
                _ => Kind::Diamond(b),
            };
            let p = (r.f64() * 2000.0 - 1000.0, r.f64() * 2000.0 - 1000.0);
            let s = snap(&kind(before.clone()), p, &STUB).unwrap();
            let after = boxed(
                (r.i32(-500..=500), r.i32(-500..=500)),
                (r.i32(1..=400), r.i32(1..=400)),
            );
            let mut board = Board::new();
            board.insert(named(kind(after.clone()))).unwrap();
            let end = ArrowEnd::Bound {
                target: ElementId::new("t").unwrap(),
                anchor: s.anchor,
            };
            let (x, y) = resolve(&end, &board, &STUB);
            let fx = (x - f64::from(after.at.x)) / f64::from(after.size.w);
            let fy = (y - f64::from(after.at.y)) / f64::from(after.size.h);
            let off = match shape {
                0 => {
                    let unit = -1e-9..=1.0 + 1e-9;
                    assert!(unit.contains(&fx) && unit.contains(&fy), "{fx} {fy}");
                    fx.abs()
                        .min((1.0 - fx).abs())
                        .min(fy.abs())
                        .min((1.0 - fy).abs())
                }
                1 => ((2.0 * fx - 1.0).powi(2) + (2.0 * fy - 1.0).powi(2) - 1.0).abs(),
                _ => ((2.0 * fx - 1.0).abs() + (2.0 * fy - 1.0).abs() - 1.0).abs(),
            };
            assert!(
                off <= 1e-3,
                "shape {shape} {before:?} {p:?} -> {:?}: off {off}",
                s.anchor
            );
        }
    }
}
