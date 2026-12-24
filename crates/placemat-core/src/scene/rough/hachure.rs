//! Hachure, cross-hatch and zigzag fills, ported from roughr 0.14.0 (MIT; filler/
//! scan_line_hachure.rs, hatch_filler.rs, zig_zag_filler.rs), with three differences. An edge
//! joining the active table is advanced to the current scan line, so every line ends on the
//! shape's edge; cross-hatch's second pass cuts the original polygon, not roughr's copy
//! rotated there and back; and zigzag rows are clipped to the polygon.

use std::cmp::Ordering;

use roughr::Point2D;
use roughr::core::{FillStyle, Op, OpSet, OpSetType, Options};
use roughr::geometry::{Line, rotate_lines, rotate_points};
use roughr::renderer::double_line_fill_ops;

use super::coord::Coord;

/// roughr's fill set for `polygon` in `o`'s line style, drawn on `o`'s random stream: zigzag,
/// cross-hatch as two passes at the angle and the angle plus 90, else hachure.
pub(crate) fn fill<F: Coord>(polygon: &[Point2D<F>], o: &mut Options) -> OpSet<F> {
    let ops = match o.fill_style {
        Some(FillStyle::ZigZag) => zigzag(polygon, o),
        Some(FillStyle::CrossHatch) => {
            let mut ops = hachure(polygon, o);
            o.set_hachure_angle(o.hachure_angle.map(|a| a + 90.0));
            ops.extend(hachure(polygon, o));
            ops
        }
        _ => hachure(polygon, o),
    };
    OpSet {
        op_set_type: OpSetType::FillSketch,
        ops,
        size: None,
        path: None,
    }
}

fn hachure<F: Coord>(polygon: &[Point2D<F>], o: &mut Options) -> Vec<Op<F>> {
    let mut gap = o.hachure_gap.unwrap_or(0.0);
    if gap < 0.0 {
        gap = o.stroke_width.unwrap_or(0.0) * 4.0;
    }
    let gap = F::of(f64::from(gap));
    let lines = lines(polygon, gap, o.hachure_angle.unwrap_or(0.0));
    render(&lines, o)
}

/// Each hachure line becomes two, from either side of its start half a gap across the angle
/// back to its end.
fn zigzag<F: Coord>(polygon: &[Point2D<F>], o: &mut Options) -> Vec<Op<F>> {
    let mut gap = o.hachure_gap.unwrap_or(-1.0);
    if gap < 0.0 {
        gap = o.stroke_width.unwrap_or(1.0) * 4.0;
    }
    let gap = F::of(f64::from(gap));
    let lines = zigzag_lines(polygon, gap, o.hachure_angle.unwrap_or(0.0));
    render(&lines, o)
}

/// The zigzag's lines across `polygon`, `gap` apart (at least 0.1) at `angle` degrees.
/// Each row's start is pushed off the edge, so every row is cut back to the polygon.
fn zigzag_lines<F: Coord>(polygon: &[Point2D<F>], gap: F, angle: f32) -> Vec<Line<F>> {
    let rows = rows(polygon, gap, angle);
    if rows.is_empty() {
        return rows;
    }
    let edges = Edges::new(polygon, gap, angle);
    rows.iter().flat_map(|l| clip(l, &edges)).collect()
}

/// A closed polygon's edges, filed by where they lie across the zigzag's rows and by height, so
/// cutting a row looks only at the edges near it: a large ellipse has thousands.
struct Edges<F> {
    all: Vec<(Point2D<F>, Point2D<F>)>,
    /// The unit vector across the rows.
    across: (f64, f64),
    /// How far past a row's own reach to look, which rounding never spans.
    slack: f64,
    rows: Bands,
    heights: Bands,
}

impl<F: Coord> Edges<F> {
    /// The edges of `polygon`, to be cut by rows about `gap` apart at `angle` degrees.
    fn new(polygon: &[Point2D<F>], gap: F, angle: f32) -> Self {
        let ends = polygon.iter().cycle().skip(1);
        let all: Vec<_> = polygon.iter().zip(ends).map(|(&a, &b)| (a, b)).collect();
        let (sin, cos) = f64::from(angle).to_radians().sin_cos();
        let across = (cos, -sin);
        let spans = |of: &dyn Fn(Point2D<F>) -> f64| {
            Bands::new(all.iter().map(|&(a, b)| ordered(of(a), of(b))).collect())
        };
        let rows = spans(&|p| along(p, across));
        let heights = spans(&|p| p.y.into());
        Self {
            all,
            across,
            slack: gap.into() / 8.0,
            rows,
            heights,
        }
    }

