//! The pure half of painting: colours, the world-to-canvas map and which op sets each
//! level of detail paints.

use std::cell::Cell;

use gpui_kit::Rgba;
use placemat_core::board::Colour;
use placemat_core::scene::{Camera, Detail, Geometry, Op, OpSet, Rect, SetKind};

use crate::viewer::budget::cubic_curves;

/// `c` with each channel scaled from 0..=255 to 0..=1.
pub fn rgba(c: Colour) -> Rgba {
    let [r, g, b, a] = c.channels().map(|v| f32::from(v) / 255.0);
    Rgba { r, g, b, a }
}

/// Where a label's local point sits in canvas pixels: (origin + local - camera.origin) * zoom,
/// computed in f64. Painted sets do not come through here: they are traced from their own
/// origin in f32, then moved, so a far vertex rounds more than this does.
pub fn to_px(local: (f64, f64), origin: (f64, f64), camera: Camera) -> (f32, f32) {
    let (x, y) = to_screen(local, origin, camera);
    (x as f32, y as f32)
}

/// A set's control polygon on screen, in canvas logical pixels, from one walk over its ops.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walk {
    /// The summed length, from each Move.
    pub len: f64,
    /// The summed L1 length: the grid lines a path along it crosses per pixel of cell.
    pub l1: f64,
    /// The box around every point, None for no ops.
    pub bounds: Option<Rect>,
    /// The most curves GPUI's fill builder makes of the set: each contour's closing line,
    /// one per line and `cubic_curves` per cubic.
    pub fill_curves: u64,
    /// The lines a stroke of the set is flattened into: one per line, `cubic_lines` per
    /// cubic.
    pub segments: u64,
    /// The subpaths: one per Move.
    pub subpaths: u64,
}

/// Walks `ops` once at device `scale`: lengths and counts from local deltas times zoom, so
/// they ignore the pan, and only `bounds` in f64 screen space. A Move adds no length.
pub fn walk(
    ops: impl IntoIterator<Item = Op>,
    origin: (f64, f64),
    camera: Camera,
    scale: f64,
) -> Walk {
    let mut w = EMPTY_WALK;
    let mut at = (0.0, 0.0);
    for op in ops {
        walk_op(op, &mut at, origin, camera, scale, &mut w, None);
    }
    w
}

/// `walk(thinned(ops, step), ..)`, bit for bit, and one (start, Walk) per subpath pushed to
/// `parts` in order: that subpath's walk alone, and the index into the unthinned `ops` its run
/// opens at. One pass.
pub fn walk_runs(
    ops: impl IntoIterator<Item = Op>,
    step: f64,
    origin: (f64, f64),
    camera: Camera,
    scale: f64,
    parts: &mut Vec<(usize, Walk)>,
) -> Walk {
    let mut w = EMPTY_WALK;
    let mut at = (0.0, 0.0);
    // Counting the unthinned ops pulled names each run's opening Move: thinning yields a Move
    // right after pulling it, or from its queue with no pull in between.
    let pulled = Cell::new(0_usize);
    let counted = ops.into_iter().inspect(|_| pulled.set(pulled.get() + 1));
    // The cursor is shared: a run after the first opens with a Move, which sets it, so each
    // part sees the same deltas a walk of its run alone would.
    let mut current: Option<(u32, usize, Walk)> = None;
    for (i, op) in runs(thinned(counted, step)) {
        let part = match &mut current {
            Some((at_run, _, part)) if *at_run == i => part,
            _ => {
                parts.extend(current.take().map(|(_, start, part)| (start, part)));
                let start = if i == 0 {
                    0
                } else {
                    pulled.get().saturating_sub(1)
                };
                &mut current.insert((i, start, EMPTY_WALK)).2
            }
        };
        walk_op(op, &mut at, origin, camera, scale, &mut w, Some(part));
    }
    parts.extend(current.map(|(_, start, part)| (start, part)));
    w
}

/// The walk of no ops.
const EMPTY_WALK: Walk = Walk {
    len: 0.0,
    l1: 0.0,
    bounds: None,
    fill_curves: 0,
    segments: 0,
    subpaths: 0,
};

