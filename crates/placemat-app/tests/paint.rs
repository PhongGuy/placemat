//! The pure half of painting: colours, the world-to-canvas map and the sets per detail.

use std::path::Path;

use gpui_kit::Rgba;
use placemat_app::viewer::paint::{
    MAX_CUBIC_LINES, Walk, cubic_lines, cubic_segments, flatten_tolerance, painted, rgba, to_px,
    walk,
};
use placemat_core::board::{Colour, read_file};
use placemat_core::scene::{Camera, Detail, FixedAdvance, Op, OpSet, Rect, Scene, SetKind};

#[test]
fn colours_scale_each_channel_to_one() {
    assert_eq!(
        rgba(Colour::rgba(0x1e, 0, 0xff, 0x80)),
        Rgba {
            r: 30.0 / 255.0,
            g: 0.0,
            b: 1.0,
            a: 128.0 / 255.0
        }
    );
    assert_eq!(rgba(Colour::rgb(0, 0, 0)).a, 1.0);
}

#[test]
fn local_points_land_on_the_canvas_through_the_camera() {
    let camera = Camera::new((0.0, 10.0), 2.0);
    assert_eq!(to_px((5.0, 5.0), (10.0, 20.0), camera), (30.0, 30.0));
    let far = Camera::new((16_777_216.0, 0.0), 30.0);
    assert_eq!(
        to_px((0.5, 0.0), (16_777_216.0, 0.0), far),
        (15.0, 0.0),
        "f64 keeps the half unit"
    );
}

#[test]
fn screen_length_sums_the_control_polygon() {
    let camera = Camera::new((0.0, 0.0), 2.0);
    let ops = [Op::Move(0.0, 0.0), Op::Line(3.0, 4.0), Op::Line(3.0, 8.0)];
    assert_eq!(walk(ops, (0.0, 0.0), camera, 1.0).len, 18.0);
    let curve = [
        Op::Move(0.0, 0.0),
        Op::Cubic([0.0, 0.0, 0.0, 0.0, 3.0, 4.0]),
    ];
    assert_eq!(
        walk(curve, (0.0, 0.0), Camera::new((0.0, 0.0), 1.0), 1.0).len,
        5.0
    );
    let two = [
        Op::Move(0.0, 0.0),
        Op::Line(1.0, 0.0),
        Op::Move(10.0, 0.0),
        Op::Line(11.0, 0.0),
    ];
    assert_eq!(
        walk(two, (0.0, 0.0), Camera::new((0.0, 0.0), 1.0), 1.0).len,
        2.0,
        "a Move does not count"
    );
}

#[test]
fn each_detail_paints_its_own_sets() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../placemat-core/tests/fixtures/boards/canonical/rect.board");
    let board = read_file(&path).unwrap().board;
    let scene = Scene::build(&board, &FixedAdvance::new(0.5, 1.25));
    let hachured = scene
        .visible(Rect::new(-1e9, -1e9, 1e9, 1e9))
        .next()
        .unwrap()
        .geometry;
    let full: Vec<SetKind> = painted(hachured, Detail::Full).map(|s| s.kind).collect();
    assert!(
        full.contains(&SetKind::Sketch) && full.contains(&SetKind::Stroke),
        "{full:?}"
    );
    let simple: Vec<SetKind> = painted(hachured, Detail::Simple).map(|s| s.kind).collect();
    assert!(
        !simple.is_empty() && simple.iter().all(|k| *k == SetKind::Stroke),
        "{simple:?}"
    );
    assert_eq!(painted(hachured, Detail::Dot).count(), 0);
}

#[test]
fn simple_paints_the_outline_strokes_not_the_rough_ones() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../placemat-core/tests/fixtures/boards/canonical/rect.board");
    let board = read_file(&path).unwrap().board;
    let scene = Scene::build(&board, &FixedAdvance::new(0.5, 1.25));
    // The first rect has roughness 1, so its rough and outline strokes differ.
    let g = scene
        .visible(Rect::new(-1e9, -1e9, 1e9, 1e9))
        .next()
        .unwrap()
        .geometry;
    let strokes = |sets: &[OpSet]| -> Vec<Vec<Op>> {
        sets.iter()
            .filter(|s| s.kind == SetKind::Stroke)
            .map(|s| s.ops().collect::<Vec<_>>())
            .collect()
    };
    let simple: Vec<Vec<Op>> = painted(g, Detail::Simple)
        .map(|s| s.ops().collect::<Vec<_>>())
        .collect();
    assert_eq!(simple, strokes(&g.outline));
    assert_ne!(simple, strokes(&g.rough));
}

