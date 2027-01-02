//! roughr behind Placemat's op type: determinism, local coordinates, degenerate shapes, the caps.

use roughr::generator::Generator;

use super::coord::{Coord, PRECISE_EXTENT, Precision, local_extent};
use super::fill::guarded_set;
use super::{
    Built, Depth, FillKey, Style, arrow, build, checked, guarded, hachure_gap, has_fill_lines,
    left_out, options, path, points, resolve, tips,
};
use crate::board::{
    Anchor, Arrow, ArrowEnd, Board, Boxed, COORD_MAX, Colour, Dash, Element, ElementId, Fill,
    FillStyle, Head, Kind, Path, Point, Seed, Size, Text, ZKey,
};
use crate::crash::is_caught;
use crate::scene::freehand::SIZE_FACTOR;
use crate::scene::{FixedAdvance, Geometry, Op, Op32, OpSet, Paint, Rect, SetKind, set_paint};

const M: i32 = 1 << 24;
/// Ops one element may hold at the edge of every range, outline included.
const OPS_MAX: usize = 60_000;
const STUB: FixedAdvance = FixedAdvance::new(0.5, 1.25);
/// The plain closed 10 x 5 box.
const PLAIN: [Op; 5] = [
    Op::Move(0.0, 0.0),
    Op::Line(10.0, 0.0),
    Op::Line(10.0, 5.0),
    Op::Line(0.0, 5.0),
    Op::Line(0.0, 0.0),
];

fn el(seed: u32, kind: Kind) -> Element {
    let (id, z) = (ElementId::new("e").unwrap(), ZKey::new("a1").unwrap());
    Element::new(id, Seed::new(seed).unwrap(), z, kind)
}

fn boxed(at: (i32, i32), size: (i32, i32), style: Option<FillStyle>) -> Boxed {
    let mut b = Boxed::new(Point::new(at.0, at.1), Size::new(size.0, size.1));
    if let Some(style) = style {
        b.fill = Fill::Colour {
            colour: Colour::rgb(0, 0, 0),
            style,
        };
    }
    b
}

fn built(e: &Element) -> Built {
    build(e, &Board::new(), &STUB, Depth::Full)
}

fn values(g: &Geometry) -> Vec<f64> {
    let sets = g.rough.iter().chain(&g.outline);
    sets.flat_map(OpSet::ops)
        .flat_map(|op| match op {
            Op::Move(x, y) | Op::Line(x, y) => vec![x, y],
            Op::Cubic(c) => c.to_vec(),
        })
        .collect()
}

fn op_count(g: &Geometry) -> usize {
    g.rough
        .iter()
        .chain(&g.outline)
        .map(|s| s.ops().len())
        .sum()
}

fn is_dot(sets: &[OpSet]) -> bool {
    matches!(sets, [s] if s.kind == SetKind::Stroke
        && matches!(s.ops().collect::<Vec<_>>().as_slice(), [Op::Move(..), Op::Cubic(_), Op::Cubic(_), Op::Cubic(_), Op::Cubic(_)]))
}

fn within_caps(g: &Geometry) -> bool {
    !g.fallback && op_count(g) <= OPS_MAX && values(g).iter().all(|v| v.is_finite())
}

#[test]
fn the_same_element_gives_the_same_ops_and_another_seed_does_not() {
    let kind = Kind::Rect(boxed((0, 0), (200, 100), Some(FillStyle::Hachure)));
    let a = built(&el(7, kind.clone()));
    assert_eq!(a.geometry, built(&el(7, kind.clone())).geometry);
    assert_ne!(a.geometry.rough, built(&el(8, kind)).geometry.rough);
}

#[test]
fn ops_are_local_to_the_normalised_box() {
    let b = built(&el(7, Kind::Ellipse(boxed((100, 50), (-200, -100), None))));
    assert_eq!(b.origin, (-100.0, -50.0));
    for v in values(&b.geometry) {
        assert!((-20.0..=220.0).contains(&v), "{v} is not local to the box");
    }
    let r = b.bounds;
    assert!(
        r.x0 <= -100.0 && r.y0 <= -50.0 && r.x1 >= 100.0 && r.y1 >= 50.0,
        "{r:?}"
    );
}

#[test]
fn a_rect_outline_is_its_plain_closed_box() {
    let g = built(&el(7, Kind::Rect(boxed((0, 0), (10, 5), None)))).geometry;
    assert!(
        matches!(g.outline.as_slice(), [s] if s.ops().eq(PLAIN)),
        "{g:?}"
    );
}

#[test]
fn a_flat_box_draws_one_unfilled_line() {
    let body = boxed((0, 0), (200, 0), Some(FillStyle::CrossHatch));
    for kind in [
        Kind::Rect(body.clone()),
        Kind::Ellipse(body.clone()),
        Kind::Diamond(body),
    ] {
        let g = built(&el(7, kind)).geometry;
        assert!(
            !g.fallback && g.rough.iter().all(|s| s.kind == SetKind::Stroke),
            "{g:?}"
        );
        assert!(
            matches!(g.outline.as_slice(), [s] if matches!(s.ops().collect::<Vec<_>>().as_slice(), [Op::Move(..), Op::Line(..)])),
            "{g:?}"
        );
    }
}

#[test]
fn a_zero_box_and_a_path_under_two_distinct_points_draw_dots() {
    let at = Point::new(5, 5);
    let kinds = [
        Kind::Rect(boxed((5, 5), (0, 0), Some(FillStyle::Hachure))),
        Kind::Line(Path::new(at, vec![])),
        Kind::Line(Path::new(at, vec![Point::new(10, 10); 3])),
    ];
    for kind in kinds {
        let g = built(&el(7, kind)).geometry;
        assert!(is_dot(&g.rough) && g.rough == g.outline, "{g:?}");
    }
}

#[test]
fn duplicate_consecutive_points_are_dropped() {
    let line = |pts: &[(i32, i32)]| {
        let points = pts.iter().map(|&(x, y)| Point::new(x, y)).collect();
        Kind::Line(Path::new(Point::new(0, 0), points))
    };
    let a = built(&el(
        7,
        line(&[(0, 0), (0, 0), (1000, 0), (1000, 0), (1000, 500)]),
    ));
    let b = built(&el(7, line(&[(0, 0), (1000, 0), (1000, 500)])));
    assert_eq!(a.geometry, b.geometry);
}

#[test]
fn the_hachure_gap_keeps_roughrs_default_and_caps_the_line_count() {
    assert_eq!(hachure_gap(2.0, 200.0), 8.0);
    assert_eq!(hachure_gap(0.0, 10.0), 0.1);
    assert_eq!(hachure_gap(0.0, 16_777_216.0), 16_777_216.0 / 2000.0);
}

#[test]
fn filled_boxes_at_the_limit_stay_under_the_op_cap() {
    let styles = [
        FillStyle::Hachure,
        FillStyle::CrossHatch,
        FillStyle::Solid,
        FillStyle::Zigzag,
    ];
    for style in styles {
        for (width, roughness) in [(0, 0), (1000, 100)] {
            for (at, size) in [((-M, -M), (M, M)), ((M, M), (-M, -1))] {
                let body = boxed(at, size, Some(style));
                for kind in [
                    Kind::Rect(body.clone()),
                    Kind::Ellipse(body.clone()),
                    Kind::Diamond(body),
                ] {
                    let mut e = el(7, kind);
                    (e.stroke.width, e.stroke.roughness) = (width, roughness);
                    let g = built(&e).geometry;
                    assert!(within_caps(&g), "{style:?} {size:?}: {} ops", op_count(&g));
                }
            }
        }
    }
}

#[test]
fn the_longest_paths_stay_under_the_op_cap() {
    let t = 10 * M;
    let mut rng = fastrand::Rng::with_seed(1);
    let points: Vec<Point> = (0..10_000)
        .map(|_| Point::new(rng.i32(-t..=t), rng.i32(-t..=t)))
        .collect();
    let kinds = [Kind::Line(Path::new(Point::new(M, -M), points))];
    for kind in kinds {
        let mut e = el(7, kind);
        (e.stroke.width, e.stroke.roughness) = (1000, 100);
        let g = built(&e).geometry;
        assert!(within_caps(&g), "{} ops", op_count(&g));
    }
}

#[test]
fn a_freedraw_is_one_ink_polygon_painted_and_outlined_alike() {
    let at = Point::new(5, 5);
    let kinds = [
        Kind::Freedraw(Path::new(at, vec![])),
        Kind::Freedraw(Path::new(at, vec![Point::new(10, 10)])),
        Kind::Freedraw(Path::new(
            at,
            vec![Point::new(0, 0), Point::new(200, 0), Point::new(200, 100)],
        )),
    ];
    for kind in kinds {
        let g = built(&el(7, kind)).geometry;
        let [set] = g.rough.as_slice() else {
            panic!("one set: {g:?}");
        };
        assert_eq!(set.kind, SetKind::Ink);
        assert_eq!(g.rough, g.outline, "Simple and hit see the painted ink");
        assert!(matches!(set.ops().next(), Some(Op::Move(..))), "{set:?}");
        assert!(
            set.ops().skip(1).all(|op| matches!(op, Op::Line(..))),
            "{set:?}"
        );
        assert!(within_caps(&g), "{g:?}");
    }
}

#[test]
fn a_freedraw_keeps_its_deduped_points_as_a_spine_stroke() {
    let at = Point::new(5, 5);
    let pts = [(0, 0), (0, 0), (200, 0), (200, 100), (200, 100), (0, 100)];
    let points = pts.iter().map(|&(x, y)| Point::new(x, y)).collect();
    let g = built(&el(7, Kind::Freedraw(Path::new(at, points)))).geometry;
    let Some(spine) = g.spine.as_ref() else {
        panic!("a spine: {g:?}");
    };
    assert_eq!(spine.kind, SetKind::Stroke);
    assert_eq!(
        spine.ops().collect::<Vec<_>>(),
        [
            Op::Move(0.0, 0.0),
            Op::Line(20.0, 0.0),
            Op::Line(20.0, 10.0),
            Op::Line(0.0, 10.0)
        ],
        "a move, then n - 1 lines over the deduped points"
    );
    for few in [
        vec![],
        vec![Point::new(10, 10)],
        vec![Point::new(10, 10); 3],
    ] {
        let g = built(&el(7, Kind::Freedraw(Path::new(at, few)))).geometry;
        assert_eq!(g.spine, None, "under two distinct points: {g:?}");
        assert_eq!(g.rough.len(), 1, "still inks its dot");
    }
    let line = Kind::Line(Path::new(at, vec![Point::new(0, 0), Point::new(10, 0)]));
    assert_eq!(
        built(&el(7, line)).geometry.spine,
        None,
        "only ink has a spine"
    );
}

#[test]
fn ink_is_as_wide_as_the_stroke_width_times_the_size_factor() {
    let flat = Kind::Freedraw(Path::new(
        Point::new(0, 0),
        vec![Point::new(0, 0), Point::new(1000, 0)],
    ));
    for width in [10_u16, 40] {
        let mut e = el(7, flat.clone());
        e.stroke.width = width;
        let g = built(&e).geometry;
        let reach = g.outline.iter().flat_map(|s| s.ops().flat_map(points));
        let reach = reach.map(|(_, y)| y.abs()).fold(0.0_f64, f64::max);
        let half = f64::from(f32::from(width) / 10.0 * SIZE_FACTOR / 2.0);
        assert!(
            (reach - half).abs() < 1e-3,
            "width {width}: reach {reach}, want {half}"
        );
    }
}

