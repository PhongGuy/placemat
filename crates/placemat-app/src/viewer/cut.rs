//! One fill set's lines cut to the canvas, so that a hatched shape far larger than the canvas
//! costs what shows of it and not what it is. Curves are flattened first, as the whole fill's
//! price counts them; what is left of each line is an open polyline.

use gpui_kit::Path;
use placemat_core::scene::{Op, OpSet, Rect, round_caps};

use crate::viewer::budget::{
    CULL_PX, PathCost, cut_cost, cut_line_shade, cut_slot_shade, stroke_curves, stroke_l1,
};
use crate::viewer::outline::{Placing, Seg, Sink};
use crate::viewer::paint::cubic_lines;

/// The least longer side, in logical px, of a segment sure to become curves and of a butt-capped
/// piece worth keeping: far over the 1/8192 px under which tiny-skia drops a line, and over f32
/// rounding anywhere on a canvas.
const FLOOR_PX: f32 = 1.0 / 64.0;

/// How a fill's lines are stroked, and the view they are cut for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pen {
    /// The stroke's width in logical px.
    pub(crate) width: f32,
    /// Logical px per local unit.
    pub(crate) zoom: f64,
    /// Device px per logical px.
    pub(crate) scale: f64,
}

/// One fill set's lines inside the canvas's window, as open polylines.
#[derive(Debug)]
pub(crate) struct Cut {
    /// Logical px from `corner`, so they stay small however far off the item's anchor is.
    points: Vec<(f32, f32)>,
    /// Where each piece opens in `points`, ascending.
    starts: Vec<usize>,
    /// The window's top left, in logical px from the item's anchor.
    corner: (f64, f64),
    pen: Pen,
    /// Segments long enough to be sure of two curves each.
    sure: u64,
    /// The centre lines' L1 length, device px.
    l1: f64,
    /// The kept pieces' centre lines' box, device px from the item's anchor; None when empty.
    rel: Option<Rect>,
    /// The same for the piece being added.
    piece: Option<Rect>,
    /// The piece's share of `sure`.
    piece_sure: u64,
}

impl Cut {
    /// The parts of `set`'s lines, stroked by `pen`, that can show inside `clip`: the canvas in
    /// device px, on which the item's origin is at `anchor`.
    pub(crate) fn new(set: &OpSet, pen: Pen, anchor: (f64, f64), clip: Rect) -> Self {
        let win = window(clip, anchor, pen);
        let mut cut = Self {
            points: Vec::new(),
            starts: Vec::new(),
            corner: (win.x0 / pen.scale, win.y0 / pen.scale),
            pen,
            sure: 0,
            l1: 0.0,
            rel: None,
            piece: None,
            piece_sure: 0,
        };
        let k = pen.zoom * pen.scale;
        let device = |p: (f64, f64)| ((set.at.0 + p.0) * k, (set.at.1 + p.1) * k);
        // `last` is where the pen is, in local units; `open` whether the piece being added
        // reaches it.
        let (mut last, mut open) = ((0.0, 0.0), false);
        for op in set.ops() {
            match op {
                Op::Move(x, y) => {
                    last = (x, y);
                    open = false;
                }
                Op::Line(x, y) => {
                    open = cut.segment(device(last), device((x, y)), win, open);
                    last = (x, y);
                }
                Op::Cubic([ax, ay, bx, by, x, y]) => {
                    let ctrl = [(ax, ay), (bx, by), (x, y)];
                    let p = [last, ctrl[0], ctrl[1], ctrl[2]].map(device);
                    if misses(p, win) {
                        open = false;
                    } else {
                        let lines = cubic_lines(last, ctrl, pen.zoom, pen.scale);
                        let mut from = p[0];
                        for i in 1..=lines {
                            // The last line ends on the end point itself, so the next op joins it.
                            let to = if i == lines {
                                p[3]
                            } else {
                                cubic_at(p, f64::from(i) / f64::from(lines))
                            };
                            open = cut.segment(from, to, win, open);
                            from = to;
                        }
                    }
                    last = (x, y);
                }
                _ => {}
            }
        }
        cut.close();
        cut
    }

