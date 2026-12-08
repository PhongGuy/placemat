//! Line fills stay inside their shape: hachure and cross-hatch end on the edge, zigzag within
//! its half-gap start offset.

use placemat_core::board::{Board, Colour, Fill, FillStyle, Kind, load};
use placemat_core::scene::{Geometry, Op, Scene, SetKind};

use crate::board_util::fixture;
use crate::util::{STUB, everything, rect};

/// roughr's default max_randomness_offset, the furthest one endpoint jitters at roughness 1.
const MAX_RANDOMNESS_OFFSET: f32 = 2.0;

fn element(board: &str, id: &str) -> Geometry {
    let board = load(fixture(&format!("canonical/{board}.board")).as_bytes())
        .unwrap()
        .board;
    let scene = Scene::build(&board, &STUB);
    let v = scene.visible(everything()).find(|v| v.id.to_string() == id);
    v.unwrap().geometry.clone()
}

fn fill_points(g: &Geometry) -> Vec<(f64, f64)> {
    let fills = g.rough.iter().filter(|s| s.kind == SetKind::Sketch);
    let points: Vec<(f64, f64)> = fills
        .flat_map(|s| s.ops())
        .flat_map(|op| match op {
            Op::Move(x, y) | Op::Line(x, y) => vec![(x, y)],
            Op::Cubic([a, b, c, d, e, f]) => vec![(a, b), (c, d), (e, f)],
            _ => panic!("an op this test does not know"),
        })
        .collect();
    assert!(!points.is_empty(), "no fill ops");
    points
}

/// The furthest any fill point lies outside the 200 x 100 box at the local origin.
fn past_box(g: &Geometry) -> f64 {
    fill_points(g)
        .iter()
        .map(|&(x, y)| (-x).max(x - 200.0).max(-y).max(y - 100.0))
        .fold(0.0, f64::max)
}

#[test]
fn a_smooth_cross_hatch_ends_on_its_box() {
    let past = past_box(&element("rect", "7hWc4nRd"));
    assert!(past <= 1e-3, "cross-hatch reaches {past} past its box");
}

#[test]
fn a_rough_hachure_stays_within_its_jitter_of_its_box() {
    let past = past_box(&element("rect", "3kTq8wZp"));
    assert!(
        past <= f64::from(MAX_RANDOMNESS_OFFSET),
        "hachure reaches {past} past its box"
    );
}

#[test]
fn a_zigzag_stays_within_half_a_gap_and_its_jitter_of_its_ellipse() {
    // A 160 x 90 ellipse at width 2: gap 8. roughr jitters the fill polygon's radii by up to 5
    // percent and each of its points by up to 1 before the lines are cut.
    let (rx, ry, gap) = (80.0f32, 45.0f32, 8.0f32);
    let slack = gap / 2.0 + MAX_RANDOMNESS_OFFSET + 1.0;
    let (ax, ay) = (rx * 1.05 + slack, ry * 1.05 + slack);
    let [rx, ry, ax, ay] = [rx, ry, ax, ay].map(f64::from);
    let worst = fill_points(&element("ellipse", "b2Dy6sKu"))
        .iter()
        .map(|&(x, y)| ((x - rx) / ax).powi(2) + ((y - ry) / ay).powi(2))
        .fold(0.0, f64::max);
    assert!(
        worst <= 1.0,
        "zigzag reaches {worst} of its allowed ellipse"
    );
}

#[test]
fn a_smooth_zigzag_stays_within_half_a_gap_of_its_box() {
    // Width 2 gives gap 8; at roughness 0 only zigzag's own half-gap start offset may leave the box.
    let mut e = rect("zig", "a1", 0, 0);
    (e.stroke.width, e.stroke.roughness) = (20, 0);
    if let Kind::Rect(b) = &mut e.kind {
        b.fill = Fill::Colour {
            colour: Colour::rgb(0, 0, 0),
            style: FillStyle::Zigzag,
        };
    }
    let mut board = Board::new();
    board.insert(e).unwrap();
    let scene = Scene::build(&board, &STUB);
    let v = scene.visible(everything()).next().unwrap();
    let past = past_box(v.geometry);
    assert!(past <= 4.0 + 1e-3, "zigzag reaches {past} past its box");
}