    /// Every edge `line` can cross, each once, and perhaps some it cannot.
    fn near(&self, line: &Line<F>) -> impl Iterator<Item = (Point2D<F>, Point2D<F>)> {
        let (lo, hi) = ordered(
            along(line.start_point, self.across),
            along(line.end_point, self.across),
        );
        let found = self.rows.meeting(lo - self.slack, hi + self.slack);
        found.filter_map(|i| self.all.get(i).copied())
    }

    /// Every edge the level line at `y` crosses, each once, and perhaps some it does not.
    fn level(&self, y: F) -> impl Iterator<Item = (Point2D<F>, Point2D<F>)> {
        let found = self.heights.meeting(y.into(), y.into());
        found.filter_map(|i| self.all.get(i).copied())
    }
}

/// How far `p` lies along the unit vector `v`.
fn along<F: Coord>(p: Point2D<F>, v: (f64, f64)) -> f64 {
    p.x.into() * v.0 + p.y.into() * v.1
}

fn ordered(a: f64, b: f64) -> (f64, f64) {
    (a.min(b), a.max(b))
}

/// Spans on a line, filed under equal bands of it, as many as there are spans.
struct Bands {
    lo: f64,
    height: f64,
    /// Each band's spans by index, with the first band the span is filed under.
    bands: Vec<Vec<(usize, usize)>>,
}

impl Bands {
    fn new(spans: Vec<(f64, f64)>) -> Self {
        let lo = spans.iter().fold(f64::INFINITY, |m, s| m.min(s.0));
        let hi = spans.iter().fold(f64::NEG_INFINITY, |m, s| m.max(s.1));
        let mut filed = Self {
            lo,
            height: (hi - lo) / spans.len() as f64,
            bands: vec![Vec::new(); spans.len()],
        };
        for (i, (from, to)) in spans.into_iter().enumerate() {
            let (first, last) = (filed.band(from), filed.band(to));
            for band in filed.bands.iter_mut().take(last + 1).skip(first) {
                band.push((i, first));
            }
        }
        filed
    }

    /// The band `v` falls in, the nearest one for a `v` past the ends. It never falls as `v`
    /// rises, so spans that meet always share a band.
    fn band(&self, v: f64) -> usize {
        // The cast sends a NaN, from bands of no height, to the first band.
        (((v - self.lo) / self.height) as usize).min(self.bands.len().saturating_sub(1))
    }

    /// The index of every span that meets `from..=to`, each once, and perhaps some near it.
    fn meeting(&self, from: f64, to: f64) -> impl Iterator<Item = usize> {
        let (first, last) = (self.band(from), self.band(to));
        let bands = self.bands.iter().enumerate().take(last + 1).skip(first);
        // A span filed under several of these bands counts in the first of them alone.
        bands.flat_map(move |(at, band)| {
            let new = band
                .iter()
                .filter(move |&&(_, start)| at == start.max(first));
            new.map(|&(i, _)| i)
        })
    }
}