    /// How many open polylines the cut holds.
    pub(crate) fn pieces(&self) -> u64 {
        self.starts.len() as u64
    }

    /// How many line segments the pieces hold together.
    pub(crate) fn segments(&self) -> u64 {
        // Each piece has one point more than it has segments.
        (self.points.len() - self.starts.len()) as u64
    }

    /// The most and the fewest curves the stroked cut can become.
    pub(crate) fn curves(&self) -> (u64, u64) {
        let most = stroke_curves(self.segments(), self.pieces(), 0.0, self.pen.width);
        (most, 2 * self.sure)
    }

    /// The box of the stroked pieces in device px with the item at `anchor`: their centre lines'
    /// box grown by half a line. None when nothing is left.
    pub(crate) fn bounds(&self, anchor: (f64, f64)) -> Option<Rect> {
        let half = f64::from(self.pen.width) / 2.0 * self.pen.scale;
        self.rel.map(|r| {
            Rect::new(
                r.x0 + anchor.0 - half,
                r.y0 + anchor.1 - half,
                r.x1 + anchor.0 + half,
                r.y1 + anchor.1 + half,
            )
        })
    }

    /// The L1 length of the stroked pieces' outlines in device px, for their price.
    pub(crate) fn outline_l1(&self) -> f64 {
        let width = f64::from(self.pen.width) * self.pen.scale;
        let round = round_caps(self.pen.width);
        stroke_l1(self.l1, width, self.segments(), self.pieces(), 0.0, round)
    }

    /// The price of painting the cut under `clip` with the item at `anchor`, both device px;
    /// nothing when it is empty, [`PathCost::MAX`] when a value is not finite.
    pub(crate) fn cost(&self, anchor: (f64, f64), clip: Rect) -> PathCost {
        let Some(bounds) = self.bounds(anchor) else {
            return PathCost::new(0, 0);
        };
        let (most, fewest) = self.curves();
        cut_cost(most, fewest, bounds, self.outline_l1(), clip)
    }

    /// What painting it at `anchor` under `clip`, both device px, charges the free slot; 0 when it
    /// is empty.
    pub(crate) fn slot_shade(&self, anchor: (f64, f64), clip: Rect) -> u64 {
        let (most, fewest) = self.curves();
        self.bounds(anchor).map_or(0, |b| {
            cut_slot_shade(most, fewest, b, self.outline_l1(), clip)
        })
    }

    /// The [`cut_line_shade`] of painting it at `anchor`, device px; 0 when it is empty.
    pub(crate) fn slot_line(&self, anchor: (f64, f64)) -> u64 {
        let (most, fewest) = self.curves();
        self.bounds(anchor).map_or(0, |b| {
            cut_line_shade(most, fewest, b.width(), b.height(), self.outline_l1())
        })
    }

    /// The pieces stroked by GPUI with the item at `anchor`, device px, on a canvas whose top
    /// left is at `canvas` in the window, logical px. None when nothing is left or a placed
    /// point is not finite.
    pub(crate) fn place(&self, anchor: (f64, f64), canvas: (f32, f32)) -> Option<Path> {
        if self.starts.is_empty() {
            return None;
        }
        // The anchor and the corner can both be huge and cancel, so they are summed in f64.
        let at = |canvas: f32, anchor: f64, corner: f64| {
            (f64::from(canvas) + (anchor / self.pen.scale + corner)) as f32
        };
        let offset = (
            at(canvas.0, anchor.0, self.corner.0),
            at(canvas.1, anchor.1, self.corner.1),
        );
        let mut placing = Placing::stroke(self.pen.width, None, offset)?;
        let mut starts = self.starts.iter().peekable();
        for (i, &(x, y)) in self.points.iter().enumerate() {
            let seg = if starts.next_if(|start| **start == i).is_some() {
                Seg::Move(x, y)
            } else {
                Seg::Line(x, y)
            };
            if !placing.seg(seg) {
                break;
            }
        }
        placing.finish()
    }

