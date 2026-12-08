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
    rows(polygon, gap, angle)
        .iter()
        .flat_map(|l| clip(l, polygon))
        .collect()
}

/// The parts of `line` inside `polygon` (even-odd). The line is cut where it crosses an edge
/// away from its own ends, and each run of pieces whose midpoints lie inside is kept whole, so
/// a line already inside comes back unchanged.
fn clip<F: Coord>(line: &Line<F>, polygon: &[Point2D<F>]) -> Vec<Line<F>> {
    let (s, e) = (line.start_point, line.end_point);
    let d = e - s;
    let len = d.length();
    if !len.is_finite() || len == F::zero() {
        return Vec::new();
    }
    // Crossings within a hair of an end are the end resting on the edge, not a cut.
    let near = F::of(f64::from(1e-4_f32)) / len;
    let mut cuts = vec![F::zero(), F::one()];
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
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
        if contains(at((t0 + t1) / F::of(2.0)), polygon) {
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

/// Whether `p` lies inside the closed `polygon`, by the even-odd rule.
fn contains<F: Coord>(p: Point2D<F>, polygon: &[Point2D<F>]) -> bool {
    let mut inside = false;
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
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
    use super::{fill, lines, rows, zigzag_lines};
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
        let style = super::super::Style {
            seed: u64::from(e.seed.get()),
            width: f32::from(e.stroke.width) / 10.0,
            roughness: f32::from(e.stroke.roughness) / 10.0,
        };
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
