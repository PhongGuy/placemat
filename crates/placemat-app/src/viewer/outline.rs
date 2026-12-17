//! Set outlines stroked once, relative to an anchor, and placed anywhere as a GPUI fill;
//! or, in one pass, a set's points placed and stroked by GPUI itself.

use gpui_kit::{
    FillOptions, FillRule, LineCap as GpuiCap, LineJoin as GpuiJoin, Path, PathBuilder, PathStyle,
    StrokeOptions, point, px,
};
use placemat_core::scene::round_caps;
use tiny_skia_path::{LineCap, LineJoin, PathSegment, Stroke, StrokeDash};

/// GPUI's stroke resolution and default miter limit, which the outline must share to match it.
const STROKE_RESOLUTION_SCALE: f32 = 2.0;
const MITER_LIMIT: f32 = 4.0;

/// One outline segment in logical px, relative to its set's anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Seg {
    /// Starts a contour.
    Move(f32, f32),
    /// A straight run to its end point.
    Line(f32, f32),
    /// Control point, then end point.
    Quad([f32; 4]),
    /// Two control points, then end point.
    Cubic([f32; 6]),
    /// Closes the contour.
    Close,
}

impl Seg {
    fn is_finite(&self) -> bool {
        let coords: &[f32] = match self {
            Seg::Move(x, y) | Seg::Line(x, y) => &[*x, *y],
            Seg::Quad(c) => c,
            Seg::Cubic(c) => c,
            Seg::Close => &[],
        };
        coords.iter().all(|c| c.is_finite())
    }

    fn moved(self, (dx, dy): (f32, f32)) -> Self {
        match self {
            Seg::Move(x, y) => Seg::Move(x + dx, y + dy),
            Seg::Line(x, y) => Seg::Line(x + dx, y + dy),
            Seg::Quad([cx, cy, x, y]) => Seg::Quad([cx + dx, cy + dy, x + dx, y + dy]),
            Seg::Cubic([ax, ay, bx, by, x, y]) => {
                Seg::Cubic([ax + dx, ay + dy, bx + dx, by + dy, x + dx, y + dy])
            }
            Seg::Close => Seg::Close,
        }
    }
}

/// Closed contours to fill and the rule to fill them by, relative to an anchor.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Outline {
    segs: Vec<Seg>,
    even_odd: bool,
}

impl Outline {
    /// `segs` filled as they are under the even-odd or nonzero rule.
    pub(crate) fn fill(segs: Vec<Seg>, even_odd: bool) -> Self {
        Self { segs, even_odd }
    }

    /// `path` stroked as gpui-pre strokes, dashed `[on, off]` when given; nonzero. Empty when
    /// tiny-skia makes nothing of it or a point is non-finite.
    pub(crate) fn stroke(path: &[Seg], width: f32, dash: Option<[f32; 2]>) -> Self {
        let Some(p) = skia_path(path) else {
            return Self::default();
        };
        let p = match dash.and_then(skia_dash) {
            Some(d) => p.dash(&d, STROKE_RESOLUTION_SCALE).unwrap_or(p),
            None => p,
        };
        Self::outline_of(&p, width)
    }

    /// The skia path `p` stroked as the canvas strokes, as a nonzero fill.
    fn outline_of(p: &tiny_skia_path::Path, width: f32) -> Self {
        let line_cap = if round_caps(width) {
            LineCap::Round
        } else {
            LineCap::Butt
        };
        let stroke = Stroke {
            width,
            miter_limit: MITER_LIMIT,
            line_cap,
            line_join: LineJoin::Bevel,
            dash: None,
        };
        let Some(outline) = p.stroke(&stroke, STROKE_RESOLUTION_SCALE) else {
            return Self::default();
        };
        // One seg per verb, so the outline's length reserves exactly.
        let mut segs = Vec::with_capacity(outline.len());
        segs.extend(outline.segments().map(|s| match s {
            PathSegment::MoveTo(p) => Seg::Move(p.x, p.y),
            PathSegment::LineTo(p) => Seg::Line(p.x, p.y),
            PathSegment::QuadTo(c, p) => Seg::Quad([c.x, c.y, p.x, p.y]),
            PathSegment::CubicTo(a, c, p) => Seg::Cubic([a.x, a.y, c.x, c.y, p.x, p.y]),
            PathSegment::Close => Seg::Close,
        }));
        Self::fill(segs, false)
    }

