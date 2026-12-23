//! Worst-case export size and peak memory through the real writer; Linux only (VmHWM).
//! One case per process, so each VmHWM peak belongs to that case alone.

use std::time::Instant;

use placemat_core::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Point, Seed, Size,
};
use placemat_core::export::{self, Options};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

use crate::util::view_box;
use crate::worst;

fn svg(case: &str, board: &Board) {
    let start = Instant::now();
    let mut out = Vec::new();
    let r = export::svg(board, &Options::default(), &mut out);
    let secs = start.elapsed().as_secs_f64();
    println!(
        "{case}: {r:?} svg_bytes {} svg_s {secs:.1} peak_mib {:.0}",
        out.len(),
        worst::peak_mib()
    );
}

#[test]
#[ignore = "measurement; run alone"]
fn text_plain_svg() {
    svg("text_plain", &worst::text_plain());
}

#[test]
#[ignore = "measurement; run alone"]
fn text_tags_svg() {
    svg("text_tags", &worst::text_tags());
}

#[test]
#[ignore = "measurement; run alone"]
fn ink_svg() {
    svg("ink", &worst::ink());
}

#[test]
#[ignore = "measurement; run alone"]
fn hatched_svg() {
    let n = worst::boxes();
    svg(&format!("hatched_{n}"), &worst::hatched(n));
}

fn png(case: &str, board: &Board) {
    let start = Instant::now();
    let r = export::png(board, 2, &Options::default()).map(|bytes| bytes.len());
    let secs = start.elapsed().as_secs_f64();
    println!(
        "{case}: png {r:?} png_s {secs:.3} peak_mib {:.0}",
        worst::peak_mib()
    );
}

#[test]
#[ignore = "measurement; run alone"]
fn text_plain_png() {
    png("text_plain", &worst::text_plain());
}

#[test]
#[ignore = "measurement; run alone"]
fn text_tags_png() {
    png("text_tags", &worst::text_tags());
}

#[test]
#[ignore = "measurement; run alone"]
fn ink_png() {
    png("ink", &worst::ink());
}

#[test]
#[ignore = "measurement; run alone"]
fn hatched_png() {
    let n = worst::boxes();
    png(&format!("hatched_{n}"), &worst::hatched(n));
}

/// The PNG drawn as before batching: the whole SVG, one parse, one render at 2x, then encode.
fn single_png(case: &str, board: &Board) {
    let start = Instant::now();
    let mut svg = Vec::new();
    export::svg(board, &Options::default(), &mut svg).unwrap();
    let [_, _, w, h] = view_box(std::str::from_utf8(&svg).unwrap());
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default()).unwrap();
    drop(svg);
    let mut pixmap = Pixmap::new((w * 2.0).ceil() as u32, (h * 2.0).ceil() as u32).unwrap();
    resvg::render(&tree, Transform::from_scale(2.0, 2.0), &mut pixmap.as_mut());
    drop(tree);
    let bytes = pixmap.encode_png().unwrap().len();
    let secs = start.elapsed().as_secs_f64();
    println!(
        "{case}: single png {bytes} png_s {secs:.3} peak_mib {:.0}",
        worst::peak_mib()
    );
}

/// 4,000 plain 40-unit boxes on a grid: many elements, little ink each.
fn small_boxes() -> Board {
    let mut b = Board::new();
    for i in 0..4000 {
        let at = Point::new((i % 80) * 50, (i / 80) * 50);
        let e = Element::new(
            ElementId::new(&format!("s{i:04}")).unwrap(),
            Seed::new(1).unwrap(),
            b.next_z().unwrap(),
            Kind::Rect(Boxed::new(at, Size::new(40, 40))),
        );
        b.insert(e).unwrap();
    }
    b
}

#[test]
#[ignore = "measurement; run alone"]
fn text_plain_png_single() {
    single_png("text_plain", &worst::text_plain());
}

#[test]
#[ignore = "measurement; run alone"]
fn ink_png_single() {
    single_png("ink", &worst::ink());
}

#[test]
#[ignore = "measurement; run alone"]
fn small_boxes_png() {
    png("small_boxes", &small_boxes());
}

#[test]
#[ignore = "measurement; run alone"]
fn small_boxes_png_single() {
    single_png("small_boxes", &small_boxes());
}

/// [`small_boxes`] cross-hatched: a line-filled board whose PNG succeeds.
fn small_hatched() -> Board {
    let mut b = Board::new();
    for e in small_boxes().paint_order() {
        let mut e = e.clone();
        if let Kind::Rect(body) = &mut e.kind {
            body.fill = Fill::Colour {
                colour: Colour::rgb(0xa5, 0xd8, 0xff),
                style: FillStyle::CrossHatch,
            };
        }
        b.insert(e).unwrap();
    }
    b
}

#[test]
#[ignore = "measurement; run alone"]
fn small_hatched_svg() {
    svg("small_hatched", &small_hatched());
}

#[test]
#[ignore = "measurement; run alone"]
fn small_hatched_png() {
    png("small_hatched", &small_hatched());
}
