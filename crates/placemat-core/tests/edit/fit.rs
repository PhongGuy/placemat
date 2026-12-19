//! The box size that holds a label with room around it.

use std::f64::consts::SQRT_2;

use placemat_core::board::{Board, Boxed, FontFamily, Kind, LABEL_FONT, Point};
use placemat_core::edit::{BoxShape, DEFAULT_BOX_SIDE, LABEL_FIT_PAD, fit_label};
use placemat_core::font::BundledMeasure;
use placemat_core::scene::{Scene, TextMeasure, label_size};

use crate::util::{STUB, el};

const SHAPES: [(BoxShape, f64); 3] = [
    (BoxShape::Rect, 1.0),
    (BoxShape::Ellipse, SQRT_2),
    (BoxShape::Diamond, 2.0),
];

/// Wider than the default box in either measure.
const LONG: &str = "a long label that is wider than the default box";

/// The label font size in world units.
fn font_size() -> f32 {
    f32::from(LABEL_FONT.size) / 10.0
}

/// The label size rounded up, plus the pad on each side.
fn padded(label: &str, m: &dyn TextMeasure) -> (i32, i32) {
    let (w, h) = label_size(label, m);
    (
        w.ceil() as i32 + 2 * LABEL_FIT_PAD,
        h.ceil() as i32 + 2 * LABEL_FIT_PAD,
    )
}

/// `side` times a shape's factor, rounded up.
fn grown(side: i32, factor: f64) -> i32 {
    (f64::from(side) * factor).ceil() as i32
}

fn fit(shape: BoxShape, label: &str, m: &dyn TextMeasure) -> (i32, i32) {
    let s = fit_label(shape, label, m);
    (s.w, s.h)
}

#[test]
fn the_pad_is_half_the_label_font_size() {
    assert_eq!(LABEL_FIT_PAD, i32::from(LABEL_FONT.size) / 20);
}

#[test]
fn label_size_is_the_block_the_scene_lays_out() {
    let family = LABEL_FONT.family;
    let line = STUB.line_height(font_size(), family);
    let wide = STUB.line_width("abcd", font_size(), family);
    assert_eq!(label_size("abcd", &STUB), (wide, line));
    assert_eq!(label_size("ab\nabcd", &STUB), (wide, 2.0 * line));
}

#[test]
fn a_long_label_gives_the_fitted_size() {
    let measures: [&dyn TextMeasure; 2] = [&STUB, &BundledMeasure];
    for m in measures {
        let (w, h) = padded(LONG, m);
        assert!(
            w > DEFAULT_BOX_SIDE,
            "the label must be wider than the minimum"
        );
        for (shape, factor) in SHAPES {
            assert_eq!(
                fit(shape, LONG, m),
                (grown(w, factor), grown(h, factor)),
                "{shape:?}"
            );
        }
    }
}

#[test]
fn a_short_label_gives_the_minimum_width_and_its_own_height() {
    let measures: [&dyn TextMeasure; 2] = [&STUB, &BundledMeasure];
    for m in measures {
        let (w, h) = padded("A", m);
        for (shape, factor) in SHAPES {
            assert!(
                grown(w, factor) < DEFAULT_BOX_SIDE,
                "{shape:?}: not a short label"
            );
            assert_eq!(
                fit(shape, "A", m),
                (DEFAULT_BOX_SIDE, grown(h, factor)),
                "{shape:?}"
            );
        }
        assert!(
            grown(h, 1.0) < DEFAULT_BOX_SIDE,
            "the height has no minimum"
        );
    }
}

#[test]
fn the_padded_block_lies_inside_the_ellipse_and_the_diamond() {
    let measures: [&dyn TextMeasure; 2] = [&STUB, &BundledMeasure];
    for m in measures {
        for label in [
            "A",
            "Web client",
            "two\nlines of text",
            LONG,
            "\u{65e5}\u{672c}\u{8a9e}",
        ] {
            let (w, h) = padded(label, m);
            let (half_w, half_h) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
            let e = fit(BoxShape::Ellipse, label, m);
            let d = fit(BoxShape::Diamond, label, m);
            // Each corner of the block, from the shared centre, in the outline's unit frame.
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let unit = |size: (i32, i32)| {
                    (
                        sx * half_w / (f64::from(size.0) / 2.0),
                        sy * half_h / (f64::from(size.1) / 2.0),
                    )
                };
                let (u, v): (f64, f64) = unit(e);
                assert!(u * u + v * v <= 1.0 + 1e-9, "{label:?}: ellipse {e:?}");
                let (u, v): (f64, f64) = unit(d);
                assert!(u.abs() + v.abs() <= 1.0 + 1e-9, "{label:?}: diamond {d:?}");
            }
            let r = fit(BoxShape::Rect, label, m);
            assert!(r.0 >= w && r.1 >= h, "{label:?}: rectangle {r:?}");
        }
    }
}

#[test]
fn the_scene_centres_the_label_with_at_least_the_pad_around_it() {
    for label in ["A", LONG] {
        let size = fit_label(BoxShape::Rect, label, &STUB);
        let (w, h) = label_size(label, &STUB);
        let mut b = Boxed::new(Point::new(0, 0), size);
        b.label = Some(label.to_owned());
        let e = el("a", "a1", Kind::Rect(b));
        let draft = Scene::draft(&e, &Board::new(), &STUB);
        let at = draft.geometry.label.unwrap().at;
        let want = (
            (f64::from(size.w) - f64::from(w)) / 2.0,
            (f64::from(size.h) - f64::from(h)) / 2.0,
        );
        assert_eq!(at, want, "{label:?}");
        let pad = f64::from(LABEL_FIT_PAD);
        assert!(at.0 >= pad && at.1 >= pad, "{label:?}: {at:?}");
    }
}

#[test]
fn a_blank_label_gives_the_default_square() {
    for blank in ["", "  ", " \n\t"] {
        for (shape, _) in SHAPES {
            assert_eq!(
                fit(shape, blank, &STUB),
                (DEFAULT_BOX_SIDE, DEFAULT_BOX_SIDE),
                "{shape:?} {blank:?}"
            );
        }
    }
}

#[test]
fn a_carriage_return_line_break_fits_as_a_line_feed() {
    let want = fit(BoxShape::Rect, "ab\nabcd", &STUB);
    assert_eq!(fit(BoxShape::Rect, "ab\r\nabcd", &STUB), want);
    assert_eq!(fit(BoxShape::Rect, "ab\rabcd", &STUB), want);
}

/// A measure that answers with whatever width it was built with.
struct Wide(f32);

impl TextMeasure for Wide {
    fn line_width(&self, _: &str, _: f32, _: FontFamily) -> f32 {
        self.0
    }

    fn line_height(&self, size: f32, _: FontFamily) -> f32 {
        1.25 * size
    }
}

#[test]
fn a_wild_measure_stays_inside_the_coordinate_range() {
    for (shape, _) in SHAPES {
        let huge = fit_label(shape, "A", &Wide(f32::MAX));
        assert_eq!(huge.w, 1 << 24, "{shape:?}");
        for wild in [f32::NAN, f32::INFINITY, -5.0] {
            // The layout counts such a width as 0, so only the minimum width is left.
            let s = fit_label(shape, "A", &Wide(wild));
            assert_eq!(s.w, DEFAULT_BOX_SIDE, "{shape:?} {wild}");
            assert!((1..=1 << 24).contains(&s.h), "{shape:?} {wild}: {}", s.h);
        }
    }
}