    /// Every part's segs placed at `offset` as one GPUI fill, in order, under the first part's
    /// rule (nonzero when there is none); None as `build` refuses.
    pub(crate) fn build_all<'a>(
        parts: impl Iterator<Item = &'a Outline> + Clone,
        offset: (f32, f32),
    ) -> Option<Path> {
        let even_odd = parts.clone().next().is_some_and(|o| o.even_odd);
        let mut segs = parts.flat_map(|o| o.segs.iter());
        let b = PathBuilder::from(lyon_path::Builder::with_capacity(
            segs.clone().count(),
            segs.clone().map(ctrl_points).sum(),
        ));
        let mut placing = Placing::new(b.with_style(fill_style(even_odd)), offset)?;
        // A refused seg marks the placing failed, so finish reports it.
        segs.all(|s| placing.seg(*s));
        placing.finish()
    }

    /// The contours moved by `offset` as a gpui fill; None when a moved point is non-finite
    /// (checked before lyon sees it) or the builder rejects them.
    #[cfg(test)]
    pub(crate) fn build(&self, offset: (f32, f32)) -> Option<Path> {
        let b = PathBuilder::from(lyon_path::Builder::with_capacity(
            self.segs.len(),
            self.segs.iter().map(ctrl_points).sum(),
        ));
        Placing::new(b.with_style(fill_style(self.even_odd)), offset)?.all(&self.segs)
    }
}

/// Lyon's control points for `s`, to reserve a builder exactly.
fn ctrl_points(s: &Seg) -> usize {
    match s {
        Seg::Quad(_) => 1,
        Seg::Cubic(_) => 2,
        Seg::Move(..) | Seg::Line(..) | Seg::Close => 0,
    }
}

/// `path` as the skia path GPUI makes from its lyon path; None when a point is non-finite or
/// tiny-skia builds nothing. Lyon turns a draw before any move into a move to that draw's
/// end, so the skia path starts there too.
fn skia_path(path: &[Seg]) -> Option<tiny_skia_path::Path> {
    if !path.iter().all(Seg::is_finite) {
        return None;
    }
    let points = path
        .iter()
        .map(|s| match s {
            Seg::Move(..) | Seg::Line(..) => 1,
            Seg::Quad(_) => 2,
            Seg::Cubic(_) => 3,
            Seg::Close => 0,
        })
        .sum();
    let mut b = tiny_skia_path::PathBuilder::with_capacity(path.len(), points);
    let mut started = false;
    for seg in path {
        match *seg {
            Seg::Move(x, y) => b.move_to(x, y),
            Seg::Line(x, y) if !started => b.move_to(x, y),
            Seg::Quad([.., x, y]) if !started => b.move_to(x, y),
            Seg::Cubic([.., x, y]) if !started => b.move_to(x, y),
            Seg::Line(x, y) => b.line_to(x, y),
            Seg::Quad([cx, cy, x, y]) => b.quad_to(cx, cy, x, y),
            Seg::Cubic([ax, ay, bx, by, x, y]) => b.cubic_to(ax, ay, bx, by, x, y),
            Seg::Close => b.close(),
        }
        started |= *seg != Seg::Close;
    }
    b.finish()
}

/// The `[on, off]` dash GPUI hands tiny-skia; None when tiny-skia refuses it.
fn skia_dash([on, off]: [f32; 2]) -> Option<StrokeDash> {
    StrokeDash::new(vec![on, off], 0.0)
}

/// `path` dashed alone, or None when the dash yields nothing for it.
fn dashed(path: &[Seg], dash: [f32; 2]) -> Option<tiny_skia_path::Path> {
    skia_path(path)?.dash(&skia_dash(dash)?, STROKE_RESOLUTION_SCALE)
}

