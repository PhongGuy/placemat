//! The derived bound holds for every box: each point a draft draws, control points included,
//! lies inside its bounds, a fill line's grown by its painted half-width.

use placemat_core::board::{Board, Dash, Element, FillStyle};
use placemat_core::scene::{Draft, Geometry, Op, Rect, Scene, SetKind};
use proptest::prelude::{
    Just, ProptestConfig, Strategy, prop_assert, prop_assert_eq, prop_oneof, proptest,
};
use proptest::test_runner::TestCaseError;

use crate::util::{STUB, everything, shaped};

const LINE_FILLS: [FillStyle; 3] = [FillStyle::Hachure, FillStyle::CrossHatch, FillStyle::Zigzag];

/// Fails on the first point of `g` that, grown by its painted half-width, leaves `bounds`: a
/// fill line paints at half the stroke width, so `width / 4` past its points; other sets 0.
fn inside(
    g: &Geometry,
    origin: (f64, f64),
    bounds: Rect,
    width_tenths: u16,
) -> Result<(), TestCaseError> {
    for set in g.rough.iter().chain(&g.outline).chain(&g.spine) {
        let (ox, oy) = set.origin_in(origin);
        let r = if set.kind == SetKind::Sketch {
            f64::from(width_tenths) / 40.0
        } else {
            0.0
        };
        for op in set.ops() {
            let local = match op {
                Op::Move(x, y) | Op::Line(x, y) => vec![(x, y)],
                Op::Cubic([a, b, c, d, e, f]) => vec![(a, b), (c, d), (e, f)],
                _ => {
                    return Err(TestCaseError::fail(format!(
                        "an op this test does not know: {op:?}"
                    )));
                }
            };
            for (x, y) in local.into_iter().map(|(x, y)| (ox + x, oy + y)) {
                prop_assert!(
                    bounds.x0 <= x - r
                        && x + r <= bounds.x1
                        && bounds.y0 <= y - r
                        && y + r <= bounds.y1,
                    "{:?} point ({x}, {y}) grown by {r} leaves {bounds:?}",
                    set.kind
                );
            }
        }
    }
    Ok(())
}

/// The bound holds for `e`'s draft, and a full scene keeps the same bound for it.
fn check(e: &Element) -> Result<(), TestCaseError> {
    let mut board = Board::new();
    board
        .insert(e.clone())
        .map_err(|err| TestCaseError::fail(format!("{err:?}")))?;
    let d = Scene::draft(e, &board, &STUB);
    inside(&d.geometry, d.origin, d.bounds, e.stroke.width)?;
    prop_assert_eq!(Scene::build(&board, &STUB).bounds_of(&e.id), Some(d.bounds));
    check_outline(e, &board, &d)?;
    Ok(())
}

/// The outline build of a board holding `e` keeps every set of the full draft but its fill
/// lines, draws inside its bounds, and reports the full draft's bounds.
fn check_outline(e: &Element, board: &Board, d: &Draft) -> Result<(), TestCaseError> {
    let outline = Scene::outline(board, &STUB);
    let Some(v) = outline.visible(everything()).next() else {
        return Err(TestCaseError::fail("the outline scene is empty"));
    };
    let kept: Vec<_> = d
        .geometry
        .rough
        .iter()
        .filter(|s| s.kind != SetKind::Sketch)
        .cloned()
        .collect();
    prop_assert_eq!(&v.geometry.rough, &kept);
    prop_assert_eq!(&v.geometry.outline, &d.geometry.outline);
    inside(v.geometry, v.origin, v.bounds, e.stroke.width)?;
    prop_assert_eq!(v.bounds, d.bounds);
    prop_assert_eq!(outline.bounds_of(&e.id), Some(d.bounds));
    Ok(())
}

fn side() -> impl Strategy<Value = i32> {
    prop_oneof![
        1..=60i32,
        60..=5_000i32,
        5_000..=200_000i32,
        65_000..=66_100i32,
        4_000..=4_200i32,
        200_000..=16_777_216i32
    ]
}

fn fill() -> impl Strategy<Value = Option<FillStyle>> {
    prop_oneof![
        Just(None),
        Just(Some(FillStyle::Solid)),
        Just(Some(FillStyle::Hachure)),
        Just(Some(FillStyle::CrossHatch)),
        Just(Some(FillStyle::Zigzag)),
    ]
}

fn stroke() -> impl Strategy<Value = (u16, u16, Dash)> {
    let dash = prop_oneof![Just(Dash::Solid), Just(Dash::Dashed), Just(Dash::Dotted)];
    (prop_oneof![0..=30u16, 0..=1000u16], 0..=100u16, dash)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn every_drawn_point_of_a_box_lies_inside_its_bounds(
        shape in 0..3u8,
        at in (-5_000..=5_000i32, -5_000..=5_000i32),
        w in side(),
        h in side(),
        fill in fill(),
        stroke in stroke(),
        seed in 1..=1_000_000u32,
    ) {
        check(&shaped(shape, at, (w, h), fill, stroke, seed))?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 4096, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "the long sweep, minutes: run whenever the bound, hachure or roughr changes"]
    fn every_drawn_point_lies_inside_its_bounds_over_a_long_sweep(
        shape in 0..3u8,
        at in (-5_000..=5_000i32, -5_000..=5_000i32),
        w in side(),
        h in side(),
        fill in fill(),
        stroke in stroke(),
        seed in 1..=1_000_000u32,
    ) {
        check(&shaped(shape, at, (w, h), fill, stroke, seed))?;
    }
}

/// (size, fill, width tenths, roughness tenths, dash).
type Worst = ((i32, i32), FillStyle, u16, u16, Dash);

