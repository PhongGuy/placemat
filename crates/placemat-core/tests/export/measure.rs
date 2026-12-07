//! Worst-case export size and peak memory through the real writer; Linux only (VmHWM).
//! One case per process, so each VmHWM peak belongs to that case alone.

use std::time::Instant;

use placemat_core::board::Board;
use placemat_core::export::{self, Options};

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
        "{case}: png {r:?} png_s {secs:.1} peak_mib {:.0}",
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
