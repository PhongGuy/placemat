//! Precise hit tests against an element's smooth outline: the outline is flattened to
//! polylines, a point hits when it lies within tolerance of any segment or, for a solid
//! shape, inside the closed outline by the even-odd rule.

use super::{Geometry, Op};

/// Line segments each cubic is split into; fine enough that the chord error stays far under
/// a pointer margin for any shape short of the format's coordinate limit.
const CUBIC_STEPS: u32 = 16;

/// Whether `at` lies within `tol` of `g`'s outline, or inside it when `solid`; the outline's
/// ops are local to `origin`, and every coordinate is in world units.
pub(super) fn touches(
    g: &Geometry,
    origin: (f64, f64),
    at: (f64, f64),
    tol: f64,
    solid: bool,
) -> bool {
    let paths = flatten(g, origin);
    let near = paths.iter().any(|p| {
        p.windows(2).any(|w| match w {
            [a, b] => segment_distance(at, *a, *b) <= tol,
            _ => false,
        })
    }) || paths
        .iter()
        .any(|p| p.len() == 1 && p.first().is_some_and(|&a| dist(at, a) <= tol));
    near || (solid && inside(&paths, at))
}

/// Every outline subpath as world-space polyline vertices, cubics split into straight steps.
fn flatten(g: &Geometry, origin: (f64, f64)) -> Vec<Vec<(f64, f64)>> {
    let world = |x: f32, y: f32| (origin.0 + f64::from(x), origin.1 + f64::from(y));
    let mut paths: Vec<Vec<(f64, f64)>> = Vec::new();
    for set in &g.outline {
        for op in &set.ops {
            if let Op::Move(x, y) = *op {
                paths.push(vec![world(x, y)]);
                continue;
            }
            // A set that starts without a move draws from the origin.
            if paths.is_empty() {
                paths.push(vec![origin]);
            }
            let Some(path) = paths.last_mut() else {
                continue;
            };
            match *op {
                Op::Line(x, y) => path.push(world(x, y)),
                Op::Cubic([c1x, c1y, c2x, c2y, x, y]) => {
                    let p0 = path.last().copied().unwrap_or(origin);
                    let (p1, p2, p3) = (world(c1x, c1y), world(c2x, c2y), world(x, y));
                    for i in 1..=CUBIC_STEPS {
                        let t = f64::from(i) / f64::from(CUBIC_STEPS);
                        path.push(cubic_at(p0, p1, p2, p3, t));
                    }
                }
                Op::Move(..) => {}
            }
        }
    }
    paths
}

fn cubic_at(p0: (f64, f64), p1: (f64, f64), p2: (f64, f64), p3: (f64, f64), t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0,
        a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1,
    )
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The distance from `p` to the closed segment `a`-`b`.
fn segment_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    if len2 == 0.0 {
        return dist(p, a);
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
    dist(p, (a.0 + t * dx, a.1 + t * dy))
}

/// Even-odd containment over every subpath, each closed back to its first vertex.
fn inside(paths: &[Vec<(f64, f64)>], at: (f64, f64)) -> bool {
    let mut odd = false;
    for path in paths {
        let closing = path.last().zip(path.first()).map(|(&l, &f)| (l, f));
        let edges = path.windows(2).filter_map(|w| match w {
            [a, b] => Some((*a, *b)),
            _ => None,
        });
        for (a, b) in edges.chain(closing) {
            if (a.1 > at.1) != (b.1 > at.1) {
                let x = a.0 + (at.1 - a.1) / (b.1 - a.1) * (b.0 - a.0);
                if at.0 < x {
                    odd = !odd;
                }
            }
        }
    }
    odd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fallback_box_is_solid() {
        use super::super::{Geometry, Op, OpSet, SetKind};
        let square = vec![
            Op::Move(0.0, 0.0),
            Op::Line(10.0, 0.0),
            Op::Line(10.0, 10.0),
            Op::Line(0.0, 10.0),
            Op::Line(0.0, 0.0),
        ];
        let g = Geometry {
            outline: vec![OpSet {
                kind: SetKind::Stroke,
                ops: square,
            }],
            fallback: true,
            ..Geometry::default()
        };
        assert!(touches(&g, (0.0, 0.0), (5.0, 5.0), 0.5, g.fallback));
        assert!(!touches(&g, (0.0, 0.0), (5.0, 5.0), 0.5, false));
    }
}
