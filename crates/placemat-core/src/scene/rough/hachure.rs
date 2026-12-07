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

/// roughr's fill set for `polygon` in `o`'s line style, drawn on `o`'s random stream: zigzag,
/// cross-hatch as two passes at the angle and the angle plus 90, else hachure.
pub(crate) fn fill(polygon: &[Point2D<f32>], o: &mut Options) -> OpSet<f32> {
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

fn hachure(polygon: &[Point2D<f32>], o: &mut Options) -> Vec<Op<f32>> {
    let mut gap = o.hachure_gap.unwrap_or(0.0);
    if gap < 0.0 {
        gap = o.stroke_width.unwrap_or(0.0) * 4.0;
    }
    let lines = lines(polygon, gap, o.hachure_angle.unwrap_or(0.0));
    render(&lines, o)
}

/// Each hachure line becomes two, from either side of its start half a gap across the angle
/// back to its end.
fn zigzag(polygon: &[Point2D<f32>], o: &mut Options) -> Vec<Op<f32>> {
    let mut gap = o.hachure_gap.unwrap_or(-1.0);
    if gap < 0.0 {
        gap = o.stroke_width.unwrap_or(1.0) * 4.0;
    }
    let lines = zigzag_lines(polygon, gap, o.hachure_angle.unwrap_or(0.0));
    render(&lines, o)
}

/// The zigzag's lines across `polygon`, `gap` apart (at least 0.1) at `angle` degrees.
/// Each row's start is pushed off the edge, so every row is cut back to the polygon.
fn zigzag_lines(polygon: &[Point2D<f32>], gap: f32, angle: f32) -> Vec<Line<f32>> {
    rows(polygon, gap, angle)
        .iter()
        .flat_map(|l| clip(l, polygon))
        .collect()
}

/// The parts of `line` inside `polygon` (even-odd). The line is cut where it crosses an edge
/// away from its own ends, and each run of pieces whose midpoints lie inside is kept whole, so
/// a line already inside comes back unchanged.
fn clip(line: &Line<f32>, polygon: &[Point2D<f32>]) -> Vec<Line<f32>> {
    let (s, e) = (line.start_point, line.end_point);
    let d = e - s;
    let len = d.length();
    if !len.is_finite() || len == 0.0 {
        return Vec::new();
    }
    // Crossings within a hair of an end are the end resting on the edge, not a cut.
    let near = 1e-4 / len;
    let mut cuts = vec![0.0, 1.0];
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        let edge = b - a;
        let denom = d.cross(edge);
        if denom == 0.0 {
            continue;
        }
        let (t, u) = ((a - s).cross(edge) / denom, (a - s).cross(d) / denom);
        if (0.0..=1.0).contains(&u) && t > near && t < 1.0 - near {
            cuts.push(t);
        }
    }
    cuts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let at = |t: f32| if t <= 0.0 { s } else { s + d * t };
    let mut kept = Vec::new();
    let mut run: Option<f32> = None;
    for (&t0, &t1) in cuts.iter().zip(cuts.iter().skip(1)) {
        if contains(at((t0 + t1) / 2.0), polygon) {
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
    kept.retain(|l| l.length() > 0.0);
    kept
}

/// Whether `p` lies inside the closed `polygon`, by the even-odd rule.
fn contains(p: Point2D<f32>, polygon: &[Point2D<f32>]) -> bool {
    let mut inside = false;
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            inside = !inside;
        }
    }
    inside
}

/// roughr's zigzag rows, each hachure line's start pushed half a gap either side.
fn rows(polygon: &[Point2D<f32>], gap: f32, angle: f32) -> Vec<Line<f32>> {
    let gap = gap.max(0.1);
    let zig_zag_angle = (std::f32::consts::PI / 180.0) * angle;
    let (dgx, dgy) = (
        gap * 0.5 * zig_zag_angle.cos(),
        gap * 0.5 * zig_zag_angle.sin(),
    );
    let mut zig_zag_lines = Vec::new();
    for line in lines(polygon, gap, angle)
        .iter()
        .filter(|l| l.length() > 0.0)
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

fn render(lines: &[Line<f32>], o: &mut Options) -> Vec<Op<f32>> {
    let mut ops = Vec::new();
    for l in lines {
        let (s, e) = (l.start_point, l.end_point);
        ops.extend(double_line_fill_ops(s.x, s.y, e.x, e.y, o));
    }
    ops
}

/// The hachure lines across `polygon`, `gap` apart (at least 0.1) at `angle` degrees: the
/// polygon is turned so the lines run level, cut by scan lines, and the cuts turned back.
fn lines(polygon: &[Point2D<f32>], gap: f32, angle: f32) -> Vec<Line<f32>> {
    let angle = angle + 90.0;
    let gap = gap.max(0.1);
    let centre = Point2D::new(0.0, 0.0);
    if angle == 0.0 {
        return straight(polygon.to_vec(), gap);
    }
    let level = straight(rotate_points(polygon, &centre, angle), gap);
    rotate_lines(&level, &centre, -angle)
}

#[derive(Clone)]
struct Edge {
    ymin: f32,
    ymax: f32,
    x: f32,
    islope: f32,
}

/// Level scan lines `gap` apart from the polygon's top, each cut into the spans between pairs
/// of the edges it crosses. A polygon with a non-finite point, or under three, has none.
fn straight(mut polygon: Vec<Point2D<f32>>, gap: f32) -> Vec<Line<f32>> {
    let mut lines = Vec::new();
    let finite = |p: &Point2D<f32>| p.x.is_finite() && p.y.is_finite();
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
    let mut edges: Vec<Edge> = polygon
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
    let by = |a: f32, b: f32| a.partial_cmp(&b).unwrap_or(Ordering::Equal);
    edges.sort_by(|a, b| {
        by(a.ymin, b.ymin)
            .then_with(|| by(a.x, b.x))
            .then_with(|| by(a.ymax, b.ymax))
    });
    let Some(mut y) = edges.first().map(|e| e.ymin) else {
        return lines;
    };
    let mut next = 0;
    let mut active: Vec<Edge> = Vec::new();
    loop {
        // An edge that starts above this scan line joins at the x where it crosses it.
        while let Some(edge) = edges.get(next).filter(|e| e.ymin <= y) {
            let mut edge = edge.clone();
            edge.x += (y - edge.ymin) * edge.islope;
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
        y += gap;
        for e in &mut active {
            e.x += gap * e.islope;
        }
        if next == edges.len() && active.is_empty() {
            return lines;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{lines, rows, zigzag_lines};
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
}
