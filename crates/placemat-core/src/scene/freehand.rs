// SPDX-License-Identifier: MIT OR Apache-2.0
// Ported from perfect-freehand 1.2.3 (steveruizok/perfect-freehand at 176e00f,
// packages/perfect-freehand/src), Copyright (c) 2021 Stephen Ruiz Ltd, used under MIT; owned by
// Placemat since, no upstream sync.

//! A freehand stroke's filled outline, upstream's `getStroke` computed in f64 like the JS
//! original so cap loops step exactly as upstream does.
//!
//! The options Placemat does not vary are fixed: pressure 0.5 at every point, no simulated
//! pressure, identity easing, round caps at both ends and no taper. The one departure from
//! upstream is the cap on sharp-corner joins, which bounds the outline's length.

/// Ink diameter as a multiple of the stroke width: the smallest step at which straight ink paints
/// at least as thick as a roughr line of the same width, sized from screenshots against one.
pub const SIZE_FACTOR: f32 = 1.5;

/// A point or vector in the port's f64 working space.
type Vec2 = (f64, f64);

/// Every input point's pressure; with it constant, `thinning` leaves the radius at `size / 2`.
const PRESSURE: f64 = 0.5;
/// PI nudged as upstream does to dodge browser rendering artefacts; kept for identical caps.
const FIXED_PI: f64 = std::f64::consts::PI + 0.0001;
const START_CAP_SEGMENTS: f64 = 13.0;
const END_CAP_SEGMENTS: f64 = 29.0;
const CORNER_CAP_SEGMENTS: f64 = 13.0;
/// The vertices one round corner join emits: 14 steps on each side.
const JOIN_VERTICES: usize = 28;
const END_NOISE_THRESHOLD: f64 = 3.0;
const MIN_STREAMLINE_T: f64 = 0.15;
const STREAMLINE_T_RANGE: f64 = 0.85;
const MIN_RADIUS: f64 = 0.01;
const UNIT_OFFSET: Vec2 = (1.0, 1.0);

/// The perfect-freehand options Placemat varies; the rest are fixed (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StrokeOptions {
    /// The stroke's diameter in world units.
    pub(crate) size: f32,
    /// How much pressure narrows the stroke; inert under constant pressure.
    pub(crate) thinning: f32,
    /// How far apart, as a fraction of `size`, outline points must be to be kept.
    pub(crate) smoothing: f32,
    /// How far each point lags towards the previous one, from 0 (none) to 1.
    pub(crate) streamline: f32,
    /// Whether the stroke is finished, so its last input point is used as is.
    pub(crate) last: bool,
}

/// One input point after streamlining, upstream's `StrokePoint` without the pressure and
/// distance that only simulated pressure reads.
#[derive(Clone, Copy, Debug)]
struct StrokePoint {
    point: Vec2,
    /// The unit vector from this point back to the previous one.
    vector: Vec2,
    running_length: f64,
}

/// The closed polygon around `points`, upstream's `getStroke` with its sharp-corner joins
/// capped: empty for no points or a size of zero or less, never more than
/// `4 * points.len().max(1) + 128` points.
#[cfg(test)]
pub(crate) fn outline_f64(points: &[Vec2], options: &StrokeOptions) -> Vec<Vec2> {
    outline_for(points, options, points.len())
}

/// [`outline_f64`] with the join budget sized for `n` points rather than `points.len()`, so
/// points added by [`corner_points`] widen the sides without buying more joins: never more
/// than `2 * points.len() + 2 * n.max(1) + 128` points.
pub(crate) fn outline_for(points: &[Vec2], options: &StrokeOptions, n: usize) -> Vec<Vec2> {
    let stroke = stroke_points(points, options);
    outline_points(&stroke, options, 2 * n.max(1) + 64)
}

/// A segment shorter than this many stroke sizes keeps its vertex as is; the pinch only shows
/// once a long side stretches it.
const CORNER_MIN_SIZES: f64 = 2.0;
/// The cosine of the smallest turn, 20 degrees, that gets a corner point; gentler curves keep
/// their outline bit for bit.
const CORNER_MIN_COS: f64 = 0.939_692_620_785_908_4;

/// `v` with a point half a stroke `size` before each sharp vertex at the end of a long segment.
/// Upstream offsets a vertex along the blend of its two directions, which at a right angle lies
/// on the incoming side and thins it towards the corner; the added point holds the full width
/// up to the join. Adds at most one point per interior vertex.
pub(crate) fn corner_points(v: &[Vec2], size: f64) -> Vec<Vec2> {
    let mut out = Vec::with_capacity(v.len());
    for (i, &b) in v.iter().enumerate() {
        if let (Some(&a), Some(&c)) = (i.checked_sub(1).and_then(|j| v.get(j)), v.get(i + 1)) {
            let ab = dist(a, b);
            let turn = dpr(uni(sub(b, a)), uni(sub(c, b)));
            if ab > CORNER_MIN_SIZES * size && turn < CORNER_MIN_COS {
                out.push(sub(b, mul(uni(sub(b, a)), size / 2.0)));
            }
        }
        out.push(b);
    }
    out
}