#[test]
fn the_longest_freedraw_inks_within_its_outline_bound() {
    let t = 10 * M;
    let mut rng = fastrand::Rng::with_seed(1);
    let points: Vec<Point> = (0..10_000)
        .map(|_| Point::new(rng.i32(-t..=t), rng.i32(-t..=t)))
        .collect();
    let n = points.len();
    let mut e = el(7, Kind::Freedraw(Path::new(Point::new(-M, M), points)));
    (e.stroke.width, e.stroke.roughness) = (1000, 100);
    let g = built(&e).geometry;
    assert!(
        !g.fallback && values(&g).iter().all(|v| v.is_finite()),
        "fell back or not finite"
    );
    // Deliberately above OPS_MAX: ink's bound is the outline cap, `6n + 128`, for rough and outline.
    assert!(op_count(&g) <= 2 * (6 * n + 128), "{} ops", op_count(&g));
    let spine = g.spine.as_ref().map_or(0, |s| s.ops().len());
    assert!(spine <= n, "the spine is one op per point: {spine}");
}

/// The ink polygon's width across the stroke at each sample: a ray along the normal of the
/// segment `a -> b`, through the point `t` of the way along it, meets the polygon's edges; the
/// nearest crossing on each side bounds the ink there.
fn ink_widths(g: &Geometry, a: (f64, f64), b: (f64, f64), ts: &[f64]) -> Vec<f64> {
    let [set] = g.outline.as_slice() else {
        panic!("one ink set: {g:?}");
    };
    let poly: Vec<(f64, f64)> = set.ops().flat_map(points).collect();
    let len = (b.0 - a.0).hypot(b.1 - a.1);
    let u = ((b.0 - a.0) / len, (b.1 - a.1) / len);
    let n = (-u.1, u.0);
    ts.iter()
        .map(|&t| {
            let c = (a.0 + u.0 * len * t, a.1 + u.1 * len * t);
            let (mut above, mut below) = (f64::INFINITY, f64::INFINITY);
            for (&p, &q) in poly.iter().zip(poly.iter().cycle().skip(1)) {
                // Solve c + s n = p + r (q - p) for s, with r in [0, 1].
                let e = (q.0 - p.0, q.1 - p.1);
                let den = n.0 * e.1 - n.1 * e.0;
                if den.abs() < 1e-12 {
                    continue;
                }
                let w = (p.0 - c.0, p.1 - c.1);
                let s = (w.0 * e.1 - w.1 * e.0) / den;
                let r = (w.0 * n.1 - w.1 * n.0) / den;
                if (0.0..=1.0).contains(&r) {
                    if s >= 0.0 {
                        above = above.min(s);
                    } else {
                        below = below.min(-s);
                    }
                }
            }
            above + below
        })
        .collect()
}

/// A freedraw through `corners`, given in world units, inked at `width` tenths.
fn sparse_ink(corners: &[(f64, f64)], width: u16) -> Geometry {
    let tenths = |v: f64| (v * 10.0).round() as i32;
    let pts = corners
        .iter()
        .map(|&(x, y)| Point::new(tenths(x), tenths(y)));
    let mut e = el(
        7,
        Kind::Freedraw(Path::new(Point::new(0, 0), pts.collect())),
    );
    e.stroke.width = width;
    built(&e).geometry
}

/// Asserts the ink stays `size` wide at each sample along each segment of `corners`.
fn assert_even_ink(corners: &[(f64, f64)], width: u16, ts: &[f64]) {
    let g = sparse_ink(corners, width);
    let size = f64::from(f32::from(width) / 10.0 * SIZE_FACTOR);
    for (&a, &b) in corners.iter().zip(corners.iter().skip(1)) {
        let widths = ink_widths(&g, a, b, ts);
        assert!(
            widths.iter().all(|w| (w - size).abs() <= 0.01),
            "width {width}, segment {a:?} -> {b:?}: {widths:?}, want {size}"
        );
    }
}

#[test]
fn sparse_ink_keeps_its_width_along_every_side_of_a_square() {
    let square = [
        (0.0, 0.0),
        (200.0, 0.0),
        (200.0, 250.0),
        (0.0, 250.0),
        (0.0, 0.0),
        (-50.0, 0.0),
    ];
    assert_even_ink(&square, 40, &[0.1, 0.25, 0.5, 0.75, 0.9]);
}

#[test]
fn a_right_angle_no_longer_pinches_sparse_ink_at_any_width() {
    for width in [1_u16, 40, 1000] {
        // Sides 40 sizes long, sampled right up to one size short of the corner.
        let side = 40.0 * f64::from(f32::from(width) / 10.0 * SIZE_FACTOR);
        let ell = [(0.0, 0.0), (side, 0.0), (side, side)];
        assert_even_ink(&ell, width, &[0.25, 0.5, 0.75, 0.975]);
    }
}

#[test]
fn non_finite_geometry_falls_back_to_the_plain_box() {
    let ops = vec![Op::Move(0.0, 0.0), Op::Line(f64::NAN, 1.0)];
    let bad = Geometry {
        rough: vec![OpSet::new(SetKind::Stroke, ops)],
        ..Geometry::default()
    };
    let g = checked(bad, 10.0, 5.0);
    assert!(g.fallback && g.rough == g.outline, "{g:?}");
    assert!(
        matches!(g.rough.as_slice(), [s] if s.ops().eq(PLAIN)),
        "{g:?}"
    );
    let good = built(&el(7, Kind::Rect(boxed((0, 0), (10, 5), None)))).geometry;
    assert_eq!(checked(good.clone(), 10.0, 5.0), good);
}

#[test]
fn a_panic_in_generation_falls_back_to_the_plain_box() {
    let g = guarded(|| panic!("a roughr bug"), 10.0, 5.0);
    assert!(g.fallback && g.rough == g.outline, "{g:?}");
    assert!(
        matches!(g.rough.as_slice(), [s] if s.ops().eq(PLAIN)),
        "{g:?}"
    );
    let good = built(&el(7, Kind::Rect(boxed((0, 0), (10, 5), None)))).geometry;
    assert_eq!(guarded(|| good.clone(), 10.0, 5.0), good);
}

// The panic hook must know these from a crash, or each would cost a report and a wait.
#[test]
fn both_guards_mark_what_they_run_as_caught() {
    let (mut shape, mut fill) = (false, false);
    guarded(
        || {
            shape = is_caught();
            panic!("a roughr bug")
        },
        10.0,
        5.0,
    );
    let none = guarded_set(|| {
        fill = is_caught();
        panic!("a roughr bug")
    });
    assert!(none.is_none(), "a set from a panic");
    assert!(shape && fill, "shape: {shape}, fill: {fill}");
}

fn text(at: (i32, i32), content: &str, size: u16) -> Kind {
    let mut t = Text::new(Point::new(at.0, at.1), content.to_owned());
    t.font.size = size;
    Kind::Text(t)
}

fn bound(target: &str, x: u16, y: u16) -> ArrowEnd {
    ArrowEnd::Bound {
        target: ElementId::new(target).unwrap(),
        anchor: Anchor::new(x, y),
    }
}

fn straight(from: ArrowEnd, to: ArrowEnd) -> Element {
    let mut e = el(7, Kind::Arrow(Arrow::new(from, to)));
    e.stroke.roughness = 0;
    e
}

fn shaft(dx: f64, dy: f64) -> Vec<OpSet> {
    vec![OpSet::new(
        SetKind::Stroke,
        vec![Op::Move(0.0, 0.0), Op::Line(dx, dy)],
    )]
}

fn named(id: &str, kind: Kind) -> Element {
    Element::new(
        ElementId::new(id).unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        kind,
    )
}

#[test]
fn a_text_is_its_measured_block_with_no_ops() {
    let b = built(&el(7, text((10, 20), "abcd\nef", 200)));
    assert_eq!(b.origin, (10.0, 20.0));
    assert_eq!(b.bounds, Rect::new(10.0, 20.0, 50.0, 70.0));
    let label = b.geometry.label.clone().unwrap();
    let texts: Vec<&str> = label.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["abcd", "ef"]);
    assert_eq!((label.world_size, label.at), (20.0, (0.0, 0.0)));
    assert!(
        b.geometry.rough.is_empty() && b.geometry.outline.is_empty(),
        "{:?}",
        b.geometry
    );
    let zero = built(&el(7, text((10, 20), "abcd", 0)));
    assert_eq!(zero.bounds, Rect::new(10.0, 20.0, 10.0, 20.0));
}

#[test]
fn a_box_label_is_centred_and_an_empty_one_is_none() {
    let mut body = boxed((0, 0), (200, 100), None);
    body.label = Some("ab".to_owned());
    let label = built(&el(7, Kind::Rect(body.clone())))
        .geometry
        .label
        .unwrap();
    assert_eq!((label.world_size, label.at), (20.0, (90.0, 37.5)));
    body.label = Some(String::new());
    assert_eq!(built(&el(7, Kind::Rect(body))).geometry.label, None);
}

#[test]
fn bound_ends_sit_on_their_targets_at_the_anchor() {
    let mut board = Board::new();
    board
        .insert(named("a", Kind::Rect(boxed((0, 0), (200, 100), None))))
        .unwrap();
    board
        .insert(named("b", Kind::Rect(boxed((400, 0), (200, 100), None))))
        .unwrap();
    board
        .insert(named("t", text((1000, 0), "abcd", 200)))
        .unwrap();
    let ab = build(
        &straight(bound("a", 10_000, 5_000), bound("b", 0, 5_000)),
        &board,
        &STUB,
        Depth::Full,
    );
    assert_eq!(
        (ab.origin, ab.geometry.outline),
        ((205.0, 50.0), shaft(190.0, 0.0))
    );
    // The text block spans 1000..1040 by 0..25.
    assert_eq!(
        resolve(&bound("t", 5_000, 10_000), &board, &STUB),
        (1020.0, 25.0)
    );
}

#[test]
fn a_bound_end_stops_a_gap_short_unless_the_shaft_is_short() {
    let mut board = Board::new();
    for (id, x) in [("a", 0), ("b", 400), ("c", 205)] {
        let body = Kind::Rect(boxed((x, 0), (200, 100), None));
        board.insert(named(id, body)).unwrap();
    }
    let at = |e: &Element| {
        let b = build(e, &board, &STUB, Depth::Full);
        (b.origin, b.geometry.outline)
    };
    // Width 2 gives a gap of 4 + 20 / 20 = 5 at each bound end.
    let ab = straight(bound("a", 10_000, 5_000), bound("b", 0, 5_000));
    assert_eq!(at(&ab), ((205.0, 50.0), shaft(190.0, 0.0)));
    let fb = straight(ArrowEnd::Free(Point::new(100, 50)), bound("b", 0, 5_000));
    assert_eq!(at(&fb), ((100.0, 50.0), shaft(295.0, 0.0)));
    let mut wide = ab.clone();
    wide.stroke.width = 100;
    assert_eq!(at(&wide), ((209.0, 50.0), shaft(182.0, 0.0)));
    // a and c are five units apart, under two gaps.
    let ac = straight(bound("a", 10_000, 5_000), bound("c", 0, 5_000));
    assert_eq!(at(&ac), ((200.0, 50.0), shaft(5.0, 0.0)));
}

