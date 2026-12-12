//! Outlines against upstream perfect-freehand 176e00f's own output for the same input.

use super::{StrokeOptions, corner_points, outline, outline_f64, outline_for};

fn options(streamline: f32) -> StrokeOptions {
    StrokeOptions {
        size: 8.0,
        thinning: 0.0,
        smoothing: 0.5,
        streamline,
        last: true,
    }
}

/// Upstream's output for one case: the point count, each axis summed, and three points.
struct Golden {
    len: usize,
    sum: (f64, f64),
    samples: [(usize, (f64, f64)); 3],
}

fn assert_golden(name: &str, got: &[(f32, f32)], want: &Golden) {
    assert_eq!(got.len(), want.len, "{name}: point count");
    let sum = got.iter().fold((0.0, 0.0), |(x, y), p| {
        (x + f64::from(p.0), y + f64::from(p.1))
    });
    assert!(
        (sum.0 - want.sum.0).abs() < 1e-2 && (sum.1 - want.sum.1).abs() < 1e-2,
        "{name}: sums {sum:?}, upstream {:?}",
        want.sum
    );
    for (i, (x, y)) in want.samples {
        let Some(&p) = got.get(i) else {
            panic!("{name}: no point {i}");
        };
        assert!(
            (f64::from(p.0) - x).abs() < 1e-3 && (f64::from(p.1) - y).abs() < 1e-3,
            "{name}: point {i} is {p:?}, upstream ({x}, {y})"
        );
    }
}

const LOOP: [(f32, f32); 5] = [
    (0.0, 0.0),
    (30.0, 0.0),
    (30.0, 20.0),
    (15.0, 20.0),
    (15.0, -15.0),
];

#[test]
fn a_dot_matches_upstream() {
    let want = Golden {
        len: 44,
        sum: (15.721095, 32.194793),
        samples: [
            (0, (3.828427, -1.828427)),
            (22, (4.986731, 1.325542)),
            (43, (1.828810, -3.828244)),
        ],
    };
    assert_golden("dot", &outline(&[(0.0, 0.0)], &options(0.0)), &want);
}

#[test]
fn a_two_point_line_matches_upstream() {
    let want = Golden {
        len: 50,
        sum: (661.455825, 0.002013),
        samples: [
            (0, (0.0, -4.0)),
            (25, (23.049237, -2.588851)),
            (49, (0.000400, -4.0)),
        ],
    };
    assert_golden(
        "line",
        &outline(&[(0.0, 0.0), (20.0, 0.0)], &options(0.0)),
        &want,
    );
}

#[test]
fn a_loop_matches_upstream() {
    let want = Golden {
        len: 52,
        sum: (586.061955, -413.399177),
        samples: [
            (0, (0.0, -4.0)),
            (26, (12.411149, -18.049237)),
            (51, (0.000400, -4.0)),
        ],
    };
    assert_golden("loop", &outline(&LOOP, &options(0.0)), &want);
}

#[test]
fn streamline_matches_upstream() {
    let want = Golden {
        len: 78,
        sum: (1085.985279, 43.693172),
        samples: [
            (0, (0.0, -4.0)),
            (39, (12.040361, -17.690825)),
            (77, (0.000400, -4.0)),
        ],
    };
    assert_golden(
        "loop, streamline 0.5",
        &outline(&LOOP, &options(0.5)),
        &want,
    );
}

#[test]
fn repeated_points_draw_upstreams_dot_without_nan() {
    let want = Golden {
        len: 13,
        sum: (65.001430, 64.999135),
        samples: [
            (0, (8.818902, 3.810047)),
            (6, (1.576652, 7.068983)),
            (12, (7.828993, 2.172139)),
        ],
    };
    let got = outline(&[(5.0, 5.0); 3], &options(0.0));
    assert!(
        got.iter().all(|p| p.0.is_finite() && p.1.is_finite()),
        "{got:?}"
    );
    assert_golden("repeated", &got, &want);
}