/// [`outline_f64`] over f32 points, each result narrowed to f32, as the port's goldens pin it.
#[cfg(test)]
pub(crate) fn outline(points: &[(f32, f32)], options: &StrokeOptions) -> Vec<(f32, f32)> {
    let input: Vec<Vec2> = points
        .iter()
        .map(|p| (f64::from(p.0), f64::from(p.1)))
        .collect();
    outline_f64(&input, options)
        .into_iter()
        .map(|p| (p.0 as f32, p.1 as f32))
        .collect()
}

/// Upstream's `getStrokePoints`: streamline the input and drop the noise near its start.
fn stroke_points(input: &[Vec2], options: &StrokeOptions) -> Vec<StrokePoint> {
    let Some(&first) = input.first() else {
        return Vec::new();
    };
    let size = f64::from(options.size);
    let t = MIN_STREAMLINE_T + (1.0 - f64::from(options.streamline)) * STREAMLINE_T_RANGE;

    // Two points gain three between them and one point gains a neighbour at a unit offset,
    // so short strokes still get a direction.
    let pts: Vec<Vec2> = match input {
        [a, b] => std::iter::once(*a)
            .chain((1..5).map(|i| lrp(*a, *b, f64::from(i) / 4.0)))
            .collect(),
        [a] => vec![*a, add(*a, UNIT_OFFSET)],
        _ => input.to_vec(),
    };

    let mut stroke = vec![StrokePoint {
        point: first,
        vector: UNIT_OFFSET,
        running_length: 0.0,
    }];
    let mut prev = first;
    let mut reached_minimum = false;
    let mut running_length = 0.0;
    let max = pts.len() - 1;
    for (i, &target) in pts.iter().enumerate().skip(1) {
        let point = if options.last && i == max {
            target
        } else {
            lrp(prev, target, t)
        };
        if point == prev {
            continue;
        }
        running_length += dist(point, prev);
        // The length still grows while the first `size` of the line is skipped as noise.
        if i < max && !reached_minimum {
            if running_length < size {
                continue;
            }
            reached_minimum = true;
        }
        stroke.push(StrokePoint {
            point,
            vector: uni(sub(prev, point)),
            running_length,
        });
        prev = point;
    }
    let second = stroke.get(1).map_or((0.0, 0.0), |p| p.vector);
    if let Some(head) = stroke.first_mut() {
        head.vector = second;
    }
    stroke
}

/// Upstream's `getStrokeOutlinePoints` with round caps and no taper. A sharp corner draws a
/// round join only while the join vertices so far plus its own stay within `join_budget`;
/// past that it takes the ordinary two-point path.
fn outline_points(
    points: &[StrokePoint],
    options: &StrokeOptions,
    join_budget: usize,
) -> Vec<Vec2> {
    let size = f64::from(options.size);
    let (Some(head), Some(tail)) = (points.first(), points.last()) else {
        return Vec::new();
    };
    if size <= 0.0 {
        return Vec::new();
    }
    let thinning = f64::from(options.thinning);
    let total_length = tail.running_length;
    let min_distance = (size * f64::from(options.smoothing)).powi(2);

    let mut left: Vec<Vec2> = Vec::new();
    let mut right: Vec<Vec2> = Vec::new();
    let mut radius = stroke_radius(size, thinning);
    let mut first_radius: Option<f64> = None;
    let mut prev_vector = head.vector;
    let mut prev_left = head.point;
    let mut prev_right = head.point;
    let mut prev_was_sharp = false;
    let mut joined = 0_usize;

    for (i, sp) in points.iter().enumerate() {
        let next = points.get(i + 1);
        let is_last = next.is_none();
        if !is_last && total_length - sp.running_length < END_NOISE_THRESHOLD {
            continue;
        }

        // JS treats a NaN thinning as false, so it means no thinning here too.
        radius = if thinning == 0.0 || thinning.is_nan() {
            size / 2.0
        } else {
            stroke_radius(size, thinning)
        };
        first_radius.get_or_insert(radius);
        radius = radius.max(MIN_RADIUS);

        let next_vector = next.map_or(sp.vector, |n| n.vector);
        let next_dpr = if is_last {
            1.0
        } else {
            dpr(sp.vector, next_vector)
        };
        let prev_dpr = dpr(sp.vector, prev_vector);
        let is_sharp = prev_dpr < 0.0 && !prev_was_sharp;
        let next_is_sharp = next_dpr < 0.0;

        // A turn past a right angle gets a half-circle join on both sides, within the budget.
        if (is_sharp || next_is_sharp) && joined + JOIN_VERTICES <= join_budget {
            let offset = mul(per(prev_vector), radius);
            let step = 1.0 / CORNER_CAP_SEGMENTS;
            let mut t = 0.0;
            while t <= 1.0 {
                left.push(rot_around(sub(sp.point, offset), sp.point, FIXED_PI * t));
                right.push(rot_around(add(sp.point, offset), sp.point, FIXED_PI * -t));
                joined += 2;
                t += step;
            }
            prev_left = left.last().copied().unwrap_or(prev_left);
            prev_right = right.last().copied().unwrap_or(prev_right);
            if next_is_sharp {
                prev_was_sharp = true;
            }
            continue;
        }
        prev_was_sharp = false;

        if is_last {
            let offset = mul(per(sp.vector), radius);
            left.push(sub(sp.point, offset));
            right.push(add(sp.point, offset));
            continue;
        }

        // Ordinary points offset along the blended normal, kept once they move far enough.
        let offset = mul(per(lrp(next_vector, sp.vector, next_dpr)), radius);
        let l = sub(sp.point, offset);
        if i <= 1 || dist2(prev_left, l) > min_distance {
            left.push(l);
            prev_left = l;
        }
        let r = add(sp.point, offset);
        if i <= 1 || dist2(prev_right, r) > min_distance {
            right.push(r);
            prev_right = r;
        }
        prev_vector = sp.vector;
    }

    if points.len() == 1 {
        return draw_dot(head.point, first_radius.unwrap_or(radius));
    }

    // Left side, round end cap, right side backwards, round start cap.
    let start_cap = right
        .first()
        .map_or_else(Vec::new, |&r| round_start_cap(head.point, r));
    let end_cap = round_end_cap(tail.point, per(neg(tail.vector)), radius);
    right.reverse();
    left.extend(end_cap);
    left.extend(right);
    left.extend(start_cap);
    left
}