#[test]
fn a_missing_target_resolves_to_the_board_origin() {
    let e = straight(
        ArrowEnd::Free(Point::new(100, 100)),
        bound("gone", 5_000, 5_000),
    );
    let b = build(&e, &Board::new(), &STUB, Depth::Full);
    assert_eq!(
        (b.origin, b.geometry.outline),
        ((100.0, 100.0), shaft(-100.0, -100.0))
    );
}

/// A free arrow from (0, 0) to (300, 0) with the given heads.
fn headed(start: Head, end: Head) -> Element {
    let mut a = Arrow::new(
        ArrowEnd::Free(Point::new(0, 0)),
        ArrowEnd::Free(Point::new(300, 0)),
    );
    (a.heads.start, a.heads.end) = (start, end);
    el(7, Kind::Arrow(a))
}

fn kinds(sets: &[OpSet]) -> Vec<SetKind> {
    sets.iter().map(|s| s.kind).collect()
}

#[test]
fn line_heads_add_one_set_filled_heads_two_and_a_zero_length_arrow_is_a_dot() {
    for (head, sets) in [
        (Head::Arrow, 1),
        (Head::Bar, 1),
        (Head::Triangle, 2),
        (Head::Dot, 2),
    ] {
        let one = built(&headed(Head::None, head)).geometry.rough.len();
        assert_eq!(one, 1 + sets, "{head:?}");
        let both = built(&headed(head, head)).geometry.rough.len();
        assert_eq!(both, 1 + 2 * sets, "{head:?}");
    }
    let point = ArrowEnd::Free(Point::new(5, 5));
    let g = built(&el(7, Kind::Arrow(Arrow::new(point.clone(), point)))).geometry;
    assert!(is_dot(&g.rough), "{g:?}");
}

#[test]
fn a_filled_head_is_a_solid_set_then_its_stroke() {
    for head in [Head::Triangle, Head::Dot] {
        let g = built(&headed(Head::None, head)).geometry;
        assert_eq!(
            kinds(&g.rough),
            [SetKind::Stroke, SetKind::Solid, SetKind::Undashed],
            "{head:?}"
        );
    }
}

#[test]
fn a_dashed_or_dotted_arrow_keeps_its_shaft_a_stroke_and_draws_every_head_undashed() {
    for dash in [Dash::Dashed, Dash::Dotted] {
        for head in [Head::Arrow, Head::Bar, Head::Dot, Head::Triangle] {
            let mut e = headed(head, head);
            e.stroke.dash = dash;
            let rough = built(&e).geometry.rough;
            let (shaft, heads) = rough.split_first().unwrap();
            assert_eq!(shaft.kind, SetKind::Stroke, "{dash:?} {head:?}");
            assert!(
                !heads.is_empty()
                    && heads
                        .iter()
                        .all(|s| matches!(s.kind, SetKind::Solid | SetKind::Undashed)),
                "{dash:?} {head:?}: {:?}",
                kinds(heads)
            );
        }
    }
}

#[test]
fn dashed_and_dotted_strokes_draw_in_one_pass_half_a_unit_wider() {
    // (one pass, painted width) per dash style for a 2-unit stroke, as Excalidraw draws them.
    let line = Kind::Line(Path::new(
        Point::new(0, 0),
        vec![Point::new(0, 0), Point::new(4000, 0)],
    ));
    let mut passes = Vec::new();
    for (dash, one_pass, wide) in [
        (Dash::Solid, false, 2.0),
        (Dash::Dashed, true, 2.5),
        (Dash::Dotted, true, 2.5),
    ] {
        let mut e = el(7, line.clone());
        e.stroke.dash = dash;
        let o = options(&Style::of(&e), None, 0.0);
        assert_eq!(o.disable_multi_stroke, Some(one_pass), "{dash:?}");
        for kind in [SetKind::Stroke, SetKind::Undashed] {
            let (paint, _) = set_paint(kind, &e.stroke, 1.0);
            assert!(
                matches!(paint, Paint::Stroke { width, .. } if width == wide),
                "{dash:?} {kind:?}: {paint:?}"
            );
        }
        let (paint, _) = set_paint(SetKind::Sketch, &e.stroke, 1.0);
        assert!(
            matches!(paint, Paint::Stroke { width, .. } if width == 1.0),
            "{dash:?}: the fill keeps the stored width, {paint:?}"
        );
        let rough = built(&e).geometry.rough;
        passes.push(rough.iter().map(|s| s.ops().len()).sum::<usize>());
    }
    let [solid, dashed, dotted]: [usize; 3] = passes.try_into().unwrap();
    assert_eq!(
        dashed * 2,
        solid,
        "one pass is half the rough ops: {solid} {dashed}"
    );
    assert_eq!(dashed, dotted);
}

#[test]
fn a_solid_head_traces_its_outline_as_one_closed_path() {
    for head in [Head::Triangle, Head::Dot] {
        let mut e = headed(head, head);
        e.stroke.roughness = 20;
        let g = built(&e).geometry;
        for pair in [g.rough.get(1..3).unwrap(), g.rough.get(3..5).unwrap()] {
            let (solid, outline) = (pair.first().unwrap(), pair.last().unwrap());
            // The fill keeps every outline point; only a later subpath's Move joins as a Line.
            let joined: Vec<Op> = outline
                .ops()
                .enumerate()
                .map(|(i, op)| match op {
                    Op::Move(x, y) if i > 0 => Op::Line(x, y),
                    Op::Move(..) | Op::Line(..) | Op::Cubic(_) => op,
                })
                .collect();
            assert_eq!(solid.ops().collect::<Vec<_>>(), joined, "{head:?}");
        }
    }
}

#[test]
fn a_triangle_head_keeps_its_tip_and_wings_exact() {
    let mut e = headed(Head::None, Head::Triangle);
    (e.stroke.width, e.stroke.roughness) = (40, 30);
    let g = built(&e).geometry;
    // Head length max(10, 4 * 4) = 16, wings 25 degrees either side of the shaft.
    let (sin, cos) = 25f32.to_radians().sin_cos();
    let (tip, left, right) = (
        (0.0, 0.0),
        (-(16.0 * cos), -(16.0 * sin)),
        (-(16.0 * cos), 16.0 * sin),
    );
    let head = g.rough.get(2).unwrap();
    assert_eq!(head.at, (300.0, 0.0), "the head sits at the shaft's end");
    let outline: Vec<Op> = head.ops().collect();
    let ends: Vec<(f64, f64)> = outline
        .iter()
        .map(|op| match *op {
            Op::Move(x, y) | Op::Line(x, y) | Op::Cubic([.., x, y]) => (x, y),
        })
        .collect();
    let want =
        [tip, left, left, right, right, tip].map(|(x, y): (f32, f32)| (f64::from(x), f64::from(y)));
    assert_eq!(ends, want, "{outline:?}");
}

#[test]
fn filling_heads_leaves_the_shaft_and_the_line_heads_unchanged() {
    for line in [Head::Arrow, Head::Bar] {
        let plain = built(&headed(line, Head::None)).geometry.rough;
        for filled in [Head::Triangle, Head::Dot] {
            let rough = built(&headed(line, filled)).geometry.rough;
            assert_eq!(rough.get(..2), plain.get(..2), "{line:?} with {filled:?}");
        }
    }
}

#[test]
fn an_arrow_label_is_centred_on_the_shaft() {
    let mut a = Arrow::new(
        ArrowEnd::Free(Point::new(0, 0)),
        ArrowEnd::Free(Point::new(300, 0)),
    );
    a.label = Some("ab".to_owned());
    let b = built(&el(7, Kind::Arrow(a)));
    assert_eq!(b.geometry.label.unwrap().at, (140.0, -12.5));
    assert!(
        b.bounds.y0 <= -12.5 && b.bounds.y1 >= 12.5,
        "{:?}",
        b.bounds
    );
}

#[test]
fn a_dot_head_is_a_filled_circle_as_wide_as_the_chevron() {
    let mut e = headed(Head::None, Head::Dot);
    (e.stroke.width, e.stroke.roughness) = (20, 0);
    let b = built(&e);
    // Head length max(10, 4 * 2) = 10, so the circle's radius is 10 * sin(25 deg).
    let r = 10.0 * 25f32.to_radians().sin();
    let head = b.geometry.rough.get(1..3).unwrap();
    assert_eq!(kinds(head), [SetKind::Solid, SetKind::Undashed]);
    assert!(!is_dot(head.get(1..).unwrap()), "{head:?}");
    let reach = head
        .iter()
        .flat_map(OpSet::ops)
        .flat_map(|op| match op {
            Op::Move(x, y) | Op::Line(x, y) => vec![(x, y)],
            Op::Cubic([a, b, c, d, e, f]) => vec![(a, b), (c, d), (e, f)],
        })
        .map(|(x, y)| x.hypot(y))
        .fold(0.0, f64::max);
    assert!(
        (f64::from(0.9 * r)..=f64::from(1.2 * r)).contains(&reach),
        "reach {reach}, radius {r}"
    );
    assert!(b.bounds.x1 >= f64::from(300.0 + 0.9 * r), "{:?}", b.bounds);
}

/// Every canonical filled box's sets, and a line-filled diamond's, as roughr's generator draws
/// them, with the fill set left out, against the same sets from [`build`].
#[test]
fn line_fills_leave_every_outline_set_as_roughrs_generator_draws_it() {
    use roughr::Point2D;
    use roughr::generator::Generator;

    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/boards/canonical");
    let mut boxes: Vec<Element> = [FillStyle::Hachure, FillStyle::CrossHatch, FillStyle::Zigzag]
        .into_iter()
        .map(|style| el(7, Kind::Diamond(boxed((0, 0), (200, 100), Some(style)))))
        .collect();
    for entry in std::fs::read_dir(dir).unwrap() {
        let bytes = std::fs::read(entry.unwrap().path()).unwrap();
        let board = crate::board::load(&bytes).unwrap().board;
        boxes.extend(board.elements().cloned());
    }
    let mut checked = 0;
    for e in &boxes {
        let (Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b)) = &e.kind else {
            continue;
        };
        let Fill::Colour { style, .. } = b.fill else {
            continue;
        };
        let (w, h) = (
            b.size.w.unsigned_abs() as f32,
            b.size.h.unsigned_abs() as f32,
        );
        if w == 0.0 || h == 0.0 {
            continue;
        }
        let s = Style::of(e).sized(f64::from(w), f64::from(h), false);
        let o = Some(super::options(&s, Some(style), w.max(h)));
        let g = Generator::default();
        let drawn = match &e.kind {
            Kind::Rect(_) => g.rectangle(0.0, 0.0, w, h, &o),
            Kind::Ellipse(_) => g.ellipse(w / 2.0, h / 2.0, w, h, &o),
            Kind::Line(_) | Kind::Freedraw(_) | Kind::Text(_) | Kind::Arrow(_) => continue,
            Kind::Diamond(_) => {
                let c = [(w / 2.0, 0.0), (w, h / 2.0), (w / 2.0, h), (0.0, h / 2.0)];
                let p: Vec<Point2D<f32>> = c.iter().map(|&(x, y)| Point2D::new(x, y)).collect();
                g.polygon(&p, &o)
            }
        };
        let unfilled = |sets: Vec<OpSet>| -> Vec<OpSet> {
            sets.into_iter()
                .filter(|s| s.kind != SetKind::Sketch)
                .collect()
        };
        let ours = built(e).geometry.rough;
        assert_eq!(unfilled(ours), unfilled(super::sets(drawn)), "{:?}", e.id);
        checked += 1;
    }
    assert!(checked >= 6, "only {checked} filled boxes");
}