    /// Adds the part of `a` to `b` inside `win`; true when it reaches `b`, so the next segment
    /// goes on from it.
    fn segment(&mut self, a: (f64, f64), b: (f64, f64), win: Rect, open: bool) -> bool {
        let Some((t0, t1)) = clip_line(a, b, win) else {
            return false;
        };
        let on = |t: f64| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        let from = if t0 == 0.0 { a } else { on(t0) };
        let to = if t1 == 1.0 { b } else { on(t1) };
        if !open || t0 > 0.0 {
            self.close();
            self.starts.push(self.points.len());
            self.point(from);
        }
        let before = self.points.last().copied();
        self.point(to);
        if let (Some(p), Some(q)) = (before, self.points.last()) {
            let long = (q.0 - p.0).abs().max((q.1 - p.1).abs()) >= FLOOR_PX;
            self.piece_sure += u64::from(long);
        }
        self.l1 += (to.0 - from.0).abs() + (to.1 - from.1).abs();
        t1 == 1.0
    }

    /// Keeps `p`, device px from the item's anchor.
    fn point(&mut self, p: (f64, f64)) {
        self.points.push((
            (p.0 / self.pen.scale - self.corner.0) as f32,
            (p.1 / self.pen.scale - self.corner.1) as f32,
        ));
        let at = Rect::new(p.0, p.1, p.0, p.1);
        self.piece = Some(self.piece.map_or(at, |r| r.union(&at)));
    }

    /// Ends the piece being added. With butt caps a speck is dropped: the stroker may draw nothing
    /// for it, and the price would assume a wider box than GPUI sizes. A round cap always draws a
    /// dot, so there every piece stays.
    fn close(&mut self) {
        let Some(piece) = self.piece.take() else {
            return;
        };
        let sure = std::mem::take(&mut self.piece_sure);
        let floor = f64::from(FLOOR_PX) * self.pen.scale;
        if !round_caps(self.pen.width) && piece.width().max(piece.height()) < floor {
            if let Some(start) = self.starts.pop() {
                self.points.truncate(start);
            }
        } else {
            self.sure += sure;
            self.rel = Some(self.rel.map_or(piece, |r| r.union(&piece)));
        }
    }
}

/// The canvas `clip` relative to an item anchored at `anchor`, both device px, grown on each
/// side so that the end of a line `pen` cuts at it paints nothing on the canvas.
fn window(clip: Rect, anchor: (f64, f64), pen: Pen) -> Rect {
    let grow = f64::from(pen.width) / 2.0 * pen.scale + CULL_PX;
    Rect::new(
        clip.x0 - anchor.0 - grow,
        clip.y0 - anchor.1 - grow,
        clip.x1 - anchor.0 + grow,
        clip.y1 - anchor.1 + grow,
    )
}

/// Whether the cubic with control points `p` certainly misses `win`: its box does, or `win` lies
/// wholly to one side of the band the points span across the chord.
fn misses(p: [(f64, f64); 4], win: Rect) -> bool {
    let all = |f: &dyn Fn((f64, f64)) -> bool| p.iter().all(|q| f(*q));
    if all(&|q| q.0 < win.x0)
        || all(&|q| q.0 > win.x1)
        || all(&|q| q.1 < win.y0)
        || all(&|q| q.1 > win.y1)
    {
        return true;
    }
    // A long diagonal's box covers the canvas even when the line passes far from it.
    let (nx, ny) = (p[0].1 - p[3].1, p[3].0 - p[0].0);
    let side = |q: (f64, f64)| (q.0 - p[0].0) * nx + (q.1 - p[0].1) * ny;
    let (s1, s2) = (side(p[1]), side(p[2]));
    let (lo, hi) = (s1.min(s2).min(0.0), s1.max(s2).max(0.0));
    let corners = [
        side((win.x0, win.y0)),
        side((win.x1, win.y0)),
        side((win.x0, win.y1)),
        side((win.x1, win.y1)),
    ];
    corners.iter().all(|c| *c < lo) || corners.iter().all(|c| *c > hi)
}