#[test]
fn a_straight_cubic_flattens_to_one_line() {
    let p = [(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (3.0, 0.0)];
    assert_eq!(cubic_segments(p, 2.0, 1.5), 1, "no curvature, one line");
}

#[test]
fn a_bent_cubic_flattens_by_the_root_of_its_curvature() {
    // Second differences of 8 * sqrt(2) px: ceil(sqrt(11.3 / 2)) = 3 at scale 1.
    let p = [(0.0, 0.0), (0.0, 8.0), (8.0, 8.0), (8.0, 0.0)];
    assert_eq!(cubic_segments(p, 1.0, 1.5), 3, "scale 1");
    assert_eq!(
        cubic_segments(p, 4.0, 1.5),
        5,
        "scale 4: ceil(sqrt(45.3 / 2))"
    );
    let huge = [(0.0, 0.0), (0.0, 1e6), (1e6, 1e6), (1e6, 0.0)];
    assert_eq!(cubic_segments(huge, 2.0, 1.5), MAX_CUBIC_LINES, "capped");
    assert_eq!(MAX_CUBIC_LINES, 64);
}

#[test]
fn ink_paints_at_full_and_simple_and_simple_still_skips_arrowhead_solids() {
    let scene_of = |name: &str| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../placemat-core/tests/fixtures/boards/canonical")
            .join(name);
        Scene::build(
            &read_file(&path).unwrap().board,
            &FixedAdvance::new(0.5, 1.25),
        )
    };
    let all = Rect::new(-1e9, -1e9, 1e9, 1e9);
    let freedraw = scene_of("freedraw.board");
    let g = freedraw.visible(all).next().unwrap().geometry;
    for detail in [Detail::Full, Detail::Simple] {
        let kinds: Vec<SetKind> = painted(g, detail).map(|s| s.kind).collect();
        assert_eq!(kinds, [SetKind::Ink], "{detail:?}");
    }
    let heads = scene_of("heads.board");
    let mut solids = 0;
    for v in heads.visible(all) {
        solids += painted(v.geometry, Detail::Full)
            .filter(|s| s.kind == SetKind::Solid)
            .count();
        assert!(
            painted(v.geometry, Detail::Simple).all(|s| s.kind == SetKind::Stroke),
            "{}",
            v.id
        );
    }
    assert!(solids > 0, "heads.board paints Solid heads at Full");
}

#[test]
fn a_cubic_flattens_by_its_shape_alone() {
    let bent = [(0.0, 8.0), (8.0, 8.0), (8.0, 0.0)];
    assert_eq!(
        cubic_lines((0.0, 0.0), bent, 1.0, 1.0),
        3,
        "as cubic_segments at scale 1"
    );
    let far = bent.map(|(x, y)| (x + 1.0e6 + 0.3, y - 1.0e6 + 0.7));
    assert_eq!(
        cubic_lines((1.0e6 + 0.3, -1.0e6 + 0.7), far, 1.0, 1.0),
        3,
        "far from the origin"
    );
    // Zoom 4 tolerates 3 / 4 = 0.75 px: ceil(sqrt(6 * 45.3 / (8 * 0.75))) = ceil(6.73) = 7.
    assert_eq!(
        cubic_lines((0.0, 0.0), bent, 4.0, 1.0),
        7,
        "zoom 4 is scale 4's polygon at its own tolerance"
    );
}

#[test]
fn the_tolerance_stays_coarse_up_to_twice_magnified() {
    assert_eq!(flatten_tolerance(1.0, 1.0), 1.5);
    assert_eq!(flatten_tolerance(1.0, 2.0), 1.5);
    assert_eq!(flatten_tolerance(0.1, 1.0), 1.5);
}

#[test]
fn the_tolerance_bottoms_out_from_twelve_times_magnified() {
    assert_eq!(flatten_tolerance(6.0, 2.0), 0.25);
    assert_eq!(flatten_tolerance(30.0, 2.0), 0.25);
}

#[test]
fn the_tolerance_is_three_over_magnification_between() {
    assert_eq!(flatten_tolerance(2.0, 2.0), 0.75);
    assert_eq!(flatten_tolerance(4.0, 1.0), 0.75);
}

#[test]
fn the_tolerance_never_grows_with_magnification() {
    let mut last = f64::INFINITY;
    for i in 1..=4000 {
        let t = flatten_tolerance(f64::from(i) * 0.01, 1.0);
        assert!(t <= last, "k {}: {t} after {last}", f64::from(i) * 0.01);
        last = t;
    }
}

#[test]
fn the_tolerance_never_jumps() {
    for i in 50..2000 {
        let k = f64::from(i) * 0.01;
        let step = (flatten_tolerance(k, 1.0) - flatten_tolerance(k + 0.01, 1.0)).abs();
        assert!(step <= 0.01, "k {k}: jumps {step}");
    }
}

#[test]
fn a_broken_magnification_takes_the_finest_tolerance() {
    for (zoom, scale) in [
        (f64::NAN, 1.0),
        (1.0, f64::NAN),
        (f64::INFINITY, 1.0),
        (1.0, f64::INFINITY),
        (0.0, 1.0),
        (1.0, 0.0),
        (-1.0, 1.0),
    ] {
        assert_eq!(flatten_tolerance(zoom, scale), 0.25, "{zoom} x {scale}");
    }
}

#[test]
fn a_walk_counts_the_same_under_any_pan() {
    // A bent cubic and a line far out: only the box may follow the camera.
    let (x, y) = (1.0e6, -2.0e6);
    let ops = [
        Op::Move(x + 0.3, y + 0.7),
        Op::Cubic([x + 8.1, y + 0.2, x + 16.9, y + 9.4, x + 24.4, y + 3.3]),
        Op::Line(x + 31.7, y + 12.9),
    ];
    let at = |o: (f64, f64)| walk(ops, (0.0, 0.0), Camera::new(o, 3.7), 2.0);
    let counts = |w: Walk| (w.len, w.l1, w.segments, w.subpaths, w.fill_curves);
    let base = at((x, y));
    for pan in [
        (0.123, 0.0),
        (-917.31, 44.07),
        (1.0e6 / 3.0, -7.77e5),
        (-1.0e6, 2.0e6),
    ] {
        let moved = at((x + pan.0, y + pan.1));
        assert_eq!(counts(moved), counts(base), "{pan:?}");
    }
}
