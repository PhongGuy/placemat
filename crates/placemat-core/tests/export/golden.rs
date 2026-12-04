//! Each golden board's export, byte for byte on Linux and within a rounding step everywhere.

use std::path::{Path, PathBuf};

use crate::scene_util::bless_or_compare;
use crate::util::{board, clean, numbers, parses, svg_of};

pub const GOLDENS: &[&str] = &[
    "boards/canonical/heads.board",
    "boards/canonical/line.board",
    "boards/canonical/diamond.board",
    "export/shapes.board",
    "export/ink.board",
];

fn golden(rel: &str) -> PathBuf {
    let name = rel.trim_end_matches(".board").replace('/', "-");
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/export/golden")
        .join(format!("{name}.svg"))
}

// roughr's sin and cos go through the platform libm, so exact bytes are pinned on Linux only.
#[cfg(target_os = "linux")]
#[test]
fn exports_match_the_goldens() {
    for rel in GOLDENS {
        bless_or_compare(&golden(rel), &svg_of(&board(rel)), "the export changed");
    }
}

#[test]
fn exports_match_the_goldens_within_a_rounding_step() {
    for rel in GOLDENS {
        let committed = std::fs::read_to_string(golden(rel)).unwrap();
        let now = svg_of(&board(rel));
        let strip = |s: &str| s.replace(|c: char| c.is_ascii_digit() || c == '-' || c == '.', "");
        assert_eq!(
            strip(&committed),
            strip(&now),
            "{rel}: the structure differs"
        );
        for (a, b) in numbers(&committed).iter().zip(numbers(&now)) {
            let (a, b): (f64, f64) = (a.parse().unwrap(), b.parse().unwrap());
            assert!((a - b).abs() <= 0.0101, "{rel}: {a} vs {b}");
        }
    }
}

#[test]
fn every_golden_board_exports_clean_and_parses() {
    for rel in GOLDENS {
        let svg = svg_of(&board(rel));
        clean(&svg);
        parses(&svg);
        for n in numbers(&svg) {
            assert!(
                n != "-0" && n.split('.').nth(1).is_none_or(|d| d.len() <= 2),
                "{rel}: {n}"
            );
        }
    }
}