/// The point at `t` along the cubic with control points `p`.
fn cubic_at(p: [(f64, f64); 4], t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    let axis = |f: fn((f64, f64)) -> f64| p.iter().zip(w).map(|(q, k)| f(*q) * k).sum();
    (axis(|q| q.0), axis(|q| q.1))
}

/// Where the segment from `a` to `b` enters and leaves `r`, as parameters from 0 to 1; None when
/// no part of it is inside.
fn clip_line(a: (f64, f64), b: (f64, f64), r: Rect) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for (from, d, lo, hi) in [(a.0, b.0 - a.0, r.x0, r.x1), (a.1, b.1 - a.1, r.y0, r.y1)] {
        if d == 0.0 {
            if from < lo || from > hi {
                return None;
            }
            continue;
        }
        let (x, y) = ((lo - from) / d, (hi - from) / d);
        t0 = t0.max(x.min(y));
        t1 = t1.min(x.max(y));
    }
    (t0 < t1).then_some((t0, t1))
}

#[cfg(test)]
mod tests {
    use placemat_core::scene::SetKind;
    use proptest::prelude::{ProptestConfig, prop_assert, prop_assert_eq, proptest};

    use super::*;

    /// A canvas of 200 x 100 device px at scale 1.
    fn canvas() -> Rect {
        Rect::new(0.0, 0.0, 200.0, 100.0)
    }

    /// Lines 2 px wide at zoom 1, scale 1: the window ends `EDGE` px off the canvas.
    const PEN: Pen = Pen {
        width: 2.0,
        zoom: 1.0,
        scale: 1.0,
    };
    const EDGE: f64 = 1.0 + CULL_PX;

    fn cut_of(ops: Vec<Op>) -> Cut {
        Cut::new(&OpSet::new(SetKind::Sketch, ops), PEN, (0.0, 0.0), canvas())
    }

    /// The kept pieces in device px from the item's anchor.
    fn pieces(cut: &Cut) -> Vec<Vec<(f64, f64)>> {
        let ends = cut.starts.iter().skip(1).copied().chain([cut.points.len()]);
        let at = |p: &(f32, f32)| {
            (
                (f64::from(p.0) + cut.corner.0) * cut.pen.scale,
                (f64::from(p.1) + cut.corner.1) * cut.pen.scale,
            )
        };
        cut.starts
            .iter()
            .zip(ends)
            .map(|(&from, to)| cut.points[from..to].iter().map(at).collect())
            .collect()
    }

    fn assert_near(got: &[Vec<(f64, f64)>], want: &[Vec<(f64, f64)>]) {
        let near = |a: &(f64, f64), b: &(f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) < 1e-3;
        let same = got.len() == want.len()
            && got
                .iter()
                .zip(want)
                .all(|(g, w)| g.len() == w.len() && g.iter().zip(w).all(|(a, b)| near(a, b)));
        assert!(same, "{got:?} is not {want:?}");
    }

    #[test]
    fn a_line_is_cut_where_its_cap_can_not_show() {
        let cut = cut_of(vec![Op::Move(-500.0, 50.0), Op::Line(500.0, 50.0)]);
        assert_near(&pieces(&cut), &[vec![(-EDGE, 50.0), (200.0 + EDGE, 50.0)]]);
        assert_eq!((cut.pieces(), cut.segments()), (1, 1));
        // One segment: five curves and three for the open ends at most, two for certain.
        assert_eq!(cut.curves(), (8, 2));
        let bounds = cut.bounds((0.0, 0.0)).unwrap();
        assert!((bounds.x0 - (-EDGE - 1.0)).abs() < 1e-3, "{bounds:?}");
        assert!((bounds.y1 - 51.0).abs() < 1e-3, "{bounds:?}");
    }

    #[test]
    fn lines_inside_stay_one_piece() {
        let ops = vec![
            Op::Move(10.0, 10.0),
            Op::Line(50.0, 10.0),
            Op::Line(50.0, 60.0),
        ];
        let cut = cut_of(ops);
        assert_near(
            &pieces(&cut),
            &[vec![(10.0, 10.0), (50.0, 10.0), (50.0, 60.0)]],
        );
    }

