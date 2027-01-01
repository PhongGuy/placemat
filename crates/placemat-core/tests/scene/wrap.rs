//! Box labels broken inside their shape: the scene, the editor's answer and the exports agree.

use placemat_core::board::{Board, Dash, Element, Kind, LABEL_FONT, Point, Text, load};
use placemat_core::edit::{BoxShape, fit_label};
use placemat_core::font::BundledMeasure;
use placemat_core::scene::{Label, LabelLine, Scene, TextMeasure, label_size, wrapped_label};
use proptest::prelude::*;

use crate::util::{STUB, arrow, everything, shaped};

/// A box of `shape` (0 rect, 1 ellipse, 2 diamond) sized `size` at the origin, with no label.
fn bare(shape: u8, size: (i32, i32)) -> Element {
    shaped(shape, (0, 0), size, None, (20, 10, Dash::Solid), 1)
}

/// What the scene draws for `e` with `text` as its label.
fn drawn(e: &Element, text: &str, m: &dyn TextMeasure) -> Label {
    let mut e = e.clone();
    let (Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b)) = &mut e.kind else {
        panic!("not a box");
    };
    b.label = Some(text.to_owned());
    Scene::draft(&e, &Board::new(), m).geometry.label.unwrap()
}

fn texts(rows: &[LabelLine]) -> Vec<&str> {
    rows.iter().map(|r| r.text.as_str()).collect()
}

#[test]
fn known_labels_break_where_they_should_and_say_whether_the_editor_can_follow() {
    let check = |w: i32, text: &str, rows: &[&str], matches: bool| {
        let got = wrapped_label(&bare(0, (w, 100)), text, &BundledMeasure).unwrap();
        assert_eq!(
            (texts(&got.rows), got.matches),
            (rows.to_vec(), matches),
            "{text} at {w}"
        );
    };
    for w in 82..=98 {
        check(w, "Payment gateway", &["Payment", "gateway"], true);
    }
    check(81, "Payment gateway", &["Paymen", "t", "gateway"], true);
    // The kit fits "the token" beside the blank it counts after "Validates"; core has no room yet.
    for w in [90, 106] {
        check(
            w,
            "Validates the token",
            &["Validates", "the", "token"],
            false,
        );
    }
    check(
        107,
        "Validates the token",
        &["Validates", "the token"],
        true,
    );
    check(
        90,
        "Customer database",
        &["Customer", "databas", "e"],
        false,
    );
    check(91, "Customer database", &["Customer", "database"], true);
}

#[test]
fn a_word_wider_than_the_chord_stays_whole_in_a_shape_that_is_wider() {
    let e = bare(2, (200, 140));
    let got = wrapped_label(&e, "Does the user have permission?", &BundledMeasure).unwrap();
    assert_eq!(texts(&got.rows), ["Does the", "user have", "permission?"]);
    assert!(got.matches);
}

#[test]
fn only_a_box_with_a_label_outside_it_is_broken() {
    let text = "a label far too long for the shape it sits in";
    assert!(wrapped_label(&bare(0, (100, 100)), text, &STUB).is_some());
    assert_eq!(
        wrapped_label(&bare(0, (100, 100)), "", &STUB),
        None,
        "no label"
    );
    assert_eq!(
        wrapped_label(&bare(0, (100, 0)), text, &STUB),
        None,
        "a flat box"
    );
    assert_eq!(
        wrapped_label(&arrow("x", "a1", "a", "b"), text, &STUB),
        None
    );
    let mut free = bare(0, (100, 100));
    free.kind = Kind::Text(Text::new(Point::new(0, 0), text.to_owned()));
    assert_eq!(wrapped_label(&free, text, &STUB), None);
}

#[test]
fn a_box_fitted_to_its_label_never_breaks_it() {
    let shapes = [
        (0, BoxShape::Rect),
        (1, BoxShape::Ellipse),
        (2, BoxShape::Diamond),
    ];
    let measures: [&dyn TextMeasure; 2] = [&STUB, &BundledMeasure];
    for text in [
        "ab",
        "Validates the token\nthen refreshes the user session",
        "a\n\n   \nb",
    ] {
        for m in measures {
            for (n, shape) in shapes {
                let size = fit_label(shape, text, m);
                let got = wrapped_label(&bare(n, (size.w, size.h)), text, m);
                assert_eq!(got, None, "{text:?} in {shape:?}");
            }
        }
    }
}