/// Upstream's `getStrokeRadius` at the fixed pressure and identity easing.
fn stroke_radius(size: f64, thinning: f64) -> f64 {
    size * (0.5 - thinning * (0.5 - PRESSURE))
}

fn draw_dot(center: Vec2, radius: f64) -> Vec<Vec2> {
    let offset_point = add(center, UNIT_OFFSET);
    let start = prj(center, uni(per(sub(center, offset_point))), -radius);
    let step = 1.0 / START_CAP_SEGMENTS;
    let mut dot = Vec::new();
    let mut t = step;
    while t <= 1.0 {
        dot.push(rot_around(start, center, FIXED_PI * 2.0 * t));
        t += step;
    }
    dot
}

fn round_start_cap(center: Vec2, right_point: Vec2) -> Vec<Vec2> {
    let step = 1.0 / START_CAP_SEGMENTS;
    let mut cap = Vec::new();
    let mut t = step;
    while t <= 1.0 {
        cap.push(rot_around(right_point, center, FIXED_PI * t));
        t += step;
    }
    cap
}

/// One and a half turns, so a stroke that doubles back at its end still gets a full cap.
fn round_end_cap(center: Vec2, direction: Vec2, radius: f64) -> Vec<Vec2> {
    let start = prj(center, direction, radius);
    let step = 1.0 / END_CAP_SEGMENTS;
    let mut cap = Vec::new();
    let mut t = step;
    while t < 1.0 {
        cap.push(rot_around(start, center, FIXED_PI * 3.0 * t));
        t += step;
    }
    cap
}

fn neg(a: Vec2) -> Vec2 {
    (-a.0, -a.1)
}

fn add(a: Vec2, b: Vec2) -> Vec2 {
    (a.0 + b.0, a.1 + b.1)
}

fn sub(a: Vec2, b: Vec2) -> Vec2 {
    (a.0 - b.0, a.1 - b.1)
}

fn mul(a: Vec2, n: f64) -> Vec2 {
    (a.0 * n, a.1 * n)
}

fn per(a: Vec2) -> Vec2 {
    (a.1, -a.0)
}

fn dpr(a: Vec2, b: Vec2) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn dist(a: Vec2, b: Vec2) -> f64 {
    (a.1 - b.1).hypot(a.0 - b.0)
}

fn dist2(a: Vec2, b: Vec2) -> f64 {
    let (dx, dy) = (a.0 - b.0, a.1 - b.1);
    dx * dx + dy * dy
}

fn uni(a: Vec2) -> Vec2 {
    let len = a.0.hypot(a.1);
    (a.0 / len, a.1 / len)
}

fn lrp(a: Vec2, b: Vec2, t: f64) -> Vec2 {
    add(a, mul(sub(b, a), t))
}

fn prj(a: Vec2, b: Vec2, c: f64) -> Vec2 {
    add(a, mul(b, c))
}

fn rot_around(a: Vec2, c: Vec2, r: f64) -> Vec2 {
    let (s, co) = r.sin_cos();
    let (px, py) = (a.0 - c.0, a.1 - c.1);
    (px * co - py * s + c.0, px * s + py * co + c.1)
}

#[cfg(test)]
mod tests;
