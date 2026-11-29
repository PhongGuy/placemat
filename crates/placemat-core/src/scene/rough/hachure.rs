//! Hachure, cross-hatch and zigzag fills, ported from roughr 0.14.0 (MIT; filler/
//! scan_line_hachure.rs, hatch_filler.rs, zig_zag_filler.rs), with two differences. An edge
//! joining the active table is advanced to the current scan line, so every line ends on the
//! shape's edge; and cross-hatch's second pass cuts the original polygon, not roughr's copy
//! rotated there and back.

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
    let gap = gap.max(0.1);
    let angle = o.hachure_angle.unwrap_or(0.0);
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
    render(&zig_zag_lines, o)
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
    use super::lines;
    use roughr::Point2D;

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
}