    #[test]
    fn a_curve_that_leaves_and_comes_back_is_two_pieces() {
        // Down out of the canvas's bottom and up again.
        let cut = cut_of(vec![
            Op::Move(50.0, 50.0),
            Op::Cubic([50.0, 300.0, 150.0, 300.0, 150.0, 50.0]),
        ]);
        let pieces = pieces(&cut);
        assert_eq!(pieces.len(), 2, "{pieces:?}");
        let (first, second) = (&pieces[0], &pieces[1]);
        assert_near(&[vec![first[0]]], &[vec![(50.0, 50.0)]]);
        assert_near(&[vec![*second.last().unwrap()]], &[vec![(150.0, 50.0)]]);
        for end in [first.last().unwrap(), &second[0]] {
            assert!((end.1 - (100.0 + EDGE)).abs() < 1e-3, "{end:?}");
        }
    }

    #[test]
    fn a_diagonal_whose_box_covers_the_canvas_but_which_passes_it_is_left_out() {
        let ops = vec![
            Op::Move(-1000.0, 900.0),
            Op::Cubic([-500.0, 1390.0, 0.0, 1910.0, 500.0, 2400.0]),
            Op::Move(-3000.0, 0.0),
            Op::Cubic([-1000.0, 1990.0, 1000.0, 4010.0, 3000.0, 6000.0]),
        ];
        let cut = cut_of(ops);
        assert_eq!((cut.pieces(), cut.segments()), (0, 0));
        assert!(cut.place((0.0, 0.0), (0.0, 0.0)).is_none());
        assert!(cut.bounds((0.0, 0.0)).is_none());
    }

    #[test]
    fn a_segment_the_stroker_may_drop_is_not_in_the_floor() {
        let cut = cut_of(vec![
            Op::Move(10.0, 10.0),
            Op::Line(10.0001, 10.0),
            Op::Line(60.0, 60.0),
        ]);
        assert_eq!(cut.segments(), 2);
        assert_eq!(cut.curves(), (5 * 2 + 3, 2), "one segment is certain");
    }

    #[test]
    fn a_butt_capped_speck_is_dropped_and_leaves_the_box_alone() {
        assert!(!round_caps(PEN.width));
        // The stroker may drop the speck, and GPUI would then size its cells for the line alone.
        let speck = [Op::Move(190.0, 90.0), Op::Line(190.01, 90.0)];
        let line = [Op::Move(10.0, 10.0), Op::Line(20.0, 10.0)];
        for ops in [[speck, line].concat(), [line, speck].concat()] {
            let cut = cut_of(ops);
            assert_near(&pieces(&cut), &[vec![(10.0, 10.0), (20.0, 10.0)]]);
            let bounds = cut.bounds((0.0, 0.0)).unwrap();
            assert!((bounds.x1 - 21.0).abs() < 1e-3, "{bounds:?}");
        }
        let alone = cut_of(speck.to_vec());
        assert!(alone.bounds((0.0, 0.0)).is_none());
    }

    #[test]
    fn a_round_capped_speck_is_kept_since_it_draws_a_dot() {
        let pen = Pen { width: 15.0, ..PEN };
        assert!(round_caps(pen.width));
        let ops = vec![Op::Move(190.0, 90.0), Op::Line(190.01, 90.0)];
        let cut = Cut::new(&OpSet::new(SetKind::Sketch, ops), pen, (0.0, 0.0), canvas());
        assert_eq!((cut.pieces(), cut.segments()), (1, 1));
        assert_eq!(cut.curves().1, 0, "its one segment is not certain");
        let bounds = cut.bounds((0.0, 0.0)).unwrap();
        assert!(
            (bounds.x0 - 182.5).abs() < 1e-3 && (bounds.y1 - 97.5).abs() < 1e-3,
            "{bounds:?}"
        );
    }