/// The parts of `line` inside the polygon of `edges` (even-odd). The line is cut where it crosses an edge
/// away from its own ends, and each run of pieces whose midpoints lie inside is kept whole, so
/// a line already inside comes back unchanged.
fn clip<F: Coord>(line: &Line<F>, edges: &Edges<F>) -> Vec<Line<F>> {
    let (s, e) = (line.start_point, line.end_point);
    let d = e - s;
    let len = d.length();
    if !len.is_finite() || len == F::zero() {
        return Vec::new();
    }
    // Crossings within a hair of an end are the end resting on the edge, not a cut.
    let near = F::of(f64::from(1e-4_f32)) / len;
    let mut cuts = vec![F::zero(), F::one()];
    for (a, b) in edges.near(line) {
        let edge = b - a;
        let denom = d.cross(edge);
        if denom == F::zero() {
            continue;
        }
        let (t, u) = ((a - s).cross(edge) / denom, (a - s).cross(d) / denom);
        if u >= F::zero() && u <= F::one() && t > near && t < F::one() - near {
            cuts.push(t);
        }
    }
    cuts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let at = |t: F| if t <= F::zero() { s } else { s + d * t };
    let mut kept = Vec::new();
    let mut run: Option<F> = None;
    for (&t0, &t1) in cuts.iter().zip(cuts.iter().skip(1)) {
        if contains(at((t0 + t1) / F::of(2.0)), edges) {
            run.get_or_insert(t0);
        } else if let Some(from) = run.take() {
            kept.push(Line {
                start_point: at(from),
                end_point: at(t0),
            });
        }
    }
    if let Some(from) = run {
        kept.push(Line {
            start_point: at(from),
            end_point: e,
        });
    }
    kept.retain(|l| l.length() > F::zero());
    kept
}

/// Whether `p` lies inside the polygon of `edges`, by the even-odd rule.
fn contains<F: Coord>(p: Point2D<F>, edges: &Edges<F>) -> bool {
    let mut inside = false;
    for (a, b) in edges.level(p.y) {
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            inside = !inside;
        }
    }
    inside
}

/// roughr's zigzag rows, each hachure line's start pushed half a gap either side.
fn rows<F: Coord>(polygon: &[Point2D<F>], gap: F, angle: f32) -> Vec<Line<F>> {
    let gap = gap.max(F::of(f64::from(0.1_f32)));
    let zig_zag_angle = (std::f32::consts::PI / 180.0) * angle;
    let (cos, sin) = (
        F::of(f64::from(zig_zag_angle.cos())),
        F::of(f64::from(zig_zag_angle.sin())),
    );
    let half = F::of(0.5);
    let (dgx, dgy) = (gap * half * cos, gap * half * sin);
    let mut zig_zag_lines = Vec::new();
    for line in lines(polygon, gap, angle)
        .iter()
        .filter(|l| l.length() > F::zero())
    {
        let (start, end) = (line.start_point, line.end_point);
        zig_zag_lines.push(Line {
            start_point: Point2D::new(start.x - dgx, start.y + dgy),
            end_point: end,
        });
        zig_zag_lines.push(Line {
            start_point: Point2D::new(start.x + dgx, start.y - dgy),
            end_point: end,
        });
    }
    zig_zag_lines
}

fn render<F: Coord>(lines: &[Line<F>], o: &mut Options) -> Vec<Op<F>> {
    let mut ops = Vec::new();
    for l in lines {
        let (s, e) = (l.start_point, l.end_point);
        ops.extend(double_line_fill_ops(s.x, s.y, e.x, e.y, o));
    }
    ops
}

/// The hachure lines across `polygon`, `gap` apart (at least 0.1) at `angle` degrees: the
/// polygon is turned so the lines run level, cut by scan lines, and the cuts turned back.
fn lines<F: Coord>(polygon: &[Point2D<F>], gap: F, angle: f32) -> Vec<Line<F>> {
    let angle = angle + 90.0;
    let gap = gap.max(F::of(f64::from(0.1_f32)));
    let centre = Point2D::new(F::zero(), F::zero());
    if angle == 0.0 {
        return straight(polygon.to_vec(), gap);
    }
    let angle = F::of(f64::from(angle));
    let level = straight(rotate_points(polygon, &centre, angle), gap);
    rotate_lines(&level, &centre, -angle)
}

#[derive(Clone)]
struct Edge<F> {
    ymin: F,
    ymax: F,
    x: F,
    islope: F,
}