/// Adds `op` to `whole`, and to `part` when given, from the same deltas in the same order.
/// Lengths and flattening come from local deltas times zoom, so a pan moves only the box; a
/// cubic before any Move is measured from the local origin.
fn walk_op(
    op: Op,
    at: &mut (f64, f64),
    origin: (f64, f64),
    camera: Camera,
    scale: f64,
    whole: &mut Walk,
    mut part: Option<&mut Walk>,
) {
    let visit = |s: (f64, f64)| {
        move |w: &mut Walk| {
            let b = w.bounds.get_or_insert(Rect::new(s.0, s.1, s.0, s.1));
            *b = Rect::new(b.x0.min(s.0), b.y0.min(s.1), b.x1.max(s.0), b.y1.max(s.1));
        }
    };
    let zoom = camera.zoom;
    // One straight step from the cursor: its length and L1 length, added to the walk.
    let step = |to: (f64, f64), at: &mut (f64, f64)| -> (f64, f64) {
        let (dx, dy) = ((to.0 - at.0) * zoom, (to.1 - at.1) * zoom);
        *at = to;
        (dx.hypot(dy), dx.abs() + dy.abs())
    };
    let add = |(d, l1): (f64, f64)| {
        move |w: &mut Walk| {
            w.len += d;
            w.l1 += l1;
        }
    };
    match op {
        Op::Move(x, y) => {
            *at = (x, y);
            each(whole, &mut part, visit(to_screen(*at, origin, camera)));
            each(whole, &mut part, |w| {
                w.fill_curves = w.fill_curves.saturating_add(1);
                w.subpaths += 1;
            });
        }
        Op::Line(x, y) => {
            each(whole, &mut part, add(step((x, y), at)));
            each(whole, &mut part, visit(to_screen((x, y), origin, camera)));
            each(whole, &mut part, |w| {
                w.fill_curves = w.fill_curves.saturating_add(1);
                w.segments += 1;
            });
        }
        Op::Cubic([ax, ay, bx, by, x, y]) => {
            let ctrl = [(ax, ay), (bx, by), (x, y)];
            let lines = u64::from(cubic_lines(*at, ctrl, zoom, scale));
            each(whole, &mut part, |w| w.segments += lines);
            let mut polygon = 0.0;
            for p in ctrl {
                let d = step(p, at);
                polygon += d.0;
                each(whole, &mut part, add(d));
                each(whole, &mut part, visit(to_screen(p, origin, camera)));
            }
            let curves = cubic_curves(polygon as f32);
            each(whole, &mut part, |w| {
                w.fill_curves = w.fill_curves.saturating_add(curves)
            });
        }
        _ => {}
    }
}

/// Applies `f` to `whole` and to `part` when given; generic so it inlines on the walk's hot path.
fn each(whole: &mut Walk, part: &mut Option<&mut Walk>, f: impl Fn(&mut Walk)) {
    f(whole);
    if let Some(p) = part.as_deref_mut() {
        f(p);
    }
}

/// `ops` paired with the subpath each belongs to: a Move opens the next subpath, except as
/// the very first op; ops before any Move are subpath 0.
pub fn runs<I: Iterator<Item = Op>>(ops: I) -> Runs<I> {
    Runs {
        ops,
        index: 0,
        started: false,
    }
}

/// The run `ops` opens with: its first op and every op before the next Move.
pub fn first_run<I: Iterator<Item = Op>>(ops: I) -> impl Iterator<Item = Op> {
    runs(ops).take_while(|(i, _)| *i == 0).map(|(_, op)| op)
}

/// The ops of the runs that open at `starts`, ascending indices into a set's unthinned ops,
/// each read through `from(start)` and thinned by `step` on its own. Reads at most one op past
/// each run.
pub fn kept_runs<'a, I, F>(from: F, starts: &'a [u32], step: f64) -> impl Iterator<Item = Op> + 'a
where
    I: Iterator<Item = Op> + 'a,
    F: Fn(usize) -> I + 'a,
{
    // Thinning restarts its measure at every Move, so a run thinned alone thins as in the set.
    starts
        .iter()
        .flat_map(move |&s| thinned(first_run(from(s as usize)), step))
}