    #[test]
    fn a_long_run_of_short_segments_is_kept() {
        // A hundred steps of a hundredth of a pixel: none is certain, but the piece shows.
        let steps = (1..=100).map(|i| Op::Line(50.0 + f64::from(i) / 100.0, 50.0));
        let cut = cut_of(std::iter::once(Op::Move(50.0, 50.0)).chain(steps).collect());
        assert_eq!((cut.pieces(), cut.segments()), (1, 100));
        assert_eq!(cut.curves().1, 0);
        let bounds = cut.bounds((0.0, 0.0)).unwrap();
        assert!((bounds.width() - 3.0).abs() < 1e-3, "{bounds:?}");
    }

    #[test]
    fn a_line_far_from_its_items_anchor_is_kept_to_a_thousandth_of_a_pixel() {
        // The far corner of a box 2^24 units wide at zoom 30, scale 2: 1e9 device px away, where
        // f32 steps by 64 px.
        let far = f64::from(1 << 24);
        let pen = Pen {
            width: 2.0,
            zoom: 30.0,
            scale: 2.0,
        };
        let set = OpSet::new(
            SetKind::Sketch,
            vec![Op::Move(far - 1.0, far - 1.0), Op::Line(far, far)],
        );
        let anchor = (-far * 60.0 + 100.0, -far * 60.0 + 80.0);
        let cut = Cut::new(&set, pen, anchor, canvas());
        let on: Vec<Vec<(f64, f64)>> = pieces(&cut)
            .iter()
            .map(|p| p.iter().map(|q| (q.0 + anchor.0, q.1 + anchor.1)).collect())
            .collect();
        assert_near(&on, &[vec![(40.0, 20.0), (100.0, 80.0)]]);
        assert!(cut.place(anchor, (0.0, 0.0)).is_some());
    }

    #[test]
    fn a_placed_line_lands_at_its_set_its_anchor_and_the_canvas_together() {
        let mut set = OpSet::new(
            SetKind::Sketch,
            vec![Op::Move(10.0, 10.0), Op::Line(50.0, 10.0)],
        );
        set.at = (30.0, 20.0);
        let pen = Pen { scale: 2.0, ..PEN };
        let anchor = (8.0, 4.0);
        let cut = Cut::new(&set, pen, anchor, canvas());
        let placed = cut.place(anchor, (100.0, 40.0)).unwrap();
        // Logical px: the canvas at 100, the anchor at 8 / 2, the set at 30 and the line from 10;
        // down, 40, 4 / 2, 20 and 10. Every value is exact in f32, so the paths are equal.
        let mut want = Placing::stroke(pen.width, None, (0.0, 0.0)).unwrap();
        want.seg(Seg::Move(144.0, 72.0));
        want.seg(Seg::Line(184.0, 72.0));
        let want = want.finish().unwrap();
        assert_eq!(format!("{placed:?}"), format!("{want:?}"));
    }