/// Level scan lines `gap` apart from the polygon's top, each cut into the spans between pairs
/// of the edges it crosses. A polygon with a non-finite point, or under three, has none.
fn straight<F: Coord>(mut polygon: Vec<Point2D<F>>, gap: F) -> Vec<Line<F>> {
    let mut lines = Vec::new();
    let finite = |p: &Point2D<F>| p.x.is_finite() && p.y.is_finite();
    if !gap.is_finite() || !polygon.iter().all(finite) {
        return lines;
    }
    if let (Some(&first), Some(&last)) = (polygon.first(), polygon.last())
        && first != last
    {
        polygon.push(first);
    }
    if polygon.len() <= 2 {
        return lines;
    }
    let mut edges: Vec<Edge<F>> = polygon
        .iter()
        .zip(polygon.iter().skip(1))
        .filter(|(p1, p2)| p1.y != p2.y)
        .map(|(p1, p2)| {
            let ymin = p1.y.min(p2.y);
            Edge {
                ymin,
                ymax: p1.y.max(p2.y),
                x: if ymin == p1.y { p1.x } else { p2.x },
                islope: (p2.x - p1.x) / (p2.y - p1.y),
            }
        })
        .collect();
    let by = |a: F, b: F| a.partial_cmp(&b).unwrap_or(Ordering::Equal);
    edges.sort_by(|a, b| {
        by(a.ymin, b.ymin)
            .then_with(|| by(a.x, b.x))
            .then_with(|| by(a.ymax, b.ymax))
    });
    let Some(mut y) = edges.first().map(|e| e.ymin) else {
        return lines;
    };
    let mut next = 0;
    let mut active: Vec<Edge<F>> = Vec::new();
    loop {
        // An edge that starts above this scan line joins at the x where it crosses it.
        while let Some(edge) = edges.get(next).filter(|e| e.ymin <= y) {
            let mut edge = edge.clone();
            edge.x = edge.x + (y - edge.ymin) * edge.islope;
            active.push(edge);
            next += 1;
        }
        active.retain(|e| e.ymax > y);
        active.sort_by(|a, b| by(a.x, b.x));
        // An odd edge left over, which roughr indexes past and panics on, cuts nothing.
        for [from, to] in active.as_chunks::<2>().0 {
            lines.push(Line {
                start_point: Point2D::new(from.x, y),
                end_point: Point2D::new(to.x, y),
            });
        }
        y = y + gap;
        for e in &mut active {
            e.x = e.x + gap * e.islope;
        }
        if next == edges.len() && active.is_empty() {
            return lines;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Bands, Edges, clip, fill, lines, rows, zigzag_lines};
    use roughr::Point2D;
    use roughr::geometry::Line;

    const TOL: f32 = 1e-3;

    fn poly(points: &[(f32, f32)]) -> Vec<Point2D<f32>> {
        points.iter().map(|&(x, y)| Point2D::new(x, y)).collect()
    }

    /// How far `p` lies outside the closed `polygon`: zero inside, else its distance to the
    /// nearest edge.
    fn outside(p: Point2D<f32>, polygon: &[Point2D<f32>]) -> f32 {
        let mut inside = false;
        let mut nearest = f32::INFINITY;
        let next = polygon.iter().cycle().skip(1);
        for (&a, &b) in polygon.iter().zip(next) {
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
                inside = !inside;
            }
            let (ab, ap) = (b - a, p - a);
            let t = (ap.dot(ab) / ab.square_length()).clamp(0.0, 1.0);
            nearest = nearest.min((ap - ab * t).length());
        }
        if inside { 0.0 } else { nearest }
    }

    fn worst(polygon: &[Point2D<f32>], angle: f32) -> f32 {
        lines(polygon, 10.0, angle)
            .iter()
            .flat_map(|l| [l.start_point, l.end_point])
            .map(|p| outside(p, polygon))
            .fold(0.0, f32::max)
    }

    #[test]
    fn rect_lines_end_on_its_edges() {
        let rect = poly(&[(0.0, 0.0), (200.0, 0.0), (200.0, 100.0), (0.0, 100.0)]);
        for angle in [-41.0, 49.0] {
            for l in lines(&rect, 10.0, angle) {
                for p in [l.start_point, l.end_point] {
                    let x_in = (-TOL..=200.0 + TOL).contains(&p.x);
                    let y_in = (-TOL..=100.0 + TOL).contains(&p.y);
                    assert!(x_in && y_in, "angle {angle}: {p:?} leaves the box");
                }
            }
        }
    }

    #[test]
    fn rect_line_count_at_the_default_angle_is_unchanged() {
        let rect = poly(&[(0.0, 0.0), (200.0, 0.0), (200.0, 100.0), (0.0, 100.0)]);
        assert_eq!(lines(&rect, 10.0, -41.0).len(), 22);
    }

    #[test]
    fn diamond_lines_end_on_its_edges() {
        let diamond = poly(&[(100.0, 0.0), (200.0, 50.0), (100.0, 100.0), (0.0, 50.0)]);
        for angle in [-41.0, 49.0] {
            let w = worst(&diamond, angle);
            assert!(w <= TOL, "angle {angle}: a line ends {w} outside");
        }
    }

    #[test]
    fn ellipse_polygon_lines_end_on_its_edges() {
        let ellipse: Vec<Point2D<f32>> = (0..36)
            .map(|i| {
                let t = (i as f32) * 10f32.to_radians();
                Point2D::new(80.0 + 80.0 * t.cos(), 45.0 + 45.0 * t.sin())
            })
            .collect();
        for angle in [-41.0, 49.0] {
            let w = worst(&ellipse, angle);
            assert!(w <= TOL, "angle {angle}: a line ends {w} outside");
        }
    }

    /// The fill polygons `line_filled` cuts: the canonical ellipse's estimated outline, and a
    /// 200 x 100 rectangle and diamond.
    fn fill_polygons() -> Vec<(&'static str, Vec<Point2D<f32>>)> {
        use crate::board::Kind;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/boards/canonical/ellipse.board");
        let board = crate::board::load(&std::fs::read(path).unwrap())
            .unwrap()
            .board;
        let e = board.elements().next().unwrap();
        let Kind::Ellipse(b) = &e.kind else {
            panic!("not an ellipse")
        };
        let (w, h) = (
            b.size.w.unsigned_abs() as f32,
            b.size.h.unsigned_abs() as f32,
        );
        let style = super::super::Style::of(e).sized(f64::from(w), f64::from(h), false);
        let mut o = super::super::options(&style, None, w.max(h));
        let params = roughr::renderer::generate_ellipse_params(w, h, &mut o);
        let ellipse = roughr::renderer::ellipse_with_params(w / 2.0, h / 2.0, &mut o, &params);
        vec![
            ("ellipse", ellipse.estimated_points),
            (
                "rect",
                poly(&[(0.0, 0.0), (200.0, 0.0), (200.0, 100.0), (0.0, 100.0)]),
            ),
            (
                "diamond",
                poly(&[(100.0, 0.0), (200.0, 50.0), (100.0, 100.0), (0.0, 50.0)]),
            ),
        ]
    }

    #[test]
    fn zigzag_lines_end_on_the_fill_polygon() {
        for (name, polygon) in fill_polygons() {
            for angle in [-41.0, 49.0] {
                let w = zigzag_lines(&polygon, 10.0, angle)
                    .iter()
                    .flat_map(|l| [l.start_point, l.end_point])
                    .map(|p| outside(p, &polygon))
                    .fold(0.0, f32::max);
                assert!(
                    w <= TOL,
                    "{name} at {angle}: a zigzag line ends {w} outside"
                );
            }
        }
    }

    #[test]
    fn clipping_leaves_the_zigzag_inside_the_shape_unchanged() {
        let same = |a: &Line<f32>, b: &Line<f32>| {
            a.start_point == b.start_point && a.end_point == b.end_point
        };
        for (name, polygon) in fill_polygons() {
            for angle in [-41.0, 49.0] {
                let raw = rows(&polygon, 10.0, angle);
                let clipped = zigzag_lines(&polygon, 10.0, angle);
                let inside: Vec<&Line<f32>> = raw
                    .iter()
                    .filter(|l| outside(l.start_point, &polygon) == 0.0)
                    .collect();
                assert!(
                    clipped.len() <= raw.len(),
                    "{name} at {angle}: lines were added"
                );
                assert!(!inside.is_empty(), "{name} at {angle}: nothing lies inside");
                for l in inside {
                    assert!(
                        clipped.iter().any(|c| same(c, l)),
                        "{name} at {angle}: an unclipped line moved"
                    );
                }
            }
        }
    }

    /// `n` points around an ellipse `w` by `h`, wobbling as a hand-drawn outline does.
    fn wobbly(n: usize, w: f64, h: f64) -> Vec<Point2D<f64>> {
        (0..n)
            .map(|k| {
                let t = std::f64::consts::TAU * k as f64 / n as f64;
                let r = 1.0 + 0.002 * (17.0 * t).sin();
                Point2D::new(w / 2.0 * (1.0 + r * t.cos()), h / 2.0 * (1.0 + r * t.sin()))
            })
            .collect()
    }

    /// Whether `l` crosses the segment from `a` to `b`, ends included, as `clip` decides it.
    fn crosses<F: super::Coord>(l: &Line<F>, a: Point2D<F>, b: Point2D<F>) -> bool {
        let (d, edge) = (l.end_point - l.start_point, b - a);
        let denom = d.cross(edge);
        let from = a - l.start_point;
        let (t, u) = (from.cross(edge) / denom, from.cross(d) / denom);
        let on = |v: F| v >= F::zero() && v <= F::one();
        denom != F::zero() && on(t) && on(u)
    }

    /// `near` and `level` give every edge a full search finds, once each and as it is stored.
    fn check_index<F: super::Coord>(name: &str, polygon: &[Point2D<F>], gap: F, angle: f32) {
        let edges = Edges::new(polygon, gap, angle);
        let count = |list: &[(Point2D<F>, Point2D<F>)], e: (Point2D<F>, Point2D<F>)| {
            list.iter().filter(|&&n| n == e).count()
        };
        for l in &rows(polygon, gap, angle) {
            let near: Vec<_> = edges.near(l).collect();
            for &(a, b) in edges.all.iter().filter(|&&(a, b)| crosses(l, a, b)) {
                assert_eq!(count(&near, (a, b)), 1, "{name} at {angle}: {l:?}");
            }
            let y = (l.start_point.y + l.end_point.y) / F::of(2.0);
            let level: Vec<_> = edges.level(y).collect();
            for &(a, b) in edges.all.iter().filter(|(a, b)| (a.y > y) != (b.y > y)) {
                assert_eq!(count(&level, (a, b)), 1, "{name} at {angle}: level {y}");
            }
        }
    }

    #[test]
    fn the_edge_index_misses_and_repeats_no_edge() {
        for angle in [-41.0, 49.0, 0.0, 90.0] {
            for (name, polygon) in fill_polygons() {
                check_index(name, &polygon, 10.0, angle);
                check_index(name, &polygon, 0.4, angle);
                check_index(name, &wide(&polygon), 10.0, angle);
            }
            for (w, h) in [(16_777_216.0, 16_777_216.0), (16_777_216.0, 40.0)] {
                check_index("wobbly", &wobbly(700, w, h), w / 300.0, angle);
            }
        }
    }

    /// The index of `polygon` with every edge in one band, so a cut searches them all.
    fn unindexed<F: super::Coord>(polygon: &[Point2D<F>], gap: F, angle: f32) -> Edges<F> {
        let mut edges = Edges::new(polygon, gap, angle);
        let one = |n| Bands {
            lo: 0.0,
            height: 1.0,
            bands: vec![(0..n).map(|i| (i, 0)).collect()],
        };
        (edges.rows, edges.heights) = (one(edges.all.len()), one(edges.all.len()));
        edges
    }

    #[test]
    fn the_edge_index_cuts_every_row_as_a_full_search_does() {
        for angle in [-41.0, 49.0, 0.0, 90.0] {
            for (n, w, h) in [
                (12, 60.0, 40.0),
                (90, 4_000.0, 2_500.0),
                (700, 16_777_216.0, 16_777_216.0),
                (700, 16_777_216.0, 40.0),
            ] {
                let (polygon, gap) = (wobbly(n, w, h), w / 300.0);
                let full = unindexed(&polygon, gap, angle);
                let want: Vec<_> = rows(&polygon, gap, angle)
                    .iter()
                    .flat_map(|l| clip(l, &full))
                    .map(|l| (l.start_point, l.end_point))
                    .collect();
                let got: Vec<_> = zigzag_lines(&polygon, gap, angle)
                    .iter()
                    .map(|l| (l.start_point, l.end_point))
                    .collect();
                // Rows further apart than a flat ellipse is high can miss it.
                assert!(gap > h || !want.is_empty(), "{n} edges at {angle}: none");
                assert_eq!(got, want, "{n} edges, {w} by {h} at {angle}");
            }
        }
    }

    #[test]
    fn a_zigzag_row_looks_at_few_edges_however_many_the_ellipse_has() {
        for n in [500, 8_000] {
            let polygon = wobbly(n, 1e7, 1e7);
            let edges = Edges::new(&polygon, 5_000.0, -41.0);
            let rows = rows(&polygon, 5_000.0, -41.0);
            let looked: usize = rows
                .iter()
                .map(|l| edges.near(l).count() + edges.level(l.end_point.y).count())
                .sum();
            let mean = looked / rows.len();
            assert!(mean <= 40, "{n} edges: {mean} looked at per row");
        }
    }

    fn wide(polygon: &[Point2D<f32>]) -> Vec<Point2D<f64>> {
        polygon
            .iter()
            .map(|p| Point2D::new(f64::from(p.x), f64::from(p.y)))
            .collect()
    }

    #[test]
    fn a_square_wider_than_f32_holds_cuts_its_lines_on_its_edges_in_f64() {
        let s = 16_777_217.0_f64;
        let square: Vec<Point2D<f64>> = [(0.0, 0.0), (s, 0.0), (s, s), (0.0, s)]
            .iter()
            .map(|&(x, y)| Point2D::new(x, y))
            .collect();
        let outside = |p: Point2D<f64>| (-p.x).max(p.x - s).max(-p.y).max(p.y - s).max(0.0);
        for angle in [-41.0, 49.0] {
            let hachure = lines(&square, s / 2000.0, angle);
            let zigzag = zigzag_lines(&square, s / 2000.0, angle);
            assert!(
                !hachure.is_empty() && !zigzag.is_empty(),
                "angle {angle}: no lines"
            );
            for l in hachure.iter().chain(&zigzag) {
                for p in [l.start_point, l.end_point] {
                    let off = outside(p);
                    assert!(off <= 1.0 / 60.0, "angle {angle}: {p:?} is {off} outside");
                }
            }
        }
    }

    #[test]
    fn the_fill_polygons_cut_the_same_lines_in_f32_and_f64() {
        for (name, polygon) in fill_polygons() {
            let polygon64 = wide(&polygon);
            for angle in [-41.0, 49.0] {
                let pairs = [
                    (lines(&polygon, 10.0, angle), lines(&polygon64, 10.0, angle)),
                    (
                        zigzag_lines(&polygon, 10.0, angle),
                        zigzag_lines(&polygon64, 10.0, angle),
                    ),
                ];
                for (narrow, broad) in pairs {
                    assert_eq!(
                        narrow.len(),
                        broad.len(),
                        "{name} at {angle}: line counts differ"
                    );
                    for (a, b) in narrow.iter().zip(&broad) {
                        for (p, q) in [(a.start_point, b.start_point), (a.end_point, b.end_point)] {
                            let d = (f64::from(p.x) - q.x).hypot(f64::from(p.y) - q.y);
                            assert!(d <= 1e-3, "{name} at {angle}: {p:?} vs {q:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_fill_draws_the_same_ops_in_f32_and_f64() {
        use roughr::core::{FillStyle, Options};
        for (name, polygon) in fill_polygons() {
            let polygon64 = wide(&polygon);
            for style in [FillStyle::Hachure, FillStyle::CrossHatch, FillStyle::ZigZag] {
                let options = || Options {
                    seed: Some(7),
                    stroke_width: Some(2.0),
                    roughness: Some(1.0),
                    fill_style: Some(style),
                    hachure_gap: Some(10.0),
                    ..Options::default()
                };
                let narrow = fill(&polygon, &mut options());
                let broad = fill(&polygon64, &mut options());
                assert_eq!(
                    narrow.ops.len(),
                    broad.ops.len(),
                    "{name} {style:?}: op counts differ"
                );
                for (a, b) in narrow.ops.iter().zip(&broad.ops) {
                    assert_eq!(
                        a.data.len(),
                        b.data.len(),
                        "{name} {style:?}: op shapes differ"
                    );
                    for (x, y) in a.data.iter().zip(&b.data) {
                        let d = (f64::from(*x) - y).abs();
                        assert!(d <= 1e-3, "{name} {style:?}: {x} vs {y}");
                    }
                }
            }
        }
    }
}