/// Where a dashed set's first measured subpath was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Measured {
    /// Among the kept subpaths.
    Kept,
    /// Only among the culled ones.
    Other,
    /// In no subpath, so the whole set strokes undashed.
    Nowhere,
}

/// Whether tiny-skia's dash yields anything for `path` alone, the public stand-in for its
/// private contour measure; false when the path builds nothing or a point is non-finite.
pub(crate) fn measured(path: &[Seg], dash: [f32; 2]) -> bool {
    dashed(path, dash).is_some()
}

/// Scans `kept` in order and stops at the first measured subpath; calls `rest` (every other
/// subpath, traced in one pass) only when none of `kept` is measured.
pub(crate) fn set_measured<'a>(
    kept: impl IntoIterator<Item = &'a [Seg]>,
    dash: [f32; 2],
    rest: impl FnOnce() -> Vec<Vec<Seg>>,
) -> Measured {
    if kept.into_iter().any(|p| measured(p, dash)) {
        Measured::Kept
    } else if rest().iter().any(|p| measured(p, dash)) {
        Measured::Other
    } else {
        Measured::Nowhere
    }
}

/// One subpath stroked as it strokes inside its whole set. Undashed: `Outline::stroke`. Dashed
/// in a measured set: dashed when this subpath is measured, else empty, since the whole set's
/// dash drops it. Dashed in an unmeasured set: undashed, as the whole set falls back.
pub(crate) fn stroke_part(
    path: &[Seg],
    width: f32,
    dash: Option<[f32; 2]>,
    set_measured: bool,
) -> Outline {
    match dash {
        Some(d) if set_measured => dashed(path, d)
            .map(|p| Outline::outline_of(&p, width))
            .unwrap_or_default(),
        _ => Outline::stroke(path, width, None),
    }
}

/// Where a trace sends its segs, one at a time; false stops the trace.
pub(crate) trait Sink {
    /// Takes `s`; false when the trace should stop.
    fn seg(&mut self, s: Seg) -> bool;
}

impl Sink for Vec<Seg> {
    fn seg(&mut self, s: Seg) -> bool {
        self.push(s);
        true
    }
}

/// A GPUI builder fed segs moved by an offset as they arrive. lyon debug-asserts finite
/// points, so each moved seg is checked before the push; the first non-finite one fails the
/// whole path, which then builds nothing.
pub(crate) struct Placing {
    b: PathBuilder,
    offset: (f32, f32),
    failed: bool,
}

impl Placing {
    /// Places into `b` at `offset`; None when the offset itself is non-finite.
    fn new(b: PathBuilder, offset: (f32, f32)) -> Option<Self> {
        (offset.0.is_finite() && offset.1.is_finite()).then_some(Self {
            b,
            offset,
            failed: false,
        })
    }

    /// A stroke as the canvas strokes: bevel joins, caps round per `round_caps(width)`,
    /// dashed `[on, off]` when given.
    pub(crate) fn stroke(width: f32, dash: Option<[f32; 2]>, offset: (f32, f32)) -> Option<Self> {
        let line_cap = if round_caps(width) {
            GpuiCap::Round
        } else {
            GpuiCap::Butt
        };
        let mut b = PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
            line_width: width,
            line_join: GpuiJoin::Bevel,
            line_cap,
            ..StrokeOptions::default()
        }));
        if let Some([on, off]) = dash {
            b = b.dash_array(&[px(on), px(off)]);
        }
        Self::new(b, offset)
    }

    /// A fill under the even-odd rule or nonzero.
    pub(crate) fn fill(even_odd: bool, offset: (f32, f32)) -> Option<Self> {
        Self::new(PathBuilder::fill().with_style(fill_style(even_odd)), offset)
    }

    /// The placed path; None when a seg failed or the builder rejects it.
    pub(crate) fn finish(self) -> Option<Path> {
        if self.failed {
            return None;
        }
        self.b.build().ok()
    }

    /// Every seg of `segs` placed, then finished.
    #[cfg(test)]
    fn all(mut self, segs: &[Seg]) -> Option<Path> {
        segs.iter().all(|s| self.seg(*s));
        self.finish()
    }
}