/// The iterator `runs` returns.
pub struct Runs<I> {
    ops: I,
    index: u32,
    started: bool,
}

impl<I: Iterator<Item = Op>> Iterator for Runs<I> {
    type Item = (u32, Op);

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.ops.size_hint()
    }

    fn next(&mut self) -> Option<(u32, Op)> {
        let op = self.ops.next()?;
        if self.started && matches!(op, Op::Move(..)) {
            self.index = self.index.saturating_add(1);
        }
        self.started = true;
        Some((self.index, op))
    }
}

/// The most lines one stroked cubic is flattened into, whatever its size or the zoom.
pub const MAX_CUBIC_LINES: u32 = 64;

/// The device-px distance a flattened stroke may stray from its curve at `zoom` and device
/// `scale`: `3 / (zoom * scale)` clamped to 0.25..=1.5, so fit views stay coarse and cheap
/// while close views turn smooth without a jump. A non-finite or non-positive product gives 0.25.
pub fn flatten_tolerance(zoom: f64, scale: f64) -> f64 {
    let k = zoom * scale;
    if k.is_finite() && k > 0.0 {
        (3.0 / k).clamp(0.25, 1.5)
    } else {
        0.25
    }
}

/// How many lines a stroked cubic from `start` through `ctrl` (local units) flattens into at
/// `zoom` and device `scale`: `cubic_segments` of its polygon measured from `start` at that
/// view's `flatten_tolerance`, so the count depends on the cubic's shape and the view alone,
/// never on where the camera sits.
pub fn cubic_lines(start: (f64, f64), ctrl: [(f64, f64); 3], zoom: f64, scale: f64) -> u32 {
    let rel = |(x, y): (f64, f64)| (((x - start.0) * zoom) as f32, ((y - start.1) * zoom) as f32);
    cubic_segments(
        [(0.0, 0.0), rel(ctrl[0]), rel(ctrl[1]), rel(ctrl[2])],
        scale,
        flatten_tolerance(zoom, scale),
    )
}

/// How many lines a stroked cubic with these canvas-pixel control points is flattened into at
/// `scale`: enough to stay within `tolerance_px` device pixels, at most `MAX_CUBIC_LINES`.
pub fn cubic_segments(p: [(f32, f32); 4], scale: f64, tolerance_px: f64) -> u32 {
    // n lines stray at most |B''| / (8 n^2) = 6 |d| / (8 n^2), |d| the larger second
    // difference, so n solves that bound = tolerance_px. Pricing relies on the same count.
    let [a, b, c, e] = p.map(|(x, y)| (f64::from(x) * scale, f64::from(y) * scale));
    let second = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| {
        (p.0 - 2.0 * q.0 + r.0).hypot(p.1 - 2.0 * q.1 + r.1)
    };
    let d = second(a, b, c).max(second(b, c, e));
    let n = (6.0 * d / (8.0 * tolerance_px)).sqrt().ceil();
    if n.is_finite() {
        n.clamp(1.0, f64::from(MAX_CUBIC_LINES)) as u32
    } else {
        MAX_CUBIC_LINES
    }
}

/// The sets painted at `detail`: Full all `rough`, Simple the `outline`'s Stroke and Ink sets,
/// Dot none.
pub fn painted(g: &Geometry, detail: Detail) -> impl Iterator<Item = &OpSet> {
    let sets: Box<dyn Iterator<Item = &OpSet>> = match detail {
        Detail::Full => Box::new(g.rough.iter()),
        Detail::Simple => Box::new(g.outline.iter().filter(|s| simple_paints(s.kind))),
        Detail::Dot | _ => Box::new(std::iter::empty()),
    };
    sets
}

/// Whether a set of `kind` is drawn at Simple detail: the outline's Stroke and Ink sets are.
pub(crate) fn simple_paints(kind: SetKind) -> bool {
    match kind {
        SetKind::Stroke | SetKind::Ink => true,
        SetKind::Fill | SetKind::Sketch | SetKind::Solid | _ => false,
    }
}

/// How far, in device px, a thin spine point must stray from the last kept one to be painted.
pub const THIN_STEP_PX: f64 = 1.5;

