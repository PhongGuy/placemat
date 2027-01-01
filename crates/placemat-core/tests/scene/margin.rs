//! The fill-line margin: a line-filled box's bound is its outline's widened on every side by
//! 2 x adjusted roughness plus a share of its larger side, 2^-13 or, for a hachure or cross-hatch
//! past 4,096 units, 2^-32; the label block is unioned after.

use placemat_core::board::{Board, Dash, FillStyle, Kind};
use placemat_core::scene::{Rect, Scene};

use crate::util::{STUB, shaped};

/// (size, stroke, the margin of a hachure or cross-hatch, the margin of a zigzag).
type Row = ((i32, i32), (u16, u16, Dash), f64, f64);

/// The share of the larger side a hachure or cross-hatch past 4,096 units adds.
const FINE: f64 = 1.0 / 4_294_967_296.0;

const ROWS: &[Row] = &[
    // The default stroke, roughness 1.
    (
        (200, 100),
        (20, 10, Dash::Solid),
        2.0 + 200.0 / 8192.0,
        2.0 + 200.0 / 8192.0,
    ),
    // Roughness 10 on the thinnest dashed stroke.
    (
        (200, 120),
        (1, 100, Dash::Dashed),
        20.0 + 200.0 / 8192.0,
        20.0 + 200.0 / 8192.0,
    ),
    // A side under 20 halves roughness 3 to 1.5.
    (
        (30, 15),
        (20, 30, Dash::Dotted),
        3.0 + 30.0 / 8192.0,
        3.0 + 30.0 / 8192.0,
    ),
    // Both sides under 10: roughness 10 / 3, capped at 2.5.
    (
        (8, 6),
        (20, 100, Dash::Solid),
        5.0 + 8.0 / 8192.0,
        5.0 + 8.0 / 8192.0,
    ),
    // Roughness 0 leaves the side's share alone: the last f32 fill, then the first f64 one.
    ((4_096, 300), (1, 0, Dash::Solid), 0.5, 0.5),
    (
        (300, 4_097),
        (1, 0, Dash::Solid),
        4_097.0 * FINE,
        4_097.0 / 8192.0,
    ),
    (
        (40_000, 300),
        (1, 0, Dash::Solid),
        40_000.0 * FINE,
        40_000.0 / 8192.0,
    ),
    // Past 65,536 units, where the whole box is drawn in f64.
    (
        (70_000, 300),
        (20, 10, Dash::Solid),
        2.0 + 70_000.0 * FINE,
        2.0 + 70_000.0 / 8192.0,
    ),
];

const LINE_FILLS: [FillStyle; 3] = [FillStyle::Hachure, FillStyle::CrossHatch, FillStyle::Zigzag];

#[test]
fn a_line_filled_box_widens_its_outline_bound_by_the_derived_margin() {
    let none = Board::new();
    for shape in 0..3 {
        for &(size, stroke, hatch, zigzag) in ROWS {
            // The unfilled twin draws the same outline from the same seed, and no fill.
            let bare = shaped(shape, (10, -20), size, None, stroke, 7919);
            let bare = Scene::draft(&bare, &none, &STUB).bounds;
            for style in LINE_FILLS {
                let m = if style == FillStyle::Zigzag {
                    zigzag
                } else {
                    hatch
                };
                let e = shaped(shape, (10, -20), size, Some(style), stroke, 7919);
                let got = Scene::draft(&e, &none, &STUB).bounds;
                let want = [bare.x0 - m, bare.y0 - m, bare.x1 + m, bare.y1 + m];
                let edges = [got.x0, got.y0, got.x1, got.y1];
                for (g, w) in edges.iter().zip(want) {
                    assert!(
                        (g - w).abs() <= 1e-9,
                        "shape {shape} {size:?} {style:?}: {edges:?} vs {want:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_flat_line_filled_box_takes_no_margin() {
    let none = Board::new();
    for size in [(200, 0), (0, 120)] {
        let stroke = (20, 100, Dash::Solid);
        let bare = Scene::draft(&shaped(0, (0, 0), size, None, stroke, 7), &none, &STUB);
        let filled = Some(FillStyle::CrossHatch);
        let hatched = Scene::draft(&shaped(0, (0, 0), size, filled, stroke, 7), &none, &STUB);
        assert_eq!(hatched.bounds, bare.bounds, "{size:?}");
    }
}

#[test]
fn a_hatched_box_label_is_unioned_after_the_margin() {
    let none = Board::new();
    let text = "a label far wider than the box it sits in";
    let plain = shaped(
        0,
        (0, 0),
        (60, 60),
        Some(FillStyle::Hachure),
        (20, 10, Dash::Solid),
        3,
    );
    let mut labelled = plain.clone();
    if let Kind::Rect(b) = &mut labelled.kind {
        b.label = Some(text.to_owned());
    }
    let bare = Scene::draft(&plain, &none, &STUB).bounds;
    let d = Scene::draft(&labelled, &none, &STUB);
    let label = d.geometry.label.as_ref().unwrap();
    assert!(
        label.lines.len() > 2,
        "taller than the box: {:?}",
        label.lines
    );
    let (at, w, h) = (label.at, label.width(), 25.0 * label.lines.len() as f32);
    let (x, y) = (d.origin.0 + at.0, d.origin.1 + at.1);
    let block = Rect::new(x, y, x + f64::from(w), y + f64::from(h));
    assert_eq!(d.bounds, bare.union(&block));
}