impl Sink for Placing {
    fn seg(&mut self, s: Seg) -> bool {
        let s = s.moved(self.offset);
        if !s.is_finite() {
            self.failed = true;
            return false;
        }
        let at = |x: f32, y: f32| point(px(x), px(y));
        match s {
            Seg::Move(x, y) => self.b.move_to(at(x, y)),
            Seg::Line(x, y) => self.b.line_to(at(x, y)),
            Seg::Quad([cx, cy, x, y]) => self.b.curve_to(at(x, y), at(cx, cy)),
            Seg::Cubic([ax, ay, bx, by, x, y]) => {
                self.b.cubic_bezier_to(at(x, y), at(ax, ay), at(bx, by))
            }
            Seg::Close => self.b.close(),
        }
        true
    }
}

fn fill_style(even_odd: bool) -> PathStyle {
    let fill_rule = if even_odd {
        FillRule::EvenOdd
    } else {
        FillRule::NonZero
    };
    PathStyle::Fill(FillOptions { fill_rule })
}

/// `path` moved by `offset`, stroked by GPUI as `Placing::stroke` styles it; None when a
/// placed point is non-finite or the builder rejects it.
#[cfg(test)]
pub(crate) fn stroke_at(
    path: &[Seg],
    width: f32,
    dash: Option<[f32; 2]>,
    offset: (f32, f32),
) -> Option<Path> {
    Placing::stroke(width, dash, offset)?.all(path)
}

#[cfg(test)]
mod tests {
    use gpui_kit::{
        FillOptions, FillRule, LineCap, LineJoin, PathBuilder, PathStyle, StrokeOptions, point, px,
    };
    use placemat_core::scene::{HAIRLINE_PX, round_caps};

    use super::{Measured, Outline, Seg, measured, set_measured, stroke_at, stroke_part};

    fn push(b: &mut PathBuilder, segs: &[Seg]) {
        let at = |x: f32, y: f32| point(px(x), px(y));
        for s in segs {
            match *s {
                Seg::Move(x, y) => b.move_to(at(x, y)),
                Seg::Line(x, y) => b.line_to(at(x, y)),
                Seg::Quad([cx, cy, x, y]) => b.curve_to(at(x, y), at(cx, cy)),
                Seg::Cubic([ax, ay, bx, by, x, y]) => {
                    b.cubic_bezier_to(at(x, y), at(ax, ay), at(bx, by))
                }
                Seg::Close => b.close(),
            }
        }
    }

    /// GPUI's own build of `segs` in `style`, dashed by `dash`.
    fn gpui(style: PathStyle, dash: Option<[f32; 2]>, segs: &[Seg]) -> String {
        let mut b = PathBuilder::fill().with_style(style);
        if let Some([on, off]) = dash {
            b = b.dash_array(&[px(on), px(off)]);
        }
        push(&mut b, segs);
        format!("{:?}", b.build().unwrap())
    }

    /// GPUI's stroke with the canvas's options: bevel joins, round caps per `round_caps`.
    fn gpui_stroke(segs: &[Seg], width: f32, dash: Option<[f32; 2]>) -> String {
        let line_cap = if round_caps(width) {
            LineCap::Round
        } else {
            LineCap::Butt
        };
        let o = StrokeOptions {
            line_width: width,
            line_join: LineJoin::Bevel,
            line_cap,
            ..StrokeOptions::default()
        };
        gpui(PathStyle::Stroke(o), dash, segs)
    }

    fn gpui_fill(segs: &[Seg], even_odd: bool) -> String {
        let fill_rule = if even_odd {
            FillRule::EvenOdd
        } else {
            FillRule::NonZero
        };
        gpui(PathStyle::Fill(FillOptions { fill_rule }), None, segs)
    }