/// `THIN_STEP_PX` in the local units of a set painted at `zoom` on a `scale` display.
pub fn thin_step(zoom: f64, scale: f64) -> f64 {
    THIN_STEP_PX / (zoom * scale)
}

/// `ops` with every Line closer than `step` local units to the last kept point dropped, except
/// the last Line of each run; every other op passes and restarts the measure at its end point.
/// A non-finite point always passes and leaves the measure where it was.
/// A step of 0 keeps every op.
pub fn thinned<I: Iterator<Item = Op>>(ops: I, step: f64) -> Thinned<I> {
    Thinned {
        ops,
        step,
        last: (0.0, 0.0),
        held: None,
        queued: None,
    }
}

/// The iterator `thinned` returns.
pub struct Thinned<I> {
    ops: I,
    step: f64,
    /// The finite end of the last op passed on, which the next Line is measured from.
    last: (f64, f64),
    /// The latest dropped Line: it paints only if it turns out to end its run.
    held: Option<Op>,
    /// An op that ended a run, waiting behind the held Line it flushed.
    queued: Option<Op>,
}

impl<I> Thinned<I> {
    /// Measure later Lines from `(x, y)`, unless it is not finite.
    fn measure_from(&mut self, x: f64, y: f64) {
        if x.is_finite() && y.is_finite() {
            self.last = (x, y);
        }
    }
}

impl<I: Iterator<Item = Op>> Iterator for Thinned<I> {
    type Item = Op;

    /// At most every op still ahead plus the queued one; at least the queued one. `next`
    /// never returns with a Line held, so the held one needs no room.
    fn size_hint(&self) -> (usize, Option<usize>) {
        let queued = usize::from(self.queued.is_some());
        let high = self.ops.size_hint().1.and_then(|h| h.checked_add(queued));
        (queued, high)
    }

    fn next(&mut self) -> Option<Op> {
        if let Some(op) = self.queued.take() {
            return Some(op);
        }
        loop {
            let Some(op) = self.ops.next() else {
                return self.held.take();
            };
            if let Op::Line(x, y) = op {
                // A NaN distance compares false, so a non-finite point is always kept, but the
                // measure stays at the last finite point so the rest of the run still thins.
                if (x - self.last.0).hypot(y - self.last.1) < self.step {
                    self.held = Some(op);
                    continue;
                }
                self.held = None;
                self.measure_from(x, y);
                return Some(op);
            }
            if let Op::Move(x, y) | Op::Cubic([.., x, y]) = op {
                self.measure_from(x, y);
            }
            // Anything else ends the run, so its held Line paints first.
            return match self.held.take() {
                Some(end) => {
                    self.queued = Some(op);
                    Some(end)
                }
                None => Some(op),
            };
        }
    }
}