    #[test]
    fn an_anchor_that_is_not_finite_places_nothing() {
        let ops = vec![
            Op::Move(10.0, 10.0),
            Op::Line(50.0, 10.0),
            Op::Cubic([60.0, 20.0, 70.0, 40.0, 80.0, 90.0]),
        ];
        let set = OpSet::new(SetKind::Sketch, ops);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for anchor in [(bad, 0.0), (0.0, bad), (bad, bad)] {
                let cut = Cut::new(&set, PEN, anchor, canvas());
                assert!(cut.place(anchor, (0.0, 0.0)).is_none(), "{anchor:?}");
            }
        }
    }

    #[test]
    fn a_cut_with_no_line_on_the_canvas_costs_nothing() {
        let cut = cut_of(vec![Op::Move(10.0, 300.0), Op::Line(90.0, 300.0)]);
        assert_eq!(cut.cost((0.0, 0.0), canvas()), PathCost::new(0, 0));
    }

    #[test]
    fn a_visible_lines_curves_outline_and_price_match_the_hand_count() {
        // Two segments in one piece, with round caps: only then do segments and pieces weigh
        // differently in the outline. The line is 6 device px wide, from (40, 40) to (240, 240).
        let ops = vec![
            Op::Move(20.0, 20.0),
            Op::Line(70.0, 70.0),
            Op::Line(120.0, 120.0),
        ];
        let pen = Pen {
            width: 3.0,
            zoom: 1.0,
            scale: 2.0,
        };
        let clip = Rect::new(0.0, 0.0, 1000.0, 1000.0);
        let cut = Cut::new(&OpSet::new(SetKind::Sketch, ops), pen, (0.0, 0.0), clip);
        // Five curves a segment, eight a cap and one to close; two a segment for certain.
        assert_eq!(cut.curves(), (5 * 2 + 2 * 8 + 1, 2 * 2));
        // Both sides of 400 px, then three widths a segment and four for the piece's ends.
        assert_eq!(cut.outline_l1(), 2.0 * 400.0 + 6.0 * (3.0 * 2.0 + 4.0));
        // GPUI's own cost is least at 32 px: (27 + 860 / 32) (320 + 512) + 49 * 95. Four certain
        // curves let it pick up to 128 px, where that cost bounds the shade; 210 x 210 shows.
        let own = 49_479;
        let shade = 2 * own + 2 * 27 * 128 * 128 + 210 * 210;
        // At 16 px: 3 * 27 listings and 860 / 16 crossings, in 14 x 14 tiles.
        let bytes = 112 + 40 * (81 + 54) + 56 * 14 * 14;
        assert_eq!(cut.cost((0.0, 0.0), clip), PathCost::new(bytes, shade));
    }

    #[test]
    fn an_anchor_that_is_not_finite_prices_at_the_maximum_and_paints_nothing() {
        let set = OpSet::new(
            SetKind::Sketch,
            vec![Op::Move(0.0, 0.0), Op::Line(9.0, 9.0)],
        );
        for x in [f64::NAN, f64::INFINITY] {
            let cut = Cut::new(&set, PEN, (x, 0.0), canvas());
            let cost = cut.cost((x, 0.0), canvas());
            let nothing = cut.segments() == 0 && cost == PathCost::new(0, 0);
            assert!(nothing || cost == PathCost::MAX, "{x}: {cost:?}");
            assert!(cut.place((x, 0.0), (0.0, 0.0)).is_none(), "{x}");
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(4096))]
        /// The reject tests only save time: a rejected curve has no part inside.
        #[test]
        fn a_rejected_curve_never_reaches_the_window(
            p in proptest::array::uniform8(-600.0_f64..800.0),
        ) {
            let p = [(p[0], p[1]), (p[2], p[3]), (p[4], p[5]), (p[6], p[7])];
            let win = Rect::new(0.0, 0.0, 200.0, 100.0);
            let mut from = p[0];
            let mut reached = false;
            for i in 1..=64 {
                let to = cubic_at(p, f64::from(i) / 64.0);
                reached |= clip_line(from, to, win).is_some();
                from = to;
            }
            prop_assert!(!(reached && misses(p, win)), "{p:?}");
        }

        /// What is kept lies inside the window and on the line.
        #[test]
        fn what_is_kept_lies_inside_and_on_the_line(
            ax in -600.0_f64..800.0, ay in -600.0_f64..800.0,
            bx in -600.0_f64..800.0, by in -600.0_f64..800.0,
        ) {
            let win = Rect::new(0.0, 0.0, 200.0, 100.0);
            let on = |t: f64| (ax + (bx - ax) * t, ay + (by - ay) * t);
            let inside = |p: (f64, f64), by: f64| {
                p.0 > win.x0 - by && p.0 < win.x1 + by && p.1 > win.y0 - by && p.1 < win.y1 + by
            };
            let kept = clip_line((ax, ay), (bx, by), win);
            for i in 0..=100 {
                let t = f64::from(i) / 100.0;
                let within = kept.is_some_and(|(t0, t1)| t0 <= t && t <= t1);
                if within {
                    prop_assert!(inside(on(t), 1e-9), "kept {t} of {kept:?}");
                }
                if inside(on(t), -1e-9) {
                    prop_assert_eq!(within, true, "lost {} of {:?}", t, kept);
                }
            }
        }
    }
}