#[test]
fn every_line_fill_is_deterministic() {
    for style in [FillStyle::Hachure, FillStyle::CrossHatch, FillStyle::Zigzag] {
        for kind in [
            Kind::Rect(boxed((0, 0), (200, 100), Some(style))),
            Kind::Ellipse(boxed((0, 0), (160, 90), Some(style))),
            Kind::Diamond(boxed((0, 0), (200, 100), Some(style))),
        ] {
            let a = built(&el(7, kind.clone())).geometry;
            assert_eq!(a, built(&el(7, kind)).geometry, "{style:?}");
        }
    }
}

/// A generator whose output is never finite, so the builder must take its fallback.
fn failing() -> Geometry {
    let ops = vec![Op::Move(f64::NAN, 0.0)];
    Geometry {
        rough: vec![OpSet::new(SetKind::Stroke, ops)],
        ..Geometry::default()
    }
}

fn flat(roughness: f32) -> Style {
    Style {
        seed: 7,
        width: 1.0,
        drawn: 1.0,
        roughness,
        preserve_vertices: roughness < super::PRESERVE_VERTICES_BELOW,
        one_pass: false,
    }
}

/// The plain closed box from `(x0, y0)` to `(x1, y1)`, drawn rough and as the outline.
fn closed_box(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<OpSet> {
    let ops = vec![
        Op::Move(x0, y0),
        Op::Line(x1, y0),
        Op::Line(x1, y1),
        Op::Line(x0, y1),
        Op::Line(x0, y0),
    ];
    vec![OpSet::new(SetKind::Stroke, ops)]
}

#[test]
fn a_failed_path_falls_back_to_the_box_over_its_vertices() {
    let points = [(-50, 30), (200, -100), (70, 80)].map(|(x, y)| Point::new(x, y));
    let p = Path::new(Point::new(9, 9), points.to_vec());
    let (origin, g) = path(&p, &flat(1.0), |_, _| failing());
    assert_eq!(origin, (9.0, 9.0));
    assert!(g.fallback, "{g:?}");
    let expected = closed_box(-5.0, -10.0, 20.0, 8.0);
    assert_eq!((&g.rough, &g.outline), (&expected, &expected));
}

#[test]
fn a_failed_arrow_falls_back_to_the_box_over_its_span_in_any_direction() {
    for (dx, dy) in [(40, 30), (-40, 30), (40, -30), (-40, -30)] {
        let a = Arrow::new(
            ArrowEnd::Free(Point::new(10, 20)),
            ArrowEnd::Free(Point::new(10 + dx, 20 + dy)),
        );
        let (origin, g, _) = arrow(&a, 10, &Board::new(), &flat(1.0), &STUB, |_, _, _| {
            failing()
        });
        assert_eq!(origin, (10.0, 20.0));
        assert!(g.fallback, "{g:?}");
        let (dx, dy) = (f64::from(dx), f64::from(dy));
        let expected = closed_box(dx.min(0.0), dy.min(0.0), dx.max(0.0), dy.max(0.0));
        assert_eq!((&g.rough, &g.outline), (&expected, &expected), "{dx} {dy}");
    }
}

/// Every span an arrow can take along one axis: a unit, a free end's reach, a box corner's
/// reach (a coordinate plus a size), and the gap between two opposite corners.
fn extreme_spans() -> [f32; 4] {
    let reach = COORD_MAX as f32;
    [1.0, reach, 2.0 * reach, 4.0 * reach]
}

#[test]
fn the_widest_arrow_a_board_holds_spans_both_extreme_corners() {
    // "lo" has a negative size on purpose, so its anchor (1, 1) is the far corner at -2^25.
    let far = |id: &str, sign: i32| {
        named(
            id,
            Kind::Rect(boxed((sign * M, sign * M), (sign * M, sign * M), None)),
        )
    };
    let mut board = Board::new();
    board.insert(far("lo", -1)).unwrap();
    board.insert(far("hi", 1)).unwrap();
    let e = straight(bound("lo", 10_000, 10_000), bound("hi", 10_000, 10_000));
    let b = build(&e, &board, &STUB, Depth::Full);
    let widest = f64::from(extreme_spans()[3]);
    let inset = 5.0 / 2f64.sqrt();
    let o = -widest / 2.0 + inset;
    let near = |v: f64| (v - o).abs() < 1e-6;
    assert!(near(b.origin.0) && near(b.origin.1), "{:?}", b.origin);
    assert!(within_caps(&b.geometry), "{:?}", b.geometry);
    let Kind::Arrow(a) = &e.kind else {
        panic!("not an arrow")
    };
    let (s, t) = tips(a, e.stroke.width, &board, &STUB);
    let w = widest - 2.0 * inset;
    let span = (t.0 - s.0, t.1 - s.1);
    assert!(
        (span.0 - w).abs() < 1e-6 && (span.1 - w).abs() < 1e-6,
        "the span is the widest less both gaps: {span:?}"
    );
    assert_eq!(
        b.geometry.outline,
        shaft(span.0, span.1),
        "the outline ends exactly at the far tip"
    );
}

#[test]
fn heads_at_extreme_spans_keep_their_shape_in_their_own_frame() {
    // Sets each head adds, as head_sets draws them: line heads one, filled heads two.
    let heads = [
        (Head::None, 0),
        (Head::Arrow, 1),
        (Head::Bar, 1),
        (Head::Triangle, 2),
        (Head::Dot, 2),
    ];
    let style = flat(0.0);
    for span in extreme_spans() {
        for (sx, sy) in [
            (1.0, 0.0),
            (0.0, 1.0),
            (1.0, 1.0),
            (-1.0, 0.0),
            (0.0, -1.0),
            (-1.0, -1.0),
            (1.0, -1.0),
            (-1.0, 1.0),
        ] {
            let (dx, dy): (f32, f32) = (sx * span, sy * span);
            // Width 1.0 keeps the head at its 10-unit floor, halved on a short shaft.
            let size = 10f32.min(dx.hypot(dy) / 2.0);
            for (head, count) in heads {
                let g = guarded(
                    || super::shaft(dx, dy, head, head, &style),
                    f64::from(dx.abs()),
                    f64::from(dy.abs()),
                );
                let case = format!("{head:?} over ({dx}, {dy})");
                assert!(
                    !g.fallback && values(&g).iter().all(|v| v.is_finite()),
                    "{case}"
                );
                assert_eq!(g.rough.len(), 1 + 2 * count, "{case}");
                // The start head points at (0, 0), the end head at the far end of the span.
                let (start, end) = g.rough.get(1..).unwrap().split_at(count);
                let outline_end = g.outline.first().and_then(|s| s.ops().last()).map(end_of);
                assert_eq!(outline_end, Some((f64::from(dx), f64::from(dy))), "{case}");
                for (sets, tip) in [(start, (0.0, 0.0)), (end, (dx, dy))] {
                    let at = (f64::from(tip.0), f64::from(tip.1));
                    assert!(sets.iter().all(|s| s.at == at), "{case}: head at {at:?}");
                    let ulp = |v: f32| f32::from_bits(v.abs().to_bits() + 1) - v.abs();
                    // Each head is drawn around (0, 0), so only the size's rounding is slack.
                    let slack = 2.0 * ulp(size);
                    for (x, y) in sets.iter().flat_map(|s| s.ops().flat_map(super::points)) {
                        // Single-precision ops, so the reach is measured as f32 measured it.
                        let (x, y) = (x as f32, y as f32);
                        let off = x.hypot(y);
                        assert!(
                            off <= size + slack,
                            "{case}: ({x}, {y}) is {off} from its tip, size {size}, slack {slack}"
                        );
                    }
                    if head == Head::Triangle {
                        let outline = sets.get(1).unwrap();
                        let ends =
                            [outline.ops().next(), outline.ops().last()].map(|op| op.map(end_of));
                        assert_eq!(ends, [Some((0.0, 0.0)); 2], "{case}");
                    }
                }
            }
        }
    }
}

fn end_of(op: Op) -> (f64, f64) {
    match op {
        Op::Move(x, y) | Op::Line(x, y) | Op::Cubic([.., x, y]) => (x, y),
    }
}

#[test]
fn a_set_with_a_non_finite_origin_falls_back_to_the_box() {
    for at in [(f64::NAN, 0.0), (0.0, f64::INFINITY)] {
        let mut set = OpSet::new(
            SetKind::Stroke,
            vec![Op::Move(0.0, 0.0), Op::Line(1.0, 1.0)],
        );
        set.at = at;
        let g = Geometry {
            rough: vec![set],
            ..Geometry::default()
        };
        assert!(checked(g, 10.0, 5.0).fallback, "{at:?} is rejected");
    }
}

#[test]
fn an_outline_set_with_a_non_finite_origin_falls_back_to_the_box() {
    let line = vec![Op::Move(0.0, 0.0), Op::Line(1.0, 1.0)];
    for at in [(f64::NAN, 0.0), (0.0, f64::NEG_INFINITY)] {
        let mut outline = OpSet::new(SetKind::Stroke, line.clone());
        outline.at = at;
        let g = Geometry {
            rough: vec![OpSet::new(SetKind::Stroke, line.clone())],
            outline: vec![outline],
            ..Geometry::default()
        };
        assert!(checked(g, 10.0, 5.0).fallback, "outline {at:?} is rejected");
    }
}

#[test]
fn a_spine_with_a_non_finite_origin_falls_back_to_the_box() {
    let line = vec![Op::Move(0.0, 0.0), Op::Line(1.0, 1.0)];
    for at in [(f64::INFINITY, 0.0), (0.0, f64::NAN)] {
        let ink = OpSet::new(SetKind::Ink, line.clone());
        let mut spine = OpSet::new(SetKind::Stroke, line.clone());
        spine.at = at;
        let g = Geometry {
            rough: vec![ink.clone()],
            outline: vec![ink],
            spine: Some(spine),
            ..Geometry::default()
        };
        assert!(checked(g, 10.0, 5.0).fallback, "spine {at:?} is rejected");
    }
}

#[test]
fn bounds_place_each_set_at_its_own_origin() {
    let mut set = OpSet::new(
        SetKind::Stroke,
        vec![Op::Move(0.0, 0.0), Op::Line(10.0, 5.0)],
    );
    set.at = (1000.0, 2000.0);
    let g = Geometry {
        rough: vec![set],
        ..Geometry::default()
    };
    assert_eq!(
        super::ops_bounds((1.0, 1.0), &g, 2.0, 0.0),
        Some(Rect::new(1000.0, 2000.0, 1012.0, 2007.0)),
        "origin + at + op, padded by half the stroke width"
    );
}

#[test]
fn bounds_place_a_cubic_set_at_its_own_origin() {
    // The control points count too, so the curve's whole hull moves with its origin.
    let mut set = OpSet::new(
        SetKind::Stroke,
        vec![
            Op::Move(0.0, 0.0),
            Op::Cubic([0.0, 10.0, 20.0, 10.0, 20.0, 0.0]),
        ],
    );
    set.at = (500.0, -300.0);
    let g = Geometry {
        rough: vec![set],
        ..Geometry::default()
    };
    assert_eq!(
        super::ops_bounds((1.0, 1.0), &g, 2.0, 0.0),
        Some(Rect::new(500.0, -300.0, 522.0, -288.0))
    );
}

#[test]
fn bounds_place_an_outline_set_at_its_own_origin() {
    let mut set = OpSet::new(
        SetKind::Stroke,
        vec![Op::Move(0.0, 0.0), Op::Line(10.0, 5.0)],
    );
    set.at = (-40.0, 70.0);
    let g = Geometry {
        outline: vec![set],
        ..Geometry::default()
    };
    assert_eq!(
        super::ops_bounds((1.0, 1.0), &g, 2.0, 0.0),
        Some(Rect::new(-40.0, 70.0, -28.0, 77.0))
    );
}

#[test]
fn a_head_drawn_at_the_origin_is_the_head_at_its_tip_moved_there() {
    let style = flat(1.0);
    for kind in [Head::Arrow, Head::Bar, Head::Triangle, Head::Dot] {
        let at_tip = super::head_sets(kind, (300.0, 40.0), (0.6, 0.8), 10.0, &style);
        let at_zero = super::head_sets(kind, (0.0, 0.0), (0.6, 0.8), 10.0, &style);
        assert_eq!(kinds(&at_tip), kinds(&at_zero), "{kind:?}");
        for (a, b) in at_tip.iter().zip(&at_zero) {
            assert_eq!(a.ops().len(), b.ops().len(), "{kind:?}");
            let pairs = a
                .ops()
                .flat_map(super::points)
                .zip(b.ops().flat_map(super::points));
            for ((x, y), (u, v)) in pairs {
                assert!(
                    (x - (u + 300.0)).abs() <= 1e-3 && (y - (v + 40.0)).abs() <= 1e-3,
                    "{kind:?}: ({x}, {y}) vs ({u}, {v}) moved"
                );
            }
        }
    }
}

#[test]
fn the_extent_is_the_largest_local_coordinate_plus_the_stroke_width() {
    assert_eq!(
        local_extent([(3.0, -7.5), (-2.0, 1.0)], 0.5),
        8.0,
        "|-7.5| plus 0.5"
    );
    assert_eq!(
        local_extent(std::iter::empty(), 2.0),
        2.0,
        "no points leaves the width"
    );
}

#[test]
fn generation_runs_in_f32_up_to_the_precise_extent_and_in_f64_above() {
    assert_eq!(PRECISE_EXTENT, 65_536.0, "2^16");
    assert_eq!(
        Precision::of(PRECISE_EXTENT),
        Precision::Single,
        "the bound is f32"
    );
    assert_eq!(
        Precision::of(PRECISE_EXTENT + 0.1),
        Precision::Double,
        "above it is f64"
    );
    assert_eq!(
        Precision::Single.round(0.1),
        f64::from(0.1_f32),
        "Single rounds through f32"
    );
    assert_eq!(Precision::Double.round(0.1), 0.1, "Double keeps the value");
}

#[test]
fn a_box_wider_than_f32_holds_keeps_its_corners_exact() {
    let s = 16_777_217.0_f64;
    let corners = [(0.0, 0.0), (s, 0.0), (s, s), (0.0, s)];
    let g = super::full_box::<f64>(
        super::Shape::Rect,
        s,
        s,
        super::options(&flat(0.0), None, 0.0),
        Depth::Full,
    );
    let ends: Vec<(f64, f64)> = g
        .rough
        .iter()
        .chain(&g.outline)
        .flat_map(|set| set.ops().map(end_of))
        .collect();
    assert!(!ends.is_empty(), "the box has ops");
    for (x, y) in ends {
        let off = corners
            .iter()
            .map(|&(cx, cy)| (x - cx).hypot(y - cy))
            .fold(f64::INFINITY, f64::min);
        assert!(off <= 1.0 / 60.0, "({x}, {y}) is {off} from every corner");
    }
}

#[test]
fn a_far_box_corner_matches_the_box_drawn_around_it() {
    let s = 16_777_216.0_f64;
    let o = super::options(&flat(1.0), None, 0.0);
    let g = super::full_box::<f64>(super::Shape::Rect, s, s, o.clone(), Depth::Full);
    let reference = Generator::default().rectangle(-s, -s, s, s, &Some(o));
    let ours: Vec<(f64, f64)> = g
        .rough
        .iter()
        .flat_map(|set| set.ops().flat_map(points))
        .collect();
    let theirs: Vec<(f64, f64)> = reference
        .sets
        .iter()
        .flat_map(|set| &set.ops)
        .flat_map(|op| {
            op.data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[x, y]| (x + s, y + s))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(ours.len(), theirs.len(), "the same draws");
    let near: Vec<_> = ours
        .iter()
        .zip(&theirs)
        .filter(|(p, _)| (p.0 - s).abs().max((p.1 - s).abs()) <= 1000.0)
        .collect();
    assert!(!near.is_empty(), "some points lie near the far corner");
    for (p, q) in near {
        let d = (p.0 - q.0).hypot(p.1 - q.1);
        assert!(d <= 1.0 / 60.0, "{p:?} is {d} from {q:?}");
    }
}

#[test]
fn every_box_draws_the_same_ops_in_f32_and_f64_to_within_a_hair() {
    let shapes = [
        ("rect", super::Shape::Rect),
        ("ellipse", super::Shape::Ellipse),
        ("diamond", super::Shape::Diamond),
    ];
    let fills = [
        None,
        Some(FillStyle::Hachure),
        Some(FillStyle::CrossHatch),
        Some(FillStyle::Zigzag),
        Some(FillStyle::Solid),
    ];
    for (name, shape) in shapes {
        for fill in fills {
            let o = super::options(&flat(1.0), fill, 200.0);
            let narrow = super::full_box::<f32>(shape, 200.0, 100.0, o.clone(), Depth::Full);
            let broad = super::full_box::<f64>(shape, 200.0, 100.0, o, Depth::Full);
            let case = format!("{name} {fill:?}");
            assert_eq!(
                kinds(&narrow.rough),
                kinds(&broad.rough),
                "{case}: set kinds"
            );
            assert_eq!(op_count(&narrow), op_count(&broad), "{case}: op counts");
            let worst = values(&narrow)
                .iter()
                .zip(values(&broad))
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max);
            assert!(worst <= 1e-3, "{case}: values differ by {worst}");
        }
    }
}

#[test]
fn a_far_box_built_from_its_element_keeps_its_corners_exact() {
    let s = 16_777_217;
    let g = built(&el(7, Kind::Rect(boxed((0, 0), (s, s), None)))).geometry;
    let s = f64::from(s);
    let corners = [(0.0, 0.0), (s, 0.0), (s, s), (0.0, s)];
    let ends: Vec<(f64, f64)> = g
        .outline
        .iter()
        .flat_map(|set| set.ops().map(end_of))
        .collect();
    assert!(!ends.is_empty(), "the box has an outline");
    for (x, y) in ends {
        let off = corners
            .iter()
            .map(|&(cx, cy)| (x - cx).hypot(y - cy))
            .fold(f64::INFINITY, f64::min);
        assert!(off <= 1.0 / 60.0, "({x}, {y}) is {off} from every corner");
    }
}

#[test]
fn a_far_bound_arrow_ends_exactly_where_its_tip_resolves() {
    let mut board = Board::new();
    board
        .insert(named(
            "t",
            Kind::Rect(boxed((M - 100, 0), (100, 100), None)),
        ))
        .unwrap();
    // Anchor x = 0.3333 puts the end 0.33 off the f32 grid.
    let e = straight(ArrowEnd::Free(Point::new(0, 0)), bound("t", 3_333, 5_000));
    let Kind::Arrow(a) = &e.kind else {
        panic!("not an arrow")
    };
    let (start, end) = tips(a, e.stroke.width, &board, &STUB);
    let b = build(&e, &board, &STUB, Depth::Full);
    assert_eq!(b.origin, start, "an arrow's origin is its start");
    let shaft_sets = b
        .geometry
        .rough
        .first()
        .into_iter()
        .chain(&b.geometry.outline);
    let ends: Vec<(f64, f64)> = shaft_sets
        .flat_map(|s| {
            let o = s.origin_in(b.origin);
            s.ops().map(move |op| {
                let (x, y) = end_of(op);
                (o.0 + x, o.1 + y)
            })
        })
        .collect();
    assert!(!ends.is_empty(), "the shaft has ops");
    for (x, y) in ends {
        let off = (x - start.0)
            .hypot(y - start.1)
            .min((x - end.0).hypot(y - end.1));
        assert!(
            off <= 1.0 / 60.0,
            "({x}, {y}) is {off} from both ends {start:?} {end:?}"
        );
    }
}

#[test]
fn a_far_shaft_end_matches_the_shaft_drawn_around_it() {
    let (l, h) = (16_777_216.0_f64, 5.0_f64);
    let mut a = Arrow::new(
        ArrowEnd::Free(Point::new(0, 0)),
        ArrowEnd::Free(Point::new(16_777_216, 5)),
    );
    (a.heads.start, a.heads.end) = (Head::None, Head::None);
    let mut e = el(7, Kind::Arrow(a));
    e.stroke.roughness = 10;
    let b = built(&e);
    // Sized by the painted span as `build` sizes an arrow, so both sides jitter alike.
    let style = Style::of(&e).sized(l, h, true);
    let options = Some(super::options(&style, None, 0.0));
    let reference = Generator::default().line(-l, -h, 0.0, 0.0, &options);
    let ours: Vec<(f64, f64)> = b
        .geometry
        .rough
        .first()
        .unwrap()
        .ops()
        .flat_map(points)
        .collect();
    let theirs: Vec<(f64, f64)> = reference
        .sets
        .iter()
        .flat_map(|set| &set.ops)
        .flat_map(|op| {
            op.data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[x, y]| (x + l, y + h))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(ours.len(), theirs.len(), "the same draws");
    let near: Vec<_> = ours
        .iter()
        .zip(&theirs)
        .filter(|(p, _)| (p.0 - l).abs().max((p.1 - h).abs()) <= 1000.0)
        .collect();
    assert!(!near.is_empty(), "some points lie near the far end");
    for (p, q) in near {
        let d = (p.0 - q.0).hypot(p.1 - q.1);
        assert!(d <= 1.0 / 60.0, "{p:?} is {d} from {q:?}");
    }
}

/// A path element of `points` (tenths) at `at` (units), seed 7, width 2, `roughness` tenths.
fn far_path(at: (i32, i32), points: &[(i32, i32)], roughness: u16, ink: bool) -> Element {
    let points = points.iter().map(|&(x, y)| Point::new(x, y)).collect();
    let p = Path::new(Point::new(at.0, at.1), points);
    let mut e = el(
        7,
        if ink {
            Kind::Freedraw(p)
        } else {
            Kind::Line(p)
        },
    );
    e.stroke.roughness = roughness;
    e.stroke.width = 20;
    e
}

/// Every op point of the rough and outline sets in world space, in set and op order.
fn world_points(b: &Built) -> Vec<(f64, f64)> {
    let sets = b.geometry.rough.iter().chain(&b.geometry.outline);
    sets.flat_map(|s| {
        let o = s.origin_in(b.origin);
        s.ops()
            .flat_map(points)
            .map(move |(x, y)| (o.0 + x, o.1 + y))
            .collect::<Vec<_>>()
    })
    .collect()
}

#[test]
fn a_line_wider_than_f32_holds_keeps_every_vertex_exact() {
    let vertices = [(0.0, 0.0), (16_777_214.7, 0.0), (16_777_216.0, 5.0)];
    let e = far_path(
        (0, 0),
        &[(0, 0), (167_772_147, 0), (167_772_160, 50)],
        0,
        false,
    );
    let b = built(&e);
    let ends: Vec<(f64, f64)> = b
        .geometry
        .rough
        .iter()
        .chain(&b.geometry.outline)
        .flat_map(|s| {
            let o = s.origin_in(b.origin);
            s.ops().map(move |op| {
                let (x, y) = end_of(op);
                (o.0 + x, o.1 + y)
            })
        })
        .collect();
    assert!(!ends.is_empty(), "the line has ops");
    for (x, y) in ends {
        let off = vertices
            .iter()
            .map(|&(vx, vy)| (x - vx).hypot(y - vy))
            .fold(f64::INFINITY, f64::min);
        assert!(off <= 1.0 / 60.0, "({x}, {y}) is {off} from every vertex");
    }
}

#[test]
fn far_lines_and_ink_match_their_copies_drawn_around_the_far_vertex() {
    let far = (16_777_216.0, 5.0);
    for ink in [false, true] {
        let here = built(&far_path((0, 0), &[(0, 0), (167_772_160, 50)], 10, ink));
        let there = built(&far_path(
            (16_777_216, 5),
            &[(-167_772_160, -50), (0, 0)],
            10,
            ink,
        ));
        let (a, b) = (world_points(&here), world_points(&there));
        assert_eq!(a.len(), b.len(), "ink {ink}: the same draws");
        let near: Vec<_> = a
            .iter()
            .zip(&b)
            .filter(|(p, _)| (p.0 - far.0).abs().max((p.1 - far.1).abs()) <= 1000.0)
            .collect();
        assert!(
            !near.is_empty(),
            "ink {ink}: some points lie near the far vertex"
        );
        for (p, q) in near {
            let d = (p.0 - q.0).hypot(p.1 - q.1);
            assert!(d <= 1.0 / 60.0, "ink {ink}: {p:?} is {d} from {q:?}");
        }
    }
}

#[test]
fn a_failed_far_path_falls_back_to_the_exact_vertex_box() {
    let p = Path::new(
        Point::new(0, 0),
        vec![Point::new(0, 0), Point::new(167_772_147, 3)],
    );
    let (origin, g) = path(&p, &flat(1.0), |_, _| failing());
    assert_eq!(origin, (0.0, 0.0), "the origin is the path's");
    assert!(g.fallback, "{g:?}");
    let expected = closed_box(0.0, 0.0, 16_777_214.7, 0.3);
    assert_eq!(
        (&g.rough, &g.outline),
        (&expected, &expected),
        "the box spans the exact vertices"
    );
}

#[test]
fn an_element_within_the_precise_extent_stores_only_f32_values() {
    let mut labelled = boxed((10, 20), (6_000, 4_000), Some(FillStyle::Hachure));
    labelled.label = Some("label".to_owned());
    let cases = [
        Kind::Rect(labelled),
        Kind::Ellipse(boxed((0, 0), (300, 200), Some(FillStyle::Zigzag))),
        Kind::Diamond(boxed((0, 0), (300, 200), Some(FillStyle::CrossHatch))),
        Kind::Line(Path::new(
            Point::new(5, 5),
            vec![
                Point::new(0, 0),
                Point::new(6_553, 1),
                Point::new(-3, 655_300),
            ],
        )),
        Kind::Freedraw(Path::new(
            Point::new(5, 5),
            vec![Point::new(1, 2), Point::new(654_321, -7), Point::new(3, 3)],
        )),
        Kind::Arrow(Arrow::new(
            ArrowEnd::Free(Point::new(0, 0)),
            ArrowEnd::Free(Point::new(60_000, -1_234)),
        )),
    ];
    let narrow = |v: f64| f64::from(v as f32) == v;
    for (i, kind) in cases.into_iter().enumerate() {
        let mut e = el(7, kind);
        (e.stroke.roughness, e.stroke.width) = (20, 20);
        let b = built(&e);
        let g = &b.geometry;
        assert!(!g.fallback, "kind {i}: fell back");
        assert!(
            values(g).into_iter().all(narrow),
            "kind {i}: an op value f32 cannot hold"
        );
        let mut origins = g.rough.iter().chain(&g.outline).chain(&g.spine);
        assert!(
            origins.all(|s| narrow(s.at.0) && narrow(s.at.1)),
            "kind {i}: a set origin f32 cannot hold"
        );
        if let Some(l) = &g.label {
            assert!(
                narrow(l.at.0) && narrow(l.at.1),
                "kind {i}: a label corner f32 cannot hold"
            );
        }
    }
}

/// Whether every rough, outline and spine set of `b` is stored in f32.
fn all_single(b: &Built) -> bool {
    let g = &b.geometry;
    g.rough
        .iter()
        .chain(&g.outline)
        .chain(&g.spine)
        .all(|s| s.stored_bytes() == s.ops().len() * std::mem::size_of::<Op32>())
}

#[test]
fn ordinary_shapes_store_every_set_in_single_precision() {
    let line = |ink| far_path((5, 5), &[(0, 0), (3_000, 1_200), (6_000, 0)], 10, ink);
    let elements = [
        el(
            1,
            Kind::Rect(boxed((0, 0), (200, 100), Some(FillStyle::Hachure))),
        ),
        el(
            2,
            Kind::Ellipse(boxed((0, 0), (200, 100), Some(FillStyle::Solid))),
        ),
        el(3, Kind::Diamond(boxed((0, 0), (200, 100), None))),
        el(4, Kind::Rect(boxed((0, 0), (200, 0), None))),
        line(false),
        line(true),
        headed(Head::Triangle, Head::Arrow),
        headed(Head::Dot, Head::Bar),
    ];
    for e in &elements {
        let b = built(e);
        assert!(!b.geometry.fallback, "{e:?}");
        assert!(all_single(&b), "{e:?}: {:?}", b.geometry);
    }
}

#[test]
fn a_line_wider_than_f32_holds_stores_its_far_sets_in_double() {
    let e = far_path(
        (0, 0),
        &[(0, 0), (167_772_147, 0), (167_772_160, 50)],
        0,
        false,
    );
    let b = built(&e);
    assert!(
        !all_single(&b),
        "the far vertex needs f64: {:?}",
        b.geometry
    );
}

#[test]
fn every_rough_call_bows_and_offsets_as_far_as_rough_js() {
    let style = flat(1.0);
    let plain = super::options(&style, None, 0.0);
    let filled = super::options(&style, Some(FillStyle::Hachure), 100.0);
    let head = super::filled_head(&style, 0.5, false);
    for o in [&plain, &filled, &head] {
        assert_eq!(o.bowing, Some(1.0));
        assert_eq!(o.max_randomness_offset, Some(2.0));
    }
    for o in [&plain, &filled] {
        assert_eq!((o.roughness, o.preserve_vertices), (Some(1.0), Some(true)));
    }
    assert_eq!(
        (head.roughness, head.preserve_vertices),
        (Some(0.5), Some(false))
    );
}

#[test]
fn adjusted_roughness_follows_excalidraws_size_rule() {
    use super::adjusted_roughness as adjusted;
    let cases: [(f32, f64, f64, bool, f32); 13] = [
        (1.0, 20.0, 50.0, false, 1.0),
        (1.0, 50.0, 20.0, false, 1.0),
        (1.0, 19.9, 50.0, false, 0.5),
        (1.0, 20.0, 49.9, false, 0.5),
        (1.0, 60.0, 0.0, false, 0.5),
        (3.0, 5.0, 9.9, false, 1.0),
        (3.0, 5.0, 10.0, false, 1.5),
        (10.0, 15.0, 15.0, false, 2.5),
        (0.0, 5.0, 5.0, false, 0.0),
        (1.0, 60.0, 0.0, true, 1.0),
        (1.0, 50.0, 0.0, true, 1.0),
        (1.0, 40.0, 0.0, true, 0.5),
        (1.0, -60.0, 0.0, true, 1.0),
    ];
    for (r, w, h, linear, want) in cases {
        assert_eq!(
            adjusted(r, w, h, linear),
            want,
            "{r} at {w} x {h}, linear {linear}"
        );
    }
}

#[test]
fn the_stored_roughness_decides_the_vertex_flag_and_the_size_the_jitter() {
    let mut e = el(7, Kind::Rect(boxed((0, 0), (15, 15), None)));
    e.stroke.roughness = 19;
    assert_eq!(
        super::options(&Style::of(&e), None, 0.0).preserve_vertices,
        Some(true)
    );
    e.stroke.roughness = 20;
    let at_two = Style::of(&e);
    assert_eq!(
        super::options(&at_two, None, 0.0).preserve_vertices,
        Some(false)
    );
    assert_eq!(
        super::filled_head(&at_two, 1.0, true).preserve_vertices,
        Some(true)
    );
    // Stored 3.0 on a 15 x 15 box halves to 1.5, and the flag follows the stored value.
    e.stroke.roughness = 30;
    let small = Style::of(&e).sized(15.0, 15.0, false);
    assert_eq!((small.roughness, small.preserve_vertices), (1.5, false));
    let o = super::options(&small, Some(FillStyle::Hachure), 15.0);
    assert_eq!((o.roughness, o.preserve_vertices), (Some(1.5), Some(false)));
}

/// The point at `t` on the cubic from `from` through `c`.
fn on_cubic(from: (f64, f64), c: [f64; 6], t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let (a, b, d, e) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        a * from.0 + b * c[0] + d * c[2] + e * c[4],
        a * from.1 + b * c[1] + d * c[3] + e * c[5],
    )
}

/// A rough line's passes, each sampled into a polyline from its move along its cubics.
fn passes(sets: &[OpSet]) -> Vec<Vec<(f64, f64)>> {
    let mut out: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut at = (0.0, 0.0);
    for op in sets.iter().flat_map(OpSet::ops) {
        match op {
            Op::Move(x, y) => {
                at = (x, y);
                out.push(vec![at]);
            }
            Op::Cubic(c) => {
                let pass = out.last_mut().unwrap();
                pass.extend((1..=200).map(|i| on_cubic(at, c, f64::from(i) / 200.0)));
                at = (c[4], c[5]);
            }
            Op::Line(..) => panic!("a rough line draws only cubics"),
        }
    }
    out
}

/// The polyline's height where it crosses `x`, if it does.
fn y_at(pass: &[(f64, f64)], x: f64) -> Option<f64> {
    pass.windows(2).find_map(|w| {
        let &[(x0, y0), (x1, y1)] = w else {
            return None;
        };
        if (x0 - x) * (x1 - x) > 0.0 {
            None
        } else if (x1 - x0).abs() < 1e-12 {
            Some(y0)
        } else {
            Some(y0 + (x - x0) / (x1 - x0) * (y1 - y0))
        }
    })
}

#[test]
fn a_rough_lines_two_passes_rarely_part_by_more_than_their_width() {
    // A horizontal line 300 long at width 4 and roughness 1: its passes' widest vertical parting,
    // less the width, is the gap a 3x display shows between them; past half a pixel it reads.
    let (len, width, seeds) = (300.0, 4.0, 500);
    let mut parted = 0;
    for seed in 1..=seeds {
        let p = Path::new(
            Point::new(0, 0),
            vec![Point::new(0, 0), Point::new(3_000, 0)],
        );
        let mut e = el(seed, Kind::Line(p));
        (e.stroke.width, e.stroke.roughness) = (40, 10);
        let [one, two] = passes(&built(&e).geometry.rough).try_into().unwrap();
        let separation = (0..=600)
            .map(|i| len * (0.02 + 0.96 * f64::from(i) / 600.0))
            .filter_map(|x| Some((y_at(&one, x)? - y_at(&two, x)?).abs()))
            .fold(0.0_f64, f64::max);
        if (separation - width) * 3.0 > 0.5 {
            parted += 1;
        }
    }
    assert!(
        parted * 100 <= seeds,
        "{parted} of {seeds} seeds part by over half a pixel at 3x"
    );
}

/// The element's style with `roughness` as already adjusted for its size.
fn drawn_as(e: &Element, roughness: f32, preserve_vertices: bool) -> Style {
    Style {
        roughness,
        preserve_vertices,
        ..Style::of(e)
    }
}

/// Every move target and cubic end in `sets`.
fn ends(sets: &[OpSet]) -> Vec<(f64, f64)> {
    sets.iter()
        .flat_map(OpSet::ops)
        .filter_map(|op| match op {
            Op::Move(x, y) | Op::Cubic([.., x, y]) => Some((x, y)),
            Op::Line(..) => None,
        })
        .collect()
}

#[test]
fn rects_and_diamonds_keep_their_corners_below_roughness_two() {
    let rect = [(0.0, 0.0), (200.0, 0.0), (200.0, 100.0), (0.0, 100.0)];
    let diamond = [(100.0, 0.0), (200.0, 50.0), (100.0, 100.0), (0.0, 50.0)];
    for (kind, corners) in [
        (Kind::Rect(boxed((0, 0), (200, 100), None)), rect),
        (Kind::Diamond(boxed((0, 0), (200, 100), None)), diamond),
    ] {
        let mut e = el(7, kind);
        e.stroke.roughness = 10;
        let at_one = ends(&built(&e).geometry.rough);
        assert!(!at_one.is_empty());
        assert!(at_one.iter().all(|p| corners.contains(p)), "{at_one:?}");
        e.stroke.roughness = 20;
        let at_two = ends(&built(&e).geometry.rough);
        assert!(!at_two.iter().all(|p| corners.contains(p)), "{at_two:?}");
    }
}

#[test]
fn a_line_keeps_its_vertices_below_roughness_two() {
    let points = vec![
        Point::new(0, 0),
        Point::new(1_000, 0),
        Point::new(1_000, 600),
    ];
    let mut e = el(7, Kind::Line(Path::new(Point::new(0, 0), points)));
    let vertices = [(0.0, 0.0), (100.0, 0.0), (100.0, 60.0)];
    e.stroke.roughness = 10;
    let at_one = ends(&built(&e).geometry.rough);
    assert!(!at_one.is_empty());
    assert!(at_one.iter().all(|p| vertices.contains(p)), "{at_one:?}");
    e.stroke.roughness = 20;
    let at_two = ends(&built(&e).geometry.rough);
    assert!(!at_two.iter().all(|p| vertices.contains(p)), "{at_two:?}");
}

#[test]
fn small_boxes_and_short_lines_draw_at_reduced_roughness() {
    use roughr::Point2D;
    let g = Generator::default();
    // 15 x 15 is under 20 a side, so roughness 1 halves.
    let e = el(7, Kind::Ellipse(boxed((0, 0), (15, 15), None)));
    let o = Some(super::options(&drawn_as(&e, 0.5, true), None, 15.0));
    let want = super::sets(g.ellipse(7.5_f32, 7.5, 15.0, 15.0, &o));
    assert_eq!(built(&e).geometry.rough, want);
    // A 40-unit line is under 50 long and halves; a 60-unit one keeps its roughness.
    for (tenths, len, roughness) in [(400, 40.0_f32, 0.5), (600, 60.0, 1.0)] {
        let points = vec![Point::new(0, 0), Point::new(tenths, 0)];
        let e = el(7, Kind::Line(Path::new(Point::new(0, 0), points)));
        let o = Some(super::options(&drawn_as(&e, roughness, true), None, 0.0));
        let line = [Point2D::new(0.0_f32, 0.0), Point2D::new(len, 0.0)];
        let want = super::sets(g.linear_path(&line, false, &o));
        assert_eq!(built(&e).geometry.rough, want, "{len}");
    }
}

#[test]
fn an_arrow_draws_at_the_roughness_of_its_painted_span() {
    let mut board = Board::new();
    for (id, x) in [("a", 0), ("c", 254)] {
        let body = Kind::Rect(boxed((x, 0), (200, 100), None));
        board.insert(named(id, body)).unwrap();
    }
    // The anchors are 54 apart, but each bound end stops 5 short, so the shaft paints 44.
    let mut e = straight(bound("a", 10_000, 5_000), bound("c", 0, 5_000));
    e.stroke.roughness = 10;
    let b = build(&e, &board, &STUB, Depth::Full);
    assert_eq!(
        (b.origin, b.geometry.outline.clone()),
        ((205.0, 50.0), shaft(44.0, 0.0))
    );
    let o = Some(super::options(&drawn_as(&e, 0.5, true), None, 0.0));
    let want = super::sets(Generator::default().line(0.0_f32, 0.0, 44.0, 0.0, &o));
    assert_eq!(b.geometry.rough.get(..want.len()), Some(&want[..]));
}

#[test]
fn a_short_arrows_heads_draw_at_its_reduced_roughness() {
    let mut a = Arrow::new(
        ArrowEnd::Free(Point::new(0, 0)),
        ArrowEnd::Free(Point::new(40, 0)),
    );
    (a.heads.start, a.heads.end) = (Head::Arrow, Head::Bar);
    let mut e = el(7, Kind::Arrow(a));
    e.stroke.roughness = 10;
    let style = drawn_as(&e, 0.5, true);
    // Width 2 gives heads max(4 * 2, 10) = 10 long, under half the 40 shaft.
    let start = super::head(Head::Arrow, (0.0_f32, 0.0), (-1.0, 0.0), 10.0, &style);
    let mut end = super::head(Head::Bar, (0.0_f32, 0.0), (1.0, 0.0), 10.0, &style);
    for set in &mut end {
        set.at = (40.0, 0.0);
    }
    let rough = built(&e).geometry.rough;
    assert_eq!(rough.get(1..), Some(&[start, end].concat()[..]));
}

/// The head's sets at shaft roughness `r` along +x, and the generator's sets for the same head
/// under `want`, both at the same tip and size.
fn head_against(kind: Head, r: f32, want: &roughr::core::Options) -> (Vec<OpSet>, Vec<OpSet>) {
    use roughr::Point2D;
    let style = flat(r);
    let got = super::head_sets(kind, (0.0_f32, 0.0), (1.0, 0.0), 10.0, &style);
    let (sin, cos) = 25f32.to_radians().sin_cos();
    let (left, right) = (
        Point2D::new(-10.0 * cos, -10.0 * sin),
        Point2D::new(-10.0 * cos, 10.0 * sin),
    );
    let g = Generator::default();
    let o = Some(want.clone());
    let want = match kind {
        Head::Arrow => {
            super::sets(g.linear_path(&[left, Point2D::new(0.0, 0.0), right], false, &o))
        }
        Head::Bar => super::sets(g.line(0.0, -10.0 * sin, 0.0, 10.0 * sin, &o)),
        Head::Triangle => {
            super::solid_then_outline(g.polygon(&[Point2D::new(0.0, 0.0), left, right], &o))
        }
        Head::Dot => super::solid_then_outline(g.ellipse(0.0, 0.0, 20.0 * sin, 20.0 * sin, &o)),
        Head::None => Vec::new(),
    };
    (got, want)
}

#[test]
fn open_and_bar_heads_draw_at_most_at_roughness_one() {
    for (r, cap) in [(0.0, 0.0), (1.0, 1.0), (2.0, 1.0), (3.0, 1.0)] {
        let style = flat(r);
        let line = super::line_head(&style);
        assert_eq!(line.roughness, Some(cap), "roughness {r}");
        // Only the jitter is capped: the vertex flag stays the stored one.
        assert_eq!(line.preserve_vertices, Some(style.preserve_vertices));
        let mut want = super::options(&style, None, 0.0);
        want.roughness = Some(cap);
        for kind in [Head::Arrow, Head::Bar] {
            let (got, want) = head_against(kind, r, &want);
            assert_eq!(got, want, "{kind:?} at roughness {r}");
        }
    }
}

#[test]
fn filled_heads_keep_their_own_roughness_caps() {
    for r in [0.0, 1.0, 2.0, 3.0] {
        let style = flat(r);
        let triangle = super::filled_head(&style, 1.0, true);
        let dot = super::filled_head(&style, 0.5, false);
        assert_eq!(triangle.roughness, Some(r.min(1.0)), "roughness {r}");
        assert_eq!(dot.roughness, Some(r.min(0.5)), "roughness {r}");
        for (kind, want) in [(Head::Triangle, triangle), (Head::Dot, dot)] {
            let (got, want) = head_against(kind, r, &want);
            assert_eq!(got, want, "{kind:?} at roughness {r}");
        }
    }
}

#[test]
fn has_fill_lines_says_exactly_when_a_full_build_draws_them() {
    let styles = [
        None,
        Some(FillStyle::Solid),
        Some(FillStyle::Hachure),
        Some(FillStyle::CrossHatch),
        Some(FillStyle::Zigzag),
    ];
    let sizes = [(200, 100), (-200, 100), (1, 1), (200, 0), (0, -100), (0, 0)];
    let (mut with, mut without) = (0, 0);
    for style in styles {
        for size in sizes {
            let body = boxed((5, 5), size, style);
            for kind in [
                Kind::Rect(body.clone()),
                Kind::Ellipse(body.clone()),
                Kind::Diamond(body.clone()),
            ] {
                let e = el(7, kind);
                let drawn = built(&e)
                    .geometry
                    .rough
                    .iter()
                    .any(|s| s.kind == SetKind::Sketch);
                assert_eq!(has_fill_lines(&e), drawn, "{style:?} {size:?}");
                with += usize::from(drawn);
                without += usize::from(!drawn);
            }
        }
    }
    // Three shapes in three line styles at the three sizes with area.
    assert_eq!((with, without), (27, 63));
    for e in [
        el(7, text((0, 0), "t", 200)),
        headed(Head::None, Head::Triangle),
        far_path((0, 0), &[(0, 0), (500, 300)], 10, false),
        far_path((0, 0), &[(0, 0), (500, 300)], 10, true),
    ] {
        assert!(!has_fill_lines(&e), "{:?}", e.kind);
    }
}

/// The world-free op bound of `g` outside its fill lines, as `[x0, y0, x1, y1]`.
fn outline_box(g: &Geometry) -> [f64; 4] {
    g.rough
        .iter()
        .filter(|s| s.kind != SetKind::Sketch)
        .chain(&g.outline)
        .flat_map(OpSet::ops)
        .flat_map(points)
        .fold(
            [f64::MAX, f64::MAX, f64::MIN, f64::MIN],
            |[a, b, c, d], (x, y)| [a.min(x), b.min(y), c.max(x), d.max(y)],
        )
}

/// The ops of `g`'s fill lines, checked to be there.
fn sketch_ops(g: &Geometry) -> Vec<Op> {
    let sketch = g.rough.iter().filter(|s| s.kind == SetKind::Sketch);
    let ops: Vec<Op> = sketch.flat_map(OpSet::ops).collect();
    assert!(!ops.is_empty(), "no fill lines");
    ops
}

#[test]
fn a_large_box_keeps_its_fill_lines_inside_its_outline() {
    const SIDE: i32 = 65_000;
    // The thinnest stroke a board draws, so half of it hides next to nothing.
    const WIDTH: u16 = 1;
    let half = f64::from(WIDTH) / 20.0;
    for style in [FillStyle::Hachure, FillStyle::CrossHatch] {
        for roughness in [0, 10] {
            let body = boxed((0, 0), (SIDE, SIDE), Some(style));
            for kind in [
                Kind::Rect(body.clone()),
                Kind::Ellipse(body.clone()),
                Kind::Diamond(body),
            ] {
                let mut e = el(7919, kind);
                (e.stroke.width, e.stroke.roughness) = (WIDTH, roughness);
                let g = built(&e).geometry;
                // A rough side bows far past the box and would hide a stray line, so a rectangle
                // is held to its plain corners.
                let [x0, y0, x1, y1] = if matches!(e.kind, Kind::Rect(_)) {
                    [0.0, 0.0, f64::from(SIDE), f64::from(SIDE)]
                } else {
                    outline_box(&g)
                };
                let ops = sketch_ops(&g);
                let past = ops
                    .iter()
                    .flat_map(|&op| points(op))
                    .map(|(x, y)| (x0 - x).max(x - x1).max(y0 - y).max(y - y1))
                    .fold(f64::MIN, f64::max);
                let case = format!("{style:?} roughness {roughness} {:?}", e.kind);
                assert!(past <= half, "{case}: a fill line reaches {past} past");
                // A diamond's slanted sides sit inside that box, so its line ends meet them too.
                if matches!(e.kind, Kind::Diamond(_)) {
                    let mid = f64::from(SIDE) / 2.0;
                    let past = ops
                        .iter()
                        .map(|&op| end_of(op))
                        .map(|(x, y)| ((x - mid).abs() + (y - mid).abs() - mid) / 2f64.sqrt())
                        .fold(f64::MIN, f64::max);
                    assert!(past <= half, "{case}: a fill line ends {past} outside");
                }
            }
        }
    }
}

/// The fill lines of the `w` x `h` rectangle `e`, cut in `F` after its outline took its draws,
/// each value held in f32.
fn rect_fill_cut_in<F: Coord>(e: &Element, (w, h): (f32, f32), style: FillStyle) -> Vec<Op> {
    let sized = Style::of(e).sized(f64::from(w), f64::from(h), false);
    let mut o = options(&sized, Some(style), w.max(h));
    roughr::renderer::rectangle(0.0, 0.0, w, h, &mut o);
    let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    let polygon: Vec<roughr::Point2D<F>> = corners
        .iter()
        .map(|&(x, y)| roughr::Point2D::new(F::of(f64::from(x)), F::of(f64::from(y))))
        .collect();
    let held = |v: f64| Precision::Single.round(v);
    super::hachure::fill(&polygon, &mut o)
        .ops
        .iter()
        .map(|o| match super::op(o) {
            Op::Move(x, y) => Op::Move(held(x), held(y)),
            Op::Line(x, y) => Op::Line(held(x), held(y)),
            Op::Cubic(c) => Op::Cubic(c.map(held)),
        })
        .collect()
}

#[test]
fn a_fill_is_cut_in_f32_up_to_4096_units_and_in_f64_above() {
    for style in [FillStyle::Hachure, FillStyle::CrossHatch, FillStyle::Zigzag] {
        for (size, double) in [
            ((4_096, 4_096), false),
            ((4_096, 700), false),
            ((4_097, 4_097), true),
            ((4_097, 700), true),
            ((700, 4_097), true),
        ] {
            let e = el(7, Kind::Rect(boxed((0, 0), size, Some(style))));
            let sides = (size.0 as f32, size.1 as f32);
            let narrow = rect_fill_cut_in::<f32>(&e, sides, style);
            let wide = rect_fill_cut_in::<f64>(&e, sides, style);
            assert_ne!(narrow, wide, "{style:?} {size:?}: the two cuts agree");
            let want = if double { wide } else { narrow };
            let got = sketch_ops(&built(&e).geometry);
            assert!(got == want, "{style:?} {size:?}: cut in the wrong float");
        }
    }
}

const LINE_STYLES: [FillStyle; 3] = [FillStyle::Hachure, FillStyle::CrossHatch, FillStyle::Zigzag];

/// `e`'s fill lines as a full build draws them, in the first set.
fn drawn_fill(e: &Element) -> Option<OpSet> {
    let rough = built(e).geometry.rough;
    let sketches = rough.iter().filter(|s| s.kind == SetKind::Sketch);
    assert!(sketches.count() <= 1, "one set holds every fill line");
    rough
        .into_iter()
        .next()
        .filter(|s| s.kind == SetKind::Sketch)
}

/// The rect, ellipse and diamond of `body`.
fn closed_shapes(body: &Boxed) -> [Kind; 3] {
    [
        Kind::Rect(body.clone()),
        Kind::Ellipse(body.clone()),
        Kind::Diamond(body.clone()),
    ]
}

#[test]
fn a_fill_key_builds_the_full_builds_fill_bit_for_bit() {
    // Each side of the cut to f64 fills and of the cut to f64 outlines, small boxes whose jitter
    // is scaled down, both signs, and the largest box a board holds.
    let sizes = [
        (7, 5),
        (200, 100),
        (-30, 260),
        (4096, 90),
        (4097, -90),
        (65_500, 300),
        (70_000, 300),
        (M, -M),
    ];
    let strokes = [
        (20, 10, Dash::Solid),
        (1, 0, Dash::Dashed),
        (999, 25, Dash::Dotted),
    ];
    let mut lines = 0;
    for style in LINE_STYLES {
        for size in sizes {
            for kind in closed_shapes(&boxed((-40, 9), size, Some(style))) {
                for (width, roughness, dash) in strokes {
                    let mut e = el(11, kind.clone());
                    (e.stroke.width, e.stroke.roughness, e.stroke.dash) = (width, roughness, dash);
                    let fill = FillKey::of(&e).unwrap().build();
                    // Not `assert_eq`, which would print both sets.
                    assert!(
                        fill.is_some() && fill == drawn_fill(&e),
                        "{:?} width {width} roughness {roughness} {dash:?}",
                        e.kind
                    );
                    lines += fill.map_or(0, |s| s.ops().len() / 2);
                }
            }
        }
    }
    assert!(lines > 100_000, "only {lines} subpaths compared");
}

#[test]
fn a_fill_key_changes_with_what_its_lines_depend_on_and_nothing_else() {
    let base = || {
        el(
            7,
            Kind::Rect(boxed((5, 5), (200, 100), Some(FillStyle::Hachure))),
        )
    };
    let edited = |edit: &dyn Fn(&mut Element)| {
        let mut e = base();
        edit(&mut e);
        FillKey::of(&e).unwrap()
    };
    fn body(e: &mut Element) -> &mut Boxed {
        let Kind::Rect(b) = &mut e.kind else {
            panic!("not a rect");
        };
        b
    }
    let key = FillKey::of(&base()).unwrap();
    let same: [&dyn Fn(&mut Element); 6] = [
        &|e| body(e).at = Point::new(-900, 77),
        &|e| body(e).size = Size::new(-200, -100),
        &|e| body(e).label = Some("words".to_owned()),
        &|e| e.stroke.colour = Colour::rgb(1, 2, 3),
        &|e| e.z = ZKey::new("a7").unwrap(),
        &|e| {
            body(e).fill = Fill::Colour {
                colour: Colour::rgb(9, 9, 9),
                style: FillStyle::Hachure,
            }
        },
    ];
    for (i, edit) in same.iter().enumerate() {
        assert_eq!(edited(*edit), key, "edit {i} leaves the lines alone");
    }
    let other: [&dyn Fn(&mut Element); 9] = [
        &|e| e.kind = Kind::Ellipse(body(e).clone()),
        &|e| e.kind = Kind::Diamond(body(e).clone()),
        &|e| body(e).size = Size::new(201, 100),
        &|e| body(e).size = Size::new(200, 101),
        &|e| {
            body(e).fill = Fill::Colour {
                colour: Colour::rgb(0, 0, 0),
                style: FillStyle::CrossHatch,
            }
        },
        &|e| e.stroke.width += 1,
        &|e| e.stroke.roughness += 1,
        &|e| e.stroke.dash = Dash::Dashed,
        &|e| e.seed = Seed::new(8).unwrap(),
    ];
    for (i, edit) in other.iter().enumerate() {
        assert_ne!(edited(*edit), key, "edit {i} redraws the lines");
    }
}

#[test]
fn a_fill_that_panics_or_is_not_finite_builds_nothing() {
    let lines = |x: f64| OpSet::new(SetKind::Sketch, vec![Op::Move(x, 0.0), Op::Line(1.0, 1.0)]);
    assert_eq!(guarded_set(|| lines(3.0)), Some(lines(3.0)));
    assert_eq!(guarded_set(|| panic!("a roughr bug")), None);
    assert_eq!(guarded_set(|| lines(f64::NAN)), None);
    assert_eq!(guarded_set(|| lines(f64::INFINITY)), None);
}

#[test]
fn a_fallback_box_left_no_fill_out_though_its_key_still_builds_lines() {
    let e = el(
        7,
        Kind::Rect(boxed((0, 0), (200, 100), Some(FillStyle::Hachure))),
    );
    let key = FillKey::of(&e).unwrap();
    assert!(key.build().is_some());
    let drawn = build(&e, &Board::new(), &STUB, Depth::Outline).geometry;
    let fallback = guarded(|| panic!("a roughr bug"), 200.0, 100.0);
    assert!(fallback.fallback);
    assert_eq!(left_out(&e, &drawn, Depth::Outline), Some(key));
    assert_eq!(left_out(&e, &fallback, Depth::Outline), None);
    assert_eq!(left_out(&e, &drawn, Depth::Full), None);
}