fn to_screen(local: (f64, f64), origin: (f64, f64), camera: Camera) -> (f64, f64) {
    camera.to_screen((origin.0 + local.0, origin.1 + local.1))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use placemat_core::scene::{Camera, Op, Rect};

    use super::{THIN_STEP_PX, first_run, kept_runs, runs, thin_step, thinned, walk, walk_runs};

    /// A Move to the first point, then a Line through each of the rest.
    fn run(points: &[(f64, f64)]) -> Vec<Op> {
        points
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| {
                if i == 0 {
                    Op::Move(x, y)
                } else {
                    Op::Line(x, y)
                }
            })
            .collect()
    }

    fn kept(ops: &[Op], step: f64) -> Vec<Op> {
        thinned(ops.iter().copied(), step).collect()
    }

    #[test]
    fn the_size_hint_bounds_what_thinning_still_yields() {
        let mut ops = run(&[(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (2.5, 0.0), (2.6, 0.0)]);
        // The Move ends a run whose last Line was held back, so it waits queued behind that
        // Line; the hint is read after each yield, that queued state included.
        ops.push(Op::Move(10.0, 0.0));
        for taken in 0..=kept(&ops, 2.0).len() {
            let mut it = thinned(ops.iter().copied(), 2.0);
            it.by_ref().take(taken).for_each(drop);
            let (low, high) = it.size_hint();
            let left = it.count();
            assert!(low <= left, "taken {taken}: {low} > {left}");
            assert!(
                high.is_some_and(|h| left <= h),
                "taken {taken}: {left} > {high:?}"
            );
        }
    }

    #[test]
    fn the_step_is_one_and_a_half_device_pixels_in_local_units() {
        assert_eq!(THIN_STEP_PX, 1.5, "the design's tolerance");
        assert_eq!(
            thin_step(0.5, 2.0),
            1.5,
            "one device px is one local unit here"
        );
        assert_eq!(thin_step(1.0, 1.0), 1.5, "and here one and a half units");
    }

    #[test]
    fn a_point_within_the_step_of_the_last_kept_one_is_dropped() {
        let ops = run(&[
            (0.0, 0.0),
            (0.5, 0.0),
            (1.0, 0.0),
            (2.5, 0.0),
            (2.6, 0.0),
            (5.0, 0.0),
        ]);
        assert_eq!(
            kept(&ops, 2.0),
            [Op::Move(0.0, 0.0), Op::Line(2.5, 0.0), Op::Line(5.0, 0.0)],
            "0.5, 1.0 and 2.6 lie within 2 of the last kept point"
        );
    }

    #[test]
    fn the_measure_runs_from_the_last_kept_point_not_the_last_seen() {
        let points: Vec<(f64, f64)> = (0..=10).map(|i| (f64::from(i), 0.0)).collect();
        assert_eq!(
            kept(&run(&points), 2.5),
            [
                Op::Move(0.0, 0.0),
                Op::Line(3.0, 0.0),
                Op::Line(6.0, 0.0),
                Op::Line(9.0, 0.0),
                Op::Line(10.0, 0.0)
            ],
            "unit steps creep past 2.5 every third point; the run end stays"
        );
    }

    #[test]
    fn each_run_keeps_its_end_before_a_move_a_cubic_and_the_end() {
        let ops = [
            Op::Move(0.0, 0.0),
            Op::Line(0.1, 0.0),
            Op::Line(0.2, 0.0),
            Op::Move(10.0, 0.0),
            Op::Line(10.1, 0.0),
            Op::Cubic([10.2, 0.0, 10.3, 0.0, 10.4, 0.0]),
            Op::Line(10.5, 0.0),
        ];
        assert_eq!(
            kept(&ops, 1.0),
            [
                Op::Move(0.0, 0.0),
                Op::Line(0.2, 0.0),
                Op::Move(10.0, 0.0),
                Op::Line(10.1, 0.0),
                Op::Cubic([10.2, 0.0, 10.3, 0.0, 10.4, 0.0]),
                Op::Line(10.5, 0.0)
            ],
            "every op that is not a Line passes, and each run's last Line before it"
        );
    }

    #[test]
    fn a_move_and_a_cubic_end_restart_the_measure() {
        let cubic = Op::Cubic([150.0, 0.0, 180.0, 0.0, 200.0, 0.0]);
        let ops = [
            Op::Move(100.0, 0.0),
            Op::Line(100.5, 0.0),
            Op::Line(105.0, 0.0),
            cubic,
            Op::Line(200.5, 0.0),
            Op::Line(210.0, 0.0),
        ];
        assert_eq!(
            kept(&ops, 1.0),
            [
                Op::Move(100.0, 0.0),
                Op::Line(105.0, 0.0),
                cubic,
                Op::Line(210.0, 0.0)
            ],
            "100.5 lies within the step of the move and 200.5 of the cubic's end point"
        );
    }

    #[test]
    fn no_run_is_ever_emptied() {
        for n in 1..50_u32 {
            let points: Vec<(f64, f64)> = (0..=n).map(|i| (f64::from(i) * 0.01, 0.0)).collect();
            let ops = run(&points);
            for step in [1e9, f64::INFINITY] {
                assert_eq!(
                    kept(&ops, step),
                    [ops[0], ops[ops.len() - 1]],
                    "{n} lines at step {step}: the move and the run end"
                );
            }
        }
    }

    #[test]
    fn a_zero_step_keeps_every_op() {
        let ops = run(&[(0.0, 0.0), (0.0, 0.0), (1.0, 1.0), (1.0, 1.0)]);
        assert_eq!(kept(&ops, 0.0), ops, "repeats included");
    }

    #[test]
    fn a_nan_point_is_kept() {
        let ops = run(&[(0.0, 0.0), (f64::NAN, 0.0), (5.0, 0.0)]);
        let out = kept(&ops, 1.0);
        assert_eq!(out.len(), 3, "{out:?}");
        assert!(matches!(out[1], Op::Line(x, _) if x.is_nan()), "{out:?}");
    }

    #[test]
    fn the_points_after_a_nan_are_measured_from_the_last_finite_kept_one() {
        let ops = run(&[
            (0.0, 0.0),
            (f64::NAN, 0.0),
            (0.5, 0.0),
            (1.0, 0.0),
            (5.0, 0.0),
        ]);
        let out = kept(&ops, 2.0);
        assert_eq!(out.len(), 3, "0.5 and 1.0 lie within 2 of 0: {out:?}");
        assert!(matches!(out[1], Op::Line(x, _) if x.is_nan()), "{out:?}");
        assert_eq!(out[2], Op::Line(5.0, 0.0), "{out:?}");
    }

    #[test]
    fn a_dense_large_stroke_paints_within_the_step_of_every_point() {
        // A lissajous of 16,000 points about a quarter unit apart, at zoom 1 on a 2x display.
        let step = thin_step(1.0, 2.0);
        let n = 16_000;
        let points: Vec<(f64, f64)> = (0..n)
            .map(|k| {
                let t = std::f64::consts::TAU * f64::from(k) / f64::from(n);
                (200.0 * (3.0 * t).sin(), 200.0 * (4.0 * t).sin())
            })
            .collect();
        let ops = run(&points);
        let out = kept(&ops, step);
        assert!(
            out.len() * 2 < ops.len(),
            "it thins: {} of {}",
            out.len(),
            ops.len()
        );
        assert_eq!(out.first(), ops.first(), "the start stays");
        assert_eq!(out.last(), ops.last(), "the end stays");
        // The kept ops are a subsequence, and every dropped point lies within the step of
        // the kept point before it, so the painted line strays at most the step.
        let mut at = 0;
        let mut last_kept = points[0];
        for (i, (op, p)) in ops.iter().zip(&points).enumerate() {
            if out.get(at) == Some(op) {
                at += 1;
                last_kept = *p;
            } else {
                let d = (p.0 - last_kept.0).hypot(p.1 - last_kept.1);
                assert!(d < step, "point {i} is {d} from the last kept point");
            }
        }
        assert_eq!(
            at,
            out.len(),
            "every kept op is one of the originals, in order"
        );
    }

    #[test]
    fn runs_number_each_subpath_from_its_move() {
        let cubic = Op::Cubic([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        let ops = [
            Op::Line(1.0, 0.0),
            Op::Line(2.0, 0.0),
            Op::Move(5.0, 5.0),
            Op::Line(6.0, 5.0),
            Op::Move(9.0, 9.0),
            Op::Move(10.0, 10.0),
            cubic,
        ];
        let got: Vec<(u32, Op)> = runs(ops.iter().copied()).collect();
        let want: Vec<(u32, Op)> = [0, 0, 1, 1, 2, 3, 3].into_iter().zip(ops).collect();
        assert_eq!(
            got, want,
            "a draw before any Move is subpath 0; each later Move opens one"
        );
        let led = [Op::Move(0.0, 0.0), Op::Line(1.0, 0.0), Op::Move(2.0, 0.0)];
        let got: Vec<u32> = runs(led.iter().copied()).map(|(i, _)| i).collect();
        assert_eq!(got, [0, 0, 1], "a leading Move opens subpath 0");
        assert_eq!(runs(std::iter::empty()).count(), 0);
    }

    #[test]
    fn walk_runs_walks_the_whole_set_bit_for_bit_and_each_run_alone() {
        let camera = Camera::new((3.25, -2.5), 1.5);
        let origin = (10.0, 20.0);
        let cubic = Op::Cubic([4.0, 1.0, 6.0, -2.0, 8.0, 0.5]);
        let sets: [Vec<Op>; 5] = [
            vec![],
            vec![
                Op::Line(1.0, 0.0),
                cubic,
                Op::Move(5.0, 5.0),
                Op::Line(6.0, 7.0),
            ],
            vec![
                Op::Move(0.0, 0.0),
                Op::Line(3.0, 4.0),
                cubic,
                Op::Move(-9.0, 2.0),
                Op::Move(1.0, 1.0),
                Op::Line(1.5, 1.0),
            ],
            vec![Op::Move(0.1, 0.2), Op::Line(0.3, 0.7), Op::Line(0.35, 0.71)],
            // At step 0.5 a held Line flushes before the Move, which then waits in the queue.
            vec![
                Op::Move(0.0, 0.0),
                Op::Line(0.2, 0.0),
                Op::Line(0.3, 0.0),
                Op::Move(4.0, 0.0),
                Op::Line(4.1, 0.0),
                Op::Line(9.0, 0.0),
            ],
        ];
        for step in [0.0, 0.5] {
            for ops in &sets {
                let thin = || thinned(ops.iter().copied(), step);
                let mut parts = Vec::new();
                let got = walk_runs(ops.iter().copied(), step, origin, camera, 2.0, &mut parts);
                assert_eq!(
                    got,
                    walk(thin(), origin, camera, 2.0),
                    "{ops:?} step {step}"
                );
                let n = runs(thin()).last().map_or(0, |(i, _)| i as usize + 1);
                assert_eq!(parts.len(), n, "{ops:?} step {step}");
                for (i, (start, part)) in parts.iter().enumerate() {
                    let run = runs(thin())
                        .filter(|(j, _)| *j as usize == i)
                        .map(|(_, op)| op);
                    assert_eq!(
                        *part,
                        walk(run, origin, camera, 2.0),
                        "{ops:?} step {step} run {i}"
                    );
                    if i == 0 {
                        assert_eq!(*start, 0, "{ops:?}: the first run opens at the first op");
                    } else {
                        assert!(
                            matches!(ops[*start], Op::Move(..)),
                            "{ops:?}: run {i} opens at a Move"
                        );
                    }
                    let alone = thinned(first_run(ops[*start..].iter().copied()), step);
                    assert_eq!(
                        *part,
                        walk(alone, origin, camera, 2.0),
                        "{ops:?} step {step}: run {i} walked alone from op {start}"
                    );
                }
                let union = parts.iter().filter_map(|(_, p)| p.bounds).reduce(|a, b| {
                    Rect::new(
                        a.x0.min(b.x0),
                        a.y0.min(b.y0),
                        a.x1.max(b.x1),
                        a.y1.max(b.y1),
                    )
                });
                assert_eq!(
                    union, got.bounds,
                    "{ops:?}: the parts cover exactly the whole box"
                );
            }
        }
    }

    /// `ops` from `start`, counting every op read into `pulled`.
    fn counted<'a>(
        ops: &'a [Op],
        start: usize,
        pulled: &'a Cell<usize>,
    ) -> impl Iterator<Item = Op> + 'a {
        ops[start.min(ops.len())..]
            .iter()
            .copied()
            .inspect(move |_| pulled.set(pulled.get() + 1))
    }

    #[test]
    fn kept_runs_read_only_the_kept_runs_and_thin_each_as_the_whole_set_does() {
        // 1000 runs of a Move and three Lines; runs 7 and 900 are kept.
        let ops: Vec<Op> = (0..1000_u32)
            .flat_map(|i| {
                let y = f64::from(i);
                [
                    Op::Move(0.0, y),
                    Op::Line(0.2, y),
                    Op::Line(5.0, y),
                    Op::Line(5.1, y),
                ]
            })
            .collect();
        let (kept, starts) = ([7_u32, 900], [28_u32, 3600]);
        for step in [0.0, 0.5] {
            let pulled = Cell::new(0);
            let got: Vec<Op> = kept_runs(|s| counted(&ops, s, &pulled), &starts, step).collect();
            let want: Vec<Op> = runs(thinned(ops.iter().copied(), step))
                .filter(|(i, _)| kept.contains(i))
                .map(|(_, op)| op)
                .collect();
            assert_eq!(got, want, "step {step}");
            assert!(
                pulled.get() <= 2 * (4 + 1),
                "step {step}: read {} ops for two runs of four",
                pulled.get()
            );
        }
    }
}