    fn ours(segs: &[Seg], width: f32, dash: Option<[f32; 2]>) -> String {
        format!(
            "{:?}",
            Outline::stroke(segs, width, dash)
                .build((0.0, 0.0))
                .unwrap()
        )
    }

    /// Three subpaths: a sharp turn back, a sub-pixel step, a collinear run, a corner, and
    /// curves whose offsets and dashes depend on the resolution scale.
    fn polyline() -> Vec<Seg> {
        use Seg::{Cubic, Line, Move, Quad};
        vec![
            Move(10.25, 20.5),
            Line(60.0, 22.75),
            Line(61.0, 80.125),
            Line(20.0, 30.0),
            Line(20.001, 30.0004),
            Move(100.0, 100.0),
            Line(140.5, 100.0),
            Line(180.0, 100.0),
            Line(180.0, 140.0),
            Move(200.0, 200.0),
            Cubic([220.0, 180.0, 260.0, 240.0, 280.0, 200.0]),
            Quad([300.0, 160.0, 320.0, 220.0]),
        ]
    }

    /// A dense wavy spine, as thin ink paints.
    fn spine() -> Vec<Seg> {
        let wave = (1..200)
            .map(|i| i as f32 * 0.7)
            .map(|t| Seg::Line(t * 3.0, (t * 0.9).sin() * 12.0));
        std::iter::once(Seg::Move(0.0, 0.0)).chain(wave).collect()
    }

    fn moved(segs: &[Seg], offset: (f32, f32)) -> Vec<Seg> {
        segs.iter().map(|s| s.moved(offset)).collect()
    }

    fn direct(segs: &[Seg], width: f32, dash: Option<[f32; 2]>, offset: (f32, f32)) -> String {
        format!("{:?}", stroke_at(segs, width, dash, offset).unwrap())
    }

    #[test]
    fn stroke_at_is_gpuis_own_stroke_of_the_moved_segs() {
        let offset = (512.25, -64.5);
        let cases: Vec<(Vec<Seg>, f32, Option<[f32; 2]>)> = vec![
            (polyline(), 2.0, None),
            (polyline(), 6.0, None),
            (polyline(), 2.5, Some([10.0, 12.5])),
            (polyline(), 6.0, Some([4.5, 24.0])),
            (polyline(), 2.0, Some([0.0, 0.0])),
            (spine(), HAIRLINE_PX, None),
        ];
        for (segs, width, dash) in &cases {
            assert_eq!(
                direct(segs, *width, *dash, offset),
                gpui_stroke(&moved(segs, offset), *width, *dash),
                "{width} {dash:?}"
            );
        }
        assert_ne!(
            direct(&polyline(), 2.0, None, offset),
            direct(&polyline(), 2.0, None, (0.0, 0.0)),
            "the offset moves it"
        );
    }

    #[test]
    fn stroke_at_matches_gpui_on_degenerate_strokes() {
        let offset = (7.5, 3.25);
        let cases: [Vec<Seg>; 5] = [
            vec![],
            vec![Seg::Move(3.0, 4.0)],
            vec![Seg::Move(3.0, 4.0), Seg::Line(3.0, 4.0)],
            vec![Seg::Line(30.0, 4.0), Seg::Line(30.0, 40.0)],
            vec![Seg::Close, Seg::Line(30.0, 4.0), Seg::Line(30.0, 40.0)],
        ];
        for segs in &cases {
            for width in [1.0, 2.0, 6.0] {
                assert_eq!(
                    direct(segs, width, None, offset),
                    gpui_stroke(&moved(segs, offset), width, None),
                    "{segs:?} {width}"
                );
            }
        }
    }

