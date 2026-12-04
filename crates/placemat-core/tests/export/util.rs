//! Helpers for the export tests.

use placemat_core::board::Board;
use placemat_core::export::{self, Options};

pub fn svg_with(board: &Board, options: &Options) -> String {
    let mut out = Vec::new();
    export::svg(board, options, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

pub fn svg_of(board: &Board) -> String {
    svg_with(board, &Options::default())
}

/// The four viewBox numbers.
pub fn view_box(svg: &str) -> [f64; 4] {
    let v = svg
        .split("viewBox=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let n: Vec<f64> = v.split(' ').map(|t| t.parse().unwrap()).collect();
    [n[0], n[1], n[2], n[3]]
}