#[test]
fn nothing_to_outline_gives_no_points() {
    assert!(outline(&[], &options(0.0)).is_empty(), "no points");
    let flat = StrokeOptions {
        size: 0.0,
        ..options(0.0)
    };
    assert!(
        outline(&[(0.0, 0.0), (20.0, 0.0)], &flat).is_empty(),
        "size zero"
    );
}

#[test]
fn a_zigzag_caps_its_corner_joins_but_keeps_the_first() {
    let zigzag: Vec<(f32, f32)> = (0..200_u16)
        .map(|k| (f32::from(k), if k % 2 == 1 { 30.0 } else { 0.0 }))
        .collect();
    let got = outline(&zigzag, &options(0.0));
    assert!(got.len() <= 4 * 200 + 128, "{} points", got.len());
    assert!(
        got.iter().all(|p| p.0.is_finite() && p.1.is_finite()),
        "non-finite point"
    );
    // The first corner, at (1, 30), keeps upstream's 28-point round join of radius size / 2.
    let join = got
        .iter()
        .filter(|p| ((f64::from(p.0) - 1.0).hypot(f64::from(p.1) - 30.0) - 4.0).abs() < 1e-3)
        .count();
    assert_eq!(join, 28, "points on the first corner's join");
}

#[test]
fn degenerate_input_never_panics_or_makes_nan() {
    let cases: [&[(f32, f32)]; 4] = [
        &[(0.0, 0.0), (0.0, 0.0)],
        &[(0.0, 0.0), (1e-6, 0.0), (0.0, 0.0)],
        &[(0.0, 0.0), (10.0, 0.0), (0.0, 0.0), (10.0, 0.0)],
        &[(1.6e7, -1.6e7), (1.6e7, -1.6e7 + 0.1)],
    ];
    for points in cases {
        let got = outline(points, &options(0.0));
        assert!(!got.is_empty(), "{points:?}");
        assert!(
            got.iter().all(|p| p.0.is_finite() && p.1.is_finite()),
            "{points:?}: {got:?}"
        );
    }
}

/// Ink's outline: corner points added, the join budget still sized by the input.
fn ink_outline(points: &[(f64, f64)], options: &StrokeOptions) -> Vec<(f64, f64)> {
    let cornered = corner_points(points, f64::from(options.size));
    outline_for(&cornered, options, points.len())
}

#[test]
fn round_and_dense_strokes_outline_exactly_as_before() {
    let options = StrokeOptions {
        size: 6.0,
        ..options(0.0)
    };
    // Long chords that turn gently, and sharp turns on chords too short to pinch.
    let circle: Vec<(f64, f64)> = (0..=64)
        .map(|k| f64::from(k) * std::f64::consts::TAU / 64.0)
        .map(|a| (500.0 * a.cos(), 500.0 * a.sin()))
        .collect();
    let dense: Vec<(f64, f64)> = (0..400_u16)
        .map(|k| (f64::from(k) * 4.0, if k % 2 == 1 { 4.0 } else { 0.0 }))
        .collect();
    for (name, points) in [("circle", &circle), ("dense", &dense)] {
        assert_eq!(corner_points(points, 6.0), *points, "{name}: points");
        assert_eq!(
            ink_outline(points, &options),
            outline_f64(points, &options),
            "{name}: outline"
        );
    }
}

#[test]
fn every_sharp_long_corner_gets_one_point_and_the_outline_stays_capped() {
    let zigzag: Vec<(f64, f64)> = (0..2_000_u16)
        .map(|k| (f64::from(k), if k % 2 == 1 { 30.0 } else { 0.0 }))
        .collect();
    let options = options(0.0);
    let cornered = corner_points(&zigzag, f64::from(options.size));
    assert_eq!(
        cornered.len(),
        2 * zigzag.len() - 2,
        "one point per interior corner"
    );
    let got = ink_outline(&zigzag, &options);
    assert!(got.len() <= 6 * zigzag.len() + 128, "{} points", got.len());
    assert!(
        got.iter().all(|p| p.0.is_finite() && p.1.is_finite()),
        "non-finite point"
    );
}