    #[test]
    fn stroke_at_refuses_a_non_finite_or_overflowing_place() {
        let nan = [
            Seg::Move(0.0, 0.0),
            Seg::Line(f32::NAN, 4.0),
            Seg::Line(9.0, 9.0),
        ];
        assert!(
            stroke_at(&nan, 2.0, None, (0.0, 0.0)).is_none(),
            "a NaN point"
        );
        assert!(
            stroke_at(&polyline(), 2.0, None, (f32::INFINITY, 0.0)).is_none(),
            "a non-finite offset"
        );
        assert!(
            stroke_at(&polyline(), 2.0, None, (0.0, f32::NAN)).is_none(),
            "a NaN offset"
        );
        let edge = [
            Seg::Move(f32::MAX, 0.0),
            Seg::Line(0.0, 1.0),
            Seg::Line(1.0, 1.0),
        ];
        assert!(
            stroke_at(&edge, 2.0, None, (f32::MAX, 0.0)).is_none(),
            "a place that overflows"
        );
    }

    #[test]
    fn a_butt_stroke_outline_fills_to_gpuis_own_stroke() {
        assert!(!round_caps(2.0), "2 px keeps butt caps");
        let got = ours(&polyline(), 2.0, None);
        assert!(got.contains("PathCurve"), "the stroke made curves");
        assert_eq!(got, gpui_stroke(&polyline(), 2.0, None));
    }

    #[test]
    fn a_round_capped_stroke_outline_fills_to_gpuis_own_stroke() {
        assert!(round_caps(6.0), "6 px rounds");
        let got = ours(&polyline(), 6.0, None);
        assert_eq!(got, gpui_stroke(&polyline(), 6.0, None));
        assert_ne!(
            got,
            ours(&polyline(), 2.9, None),
            "caps and width show in the comparison"
        );
    }

    #[test]
    fn a_dashed_stroke_outline_fills_to_gpuis_own_dashed_stroke() {
        for (width, dash) in [(2.5, [10.0, 12.5]), (6.0, [4.5, 24.0])] {
            let got = ours(&polyline(), width, Some(dash));
            assert_eq!(
                got,
                gpui_stroke(&polyline(), width, Some(dash)),
                "{width} {dash:?}"
            );
            assert_ne!(
                got,
                ours(&polyline(), width, None),
                "{width}: the dash shows"
            );
        }
        // A zero interval is no dash: both stroke undashed.
        assert_eq!(
            ours(&polyline(), 2.0, Some([0.0, 0.0])),
            gpui_stroke(&polyline(), 2.0, Some([0.0, 0.0]))
        );
    }

    #[test]
    fn a_thin_ink_spine_outline_fills_to_gpuis_own_hairline() {
        assert_eq!(
            ours(&spine(), HAIRLINE_PX, None),
            gpui_stroke(&spine(), HAIRLINE_PX, None)
        );
    }

    #[test]
    fn degenerate_strokes_match_gpui() {
        let cases: [Vec<Seg>; 5] = [
            vec![],
            vec![Seg::Move(3.0, 4.0)],
            vec![Seg::Move(3.0, 4.0), Seg::Line(3.0, 4.0)],
            // Drawn before any Move: lyon starts the path at the line's end.
            vec![Seg::Line(30.0, 4.0), Seg::Line(30.0, 40.0)],
            // A Close on the empty path starts nothing; the first line still moves.
            vec![Seg::Close, Seg::Line(30.0, 4.0), Seg::Line(30.0, 40.0)],
        ];
        for segs in &cases {
            for width in [1.0, 2.0, 6.0] {
                assert_eq!(
                    ours(segs, width, None),
                    gpui_stroke(segs, width, None),
                    "{segs:?} {width}"
                );
            }
        }
        // lyon debug-asserts finite points, so a non-finite stroke is checked on our side only.
        let nan = [
            Seg::Move(0.0, 0.0),
            Seg::Line(f32::NAN, 4.0),
            Seg::Line(9.0, 9.0),
        ];
        assert_eq!(
            Outline::stroke(&nan, 2.0, None),
            Outline::default(),
            "a NaN point strokes to nothing"
        );
        assert!(
            Outline::fill(nan.to_vec(), false)
                .build((0.0, 0.0))
                .is_none(),
            "a NaN fill builds nothing"
        );
    }