#[test]
fn a_resized_box_breaks_its_label_again() {
    let lines = |w| {
        let label = drawn(&bare(0, (w, 100)), "Payment gateway", &STUB);
        label
            .lines
            .iter()
            .map(|l| l.text.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(lines(150), ["Payment gateway"]);
    assert_eq!(lines(149), ["Payment", "gateway"]);
}

const LABELS: [&str; 8] = [
    "Payment gateway",
    "Validates the token\nthen refreshes the user session",
    "  leading and trailing  ",
    "one\n   \nthree",
    "report\u{202E}txt.exe p\u{430}ypal",
    "Payment \u{A0}gateway",
    "漢字のラベル、長い。カタカナ",
    "a",
];

proptest! {
    /// A label inside its outline is laid out as it is stored; any other as `wrapped_label` says.
    /// Either way its block sits on the shape's centre.
    #[test]
    fn the_scene_draws_the_rows_the_editor_is_given(
        shape in 0..3_u8,
        (w, h) in (1..400_i32, 1..400_i32),
        flip in prop::bool::ANY,
        text in prop::sample::select(LABELS.to_vec()),
    ) {
        let (bw, bh) = label_size(text, &STUB);
        let (rw, rh) = (f64::from(bw) / f64::from(w), f64::from(bh) / f64::from(h));
        let over = match shape {
            0 => rw.max(rh),
            1 => rw * rw + rh * rh,
            _ => rw + rh,
        };
        // On the outline itself the last bit of a sum decides.
        prop_assume!(shape == 0 || (over - 1.0).abs() > 1e-9);
        let e = bare(shape, (if flip { -w } else { w }, h));
        let label = drawn(&e, text, &STUB);
        match wrapped_label(&e, text, &STUB) {
            None => {
                prop_assert!(over <= 1.0, "left {} over its outline", over);
                let stored: Vec<LabelLine> = text.split('\n').map(LabelLine::new).collect();
                prop_assert_eq!(texts(&label.lines), texts(&stored));
                prop_assert_eq!(label.width(), bw);
            }
            Some(wrapped) => {
                prop_assert!(over > 1.0, "broke a label that fits");
                prop_assert_eq!(&label.lines, &wrapped.rows);
                prop_assert!(wrapped.width.is_finite());
            }
        }
        let size = f32::from(LABEL_FONT.size) / 10.0;
        let widest = label.lines.iter()
            .map(|l| STUB.line_width(&l.text, size, LABEL_FONT.family))
            .fold(0.0, f32::max);
        prop_assert_eq!(label.width(), widest);
        let high = 25.0 * label.lines.len() as f64;
        prop_assert!((label.at.0 + f64::from(widest) / 2.0 - f64::from(w) / 2.0).abs() < 0.01);
        prop_assert!((label.at.1 + high / 2.0 - f64::from(h) / 2.0).abs() < 0.01);
    }
}

#[test]
fn the_canvas_and_the_exports_draw_the_same_rows() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/export/wrapped.board"
    );
    let board = load(&std::fs::read(path).unwrap()).unwrap().board;
    // The canvas and an export's framing build the outline scene, an export's drawing the full one.
    let labels = |scene: &Scene| -> Vec<Label> {
        let seen = scene.visible(everything());
        seen.map(|v| v.geometry.label.clone().unwrap()).collect()
    };
    let canvas = labels(&Scene::outline(&board, &BundledMeasure));
    assert_eq!(canvas, labels(&Scene::build(&board, &BundledMeasure)));
    let rows: Vec<Vec<&str>> = canvas.iter().map(|l| texts(&l.lines)).collect();
    assert_eq!(rows[0], ["Payment", "gateway"]);
    assert!(
        rows.iter().all(|r| r.len() > 1),
        "every label is broken: {rows:?}"
    );
}