/// The worst rows of the research sweeps.
const WORST: &[Worst] = &[
    ((200, 120), FillStyle::CrossHatch, 1, 100, Dash::Dashed),
    ((2_573, 2_573), FillStyle::Hachure, 2, 0, Dash::Solid),
    ((2_665, 2_665), FillStyle::Hachure, 1, 0, Dash::Solid),
    ((2_665, 2_665), FillStyle::CrossHatch, 1, 0, Dash::Solid),
    ((10_651, 10_651), FillStyle::Hachure, 1, 0, Dash::Solid),
    ((10_651, 10_651), FillStyle::Zigzag, 2, 0, Dash::Solid),
    ((4_000, 40), FillStyle::Hachure, 5, 0, Dash::Solid),
    ((20_000, 20_000), FillStyle::Zigzag, 10, 19, Dash::Dashed),
    ((40_000, 300), FillStyle::Hachure, 1, 10, Dash::Solid),
    ((40_000, 300), FillStyle::CrossHatch, 20, 100, Dash::Dashed),
    ((65_000, 65_000), FillStyle::CrossHatch, 1, 0, Dash::Solid),
    ((1_000, 1_000), FillStyle::Zigzag, 10, 100, Dash::Dashed),
];

#[test]
fn the_worst_research_rows_stay_inside_the_bound() {
    for &(size, fill, width, roughness, dash) in WORST {
        for shape in 0..3 {
            for seed in [7919, 2 * 7919, 3 * 7919, 4 * 7919] {
                let e = shaped(
                    shape,
                    (0, 0),
                    size,
                    Some(fill),
                    (width, roughness, dash),
                    seed,
                );
                check(&e).unwrap_or_else(|err| {
                    panic!("shape {shape} {size:?} {fill:?} seed {seed}: {err}")
                });
            }
        }
    }
}

/// Small, flat and zero-sized boxes, where roughness moves points furthest from the box
/// relative to its size.
const SMALL_AND_FLAT: &[(i32, i32)] = &[(1, 1), (2, 200), (200, 2), (200, 0), (0, 200), (0, 0)];

#[test]
fn small_and_flat_boxes_at_roughness_ten_stay_inside_the_bound() {
    let fills = [None, Some(FillStyle::Solid)]
        .into_iter()
        .chain(LINE_FILLS.map(Some));
    for fill in fills {
        for &size in SMALL_AND_FLAT {
            for shape in 0..3 {
                for (width, dash) in [(1, Dash::Solid), (20, Dash::Dashed), (100, Dash::Dotted)] {
                    for seed in [7919, 2 * 7919, 3 * 7919, 4 * 7919] {
                        let e = shaped(shape, (0, 0), size, fill, (width, 100, dash), seed);
                        check(&e).unwrap_or_else(|err| {
                            panic!(
                                "shape {shape} {size:?} {fill:?} width {width} seed {seed}: {err}"
                            )
                        });
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "the dense roughness-0 grid of the pad research, minutes: run whenever the bound changes"]
fn the_roughness_zero_grid_stays_inside_the_bound() {
    let mut side = 100.0f64;
    while side <= 65_536.0 {
        for denom in [1.0, 1.3, 2.0, 3.0, 5.0, 10.0, 30.0, 100.0, 300.0, 1000.0] {
            let (long, short) = (side.round() as i32, ((side / denom).round() as i32).max(20));
            for size in [(long, short), (short, long)] {
                for shape in 0..3 {
                    for fill in LINE_FILLS {
                        for width in [1, 2] {
                            let e = shaped(
                                shape,
                                (0, 0),
                                size,
                                Some(fill),
                                (width, 0, Dash::Solid),
                                7919,
                            );
                            check(&e).unwrap_or_else(|err| {
                                panic!("shape {shape} {size:?} {fill:?} width {width}: {err}")
                            });
                        }
                    }
                }
            }
        }
        side *= 1.07;
    }
}

/// The largest side a board holds.
const SIDE_MAX: i32 = 1 << 24;

#[test]
fn long_zigzags_at_roughness_ten_stay_inside_the_bound() {
    for size in [(400_000, 100), (100, 400_000), (SIDE_MAX, 3_000)] {
        for shape in 0..3 {
            for seed in 1..=16 {
                let stroke = (0, 100, Dash::Solid);
                let e = shaped(shape, (0, 0), size, Some(FillStyle::Zigzag), stroke, seed);
                check(&e).unwrap_or_else(|err| panic!("shape {shape} {size:?} seed {seed}: {err}"));
            }
        }
    }
}

#[test]
fn a_hatch_with_no_stroke_width_stays_inside_the_bound_at_every_size() {
    // No stroke leaves the derived margin alone to hold the fill, far from the origin included.
    let sizes = [
        (4_096, 4_096),
        (4_097, 4_097),
        (65_000, 65_000),
        (65_537, 40),
        (SIDE_MAX, SIDE_MAX),
        (3, SIDE_MAX),
    ];
    for size in sizes {
        for fill in [FillStyle::Hachure, FillStyle::CrossHatch] {
            for shape in 0..3 {
                for at in [(0, 0), (SIDE_MAX, -SIDE_MAX)] {
                    for roughness in [0, 10, 100] {
                        let stroke = (0, roughness, Dash::Solid);
                        let e = shaped(shape, at, size, Some(fill), stroke, 7919);
                        check(&e).unwrap_or_else(|err| {
                            panic!("shape {shape} {size:?} {fill:?} at {at:?} roughness {roughness}: {err}")
                        });
                    }
                }
            }
        }
    }
}