    #[test]
    fn a_fill_outline_builds_as_gpuis_own_fill() {
        let segs = vec![
            Seg::Move(0.0, 0.0),
            Seg::Cubic([10.0, -5.0, 20.0, 15.0, 30.0, 0.0]),
            Seg::Quad([35.0, 20.0, 15.0, 30.0]),
            Seg::Close,
            Seg::Move(5.0, 5.0),
            Seg::Line(25.0, 5.0),
            Seg::Line(15.0, 25.0),
        ];
        for even_odd in [true, false] {
            let got = format!(
                "{:?}",
                Outline::fill(segs.clone(), even_odd)
                    .build((0.0, 0.0))
                    .unwrap()
            );
            assert_eq!(got, gpui_fill(&segs, even_odd), "even_odd {even_odd}");
        }
    }

    #[test]
    fn build_places_the_outline_at_its_offset() {
        // Halves and integers, so every sum is exact and both sides round alike.
        let at = |dx: f32, dy: f32| {
            vec![
                Seg::Move(1.5 + dx, 2.0 + dy),
                Seg::Line(9.0 + dx, 2.5 + dy),
                Seg::Line(4.0 + dx, 8.0 + dy),
            ]
        };
        let placed = Outline::fill(at(0.0, 0.0), false).build((512.0, -64.5));
        let shifted = Outline::fill(at(512.0, -64.5), false).build((0.0, 0.0));
        assert_eq!(format!("{placed:?}"), format!("{shifted:?}"));
        assert_ne!(
            format!("{placed:?}"),
            format!("{:?}", Outline::fill(at(0.0, 0.0), false).build((0.0, 0.0))),
            "the offset moves it"
        );
        assert!(
            Outline::fill(at(0.0, 0.0), false)
                .build((f32::INFINITY, 0.0))
                .is_none(),
            "a non-finite place is rejected"
        );
        let edge = vec![
            Seg::Move(f32::MAX, 0.0),
            Seg::Line(0.0, 1.0),
            Seg::Line(1.0, 1.0),
        ];
        assert!(
            Outline::fill(edge, false).build((f32::MAX, 0.0)).is_none(),
            "a place that overflows is rejected"
        );
    }

    /// `segs` cut before every Move but a leading one, as subpaths are numbered.
    fn split(segs: &[Seg]) -> Vec<Vec<Seg>> {
        let mut parts: Vec<Vec<Seg>> = Vec::new();
        for (i, s) in segs.iter().enumerate() {
            if i == 0 || matches!(s, Seg::Move(..)) {
                parts.push(Vec::new());
            }
            parts.last_mut().unwrap().push(*s);
        }
        parts
    }

    fn whole(segs: &[Seg], width: f32, dash: Option<[f32; 2]>) -> String {
        format!("{:?}", Outline::stroke(segs, width, dash).build((0.0, 0.0)))
    }

    /// The `kept` subpaths of `segs` stroked one by one, as the cache holds them, built as one path.
    fn by_parts(segs: &[Seg], kept: &[usize], width: f32, dash: Option<[f32; 2]>) -> String {
        let parts = split(segs);
        let found = match dash {
            Some(d) => set_measured(kept.iter().map(|&i| parts[i].as_slice()), d, || {
                (0..parts.len())
                    .filter(|i| !kept.contains(i))
                    .map(|i| parts[i].clone())
                    .collect()
            }),
            None => Measured::Nowhere,
        };
        let outlines: Vec<Outline> = kept
            .iter()
            .map(|&i| stroke_part(&parts[i], width, dash, found != Measured::Nowhere))
            .collect();
        let refs: Vec<&Outline> = outlines.iter().collect();
        format!("{:?}", Outline::build_all(refs.iter().copied(), (0.0, 0.0)))
    }

    #[test]
    fn subpaths_stroked_alone_concatenate_to_the_whole_stroke() {
        use Seg::{Line, Move};
        // A draw before the first Move, and a lone Move between two runs.
        let leading = vec![
            Line(30.0, 4.0),
            Line(30.0, 40.0),
            Move(50.0, 50.0),
            Line(90.0, 50.0),
            Line(90.0, 80.0),
        ];
        let lone = vec![
            Move(0.0, 0.0),
            Line(50.0, 0.0),
            Move(70.0, 70.0),
            Move(100.0, 0.0),
            Line(150.0, 0.0),
        ];
        let sets = [(polyline(), 3), (leading, 2), (lone, 3), (spine(), 1)];
        let looks = [
            (2.0, None),
            (6.0, None),
            (2.5, Some([10.0, 12.5])),
            (6.0, Some([4.5, 24.0])),
        ];
        for (segs, n) in &sets {
            assert_eq!(split(segs).len(), *n, "{segs:?}");
            let all: Vec<usize> = (0..*n).collect();
            for (width, dash) in looks {
                assert_eq!(
                    by_parts(segs, &all, width, dash),
                    whole(segs, width, dash),
                    "{segs:?} {width} {dash:?}"
                );
            }
        }
    }

    #[test]
    fn a_zero_length_subpath_of_a_dashed_set_paints_nothing_kept_alone_or_mixed_in() {
        use Seg::{Line, Move};
        let (width, dash) = (6.0, [10.0, 12.5]);
        assert!(
            round_caps(width),
            "alone and undashed it would paint a round dot"
        );
        let segs = vec![
            Move(0.0, 0.0),
            Line(200.0, 0.0),
            Move(50.0, 50.0),
            Line(50.0, 50.0),
            Move(0.0, 100.0),
            Line(200.0, 100.0),
        ];
        let parts = split(&segs);
        assert!(!measured(&parts[1], dash), "the dot has no length to dash");
        assert!(measured(&parts[0], dash) && measured(&parts[2], dash));
        assert_eq!(
            by_parts(&segs, &[0, 1, 2], width, Some(dash)),
            whole(&segs, width, Some(dash)),
            "all kept"
        );
        assert_eq!(
            by_parts(&segs, &[0, 1], width, Some(dash)),
            whole(&parts[0], width, Some(dash)),
            "mixed in, it adds nothing"
        );
        assert_eq!(
            by_parts(&segs, &[1], width, Some(dash)),
            whole(&[], width, None),
            "kept alone, a culled subpath is measured"
        );
        assert_ne!(
            whole(&parts[1], width, Some(dash)),
            whole(&[], width, None),
            "Outline::stroke alone falls back to a dot"
        );
    }

    #[test]
    fn a_dashed_set_with_no_measured_subpath_strokes_undashed() {
        use Seg::{Line, Move};
        let (width, dash) = (6.0, [10.0, 12.5]);
        let segs = vec![
            Move(5.0, 5.0),
            Line(5.0, 5.0),
            Move(60.0, 5.0),
            Line(60.0, 5.0),
        ];
        let parts = split(&segs);
        assert_eq!(
            whole(&segs, width, Some(dash)),
            whole(&segs, width, None),
            "tiny-skia's dash yields nothing"
        );
        assert_eq!(
            by_parts(&segs, &[0, 1], width, Some(dash)),
            whole(&segs, width, Some(dash))
        );
        assert_eq!(
            by_parts(&segs, &[1], width, Some(dash)),
            whole(&parts[1], width, None),
            "kept alone, still undashed"
        );
    }

    #[test]
    fn the_scan_reads_the_other_subpaths_only_when_no_kept_one_is_measured() {
        let dash = [10.0, 12.5];
        let line = [Seg::Move(0.0, 0.0), Seg::Line(200.0, 0.0)];
        let dot = [Seg::Move(5.0, 5.0), Seg::Line(5.0, 5.0)];
        let mut read = 0;
        let found = set_measured([&dot[..], &line[..]], dash, || {
            read += 1;
            vec![line.to_vec()]
        });
        assert_eq!((found, read), (Measured::Kept, 0));
        let found = set_measured([&dot[..]], dash, || {
            read += 1;
            vec![dot.to_vec(), line.to_vec()]
        });
        assert_eq!((found, read), (Measured::Other, 1));
        let found = set_measured([&dot[..]], dash, || {
            read += 1;
            vec![dot.to_vec()]
        });
        assert_eq!((found, read), (Measured::Nowhere, 2));
    }
}
