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
    "boards/canonical/rect.board",
    "boards/canonical/ellipse.board",
    "boards/canonical/arrow.board",
    "boards/canonical/text.board",
    "boards/canonical/escapes.board",
    "boards/hidden/labels.board",
    "boards/hand/text.board",
    "export/labels.board",
];

fn golden(rel: &str) -> PathBuf {
    let name = rel.trim_end_matches(".board").replace('/', "-");
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/export/golden")
        .join(format!("{name}.svg"))
}

#[test]
fn exports_match_the_goldens_exactly_on_linux_and_within_a_rounding_step() {
    for rel in GOLDENS {
        let now = svg_of(&board(rel));
        // roughr's sin and cos go through the platform libm, so exact bytes are pinned on Linux
        // only; this one test also blesses, so no other test reads a golden mid-write.
        let committed = if cfg!(target_os = "linux") {
            bless_or_compare(&golden(rel), &now, "the export changed")
        } else {
            std::fs::read_to_string(golden(rel)).unwrap()
        };
        clean(&committed);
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

#[test]
fn the_content_check_rejects_what_a_board_could_inject() {
    let path = r##"<path d="M0 0" stroke="#1e1e1e"/>"##;
    let bad = [
        r##"<image href="#h1"/>"##,
        "<foreignObject><p>x</p></foreignObject>",
        "<style>path{}</style>",
        "<script>alert(1)</script>",
        "<text>hi</text>",
        "<!-- a comment -->",
        r##"<g onload="alert(1)"></g>"##,
        r##"<g ONclick="x"></g>"##,
        r##"<path d="M0 0" fill="url(#x)"/>"##,
        r##"<path d="M0 0" style="@import 'x'"/>"##,
        r##"<path d="M0 0" fill="URL(#x)"/>"##,
        r##"<path d="M0 0" style="@IMPORT 'x'"/>"##,
        r##"<path d="M0 0" fill="&#117;rl(#x)"/>"##,
        r##"<use href="https://example.com/a.svg#h1"/>"##,
        r##"<use href='#h1x'/>"##,
        r##"<use href='javascript:alert(1)'/>"##,
        r##"<use href="#x1"/>"##,
        r##"<use href="#h"/>"##,
        r##"<path d="M0 0" stroke="#1e1e1e80"/>"##,
    ];
    for inner in bad {
        let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg">{path}{inner}</svg>"##);
        let caught = std::panic::catch_unwind(|| clean(&svg));
        assert!(caught.is_err(), "clean let through {inner}");
    }
    clean(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><path id="h1" d="M0 0"/></defs>{path}<use href="#h1"/><use href='#i22'/></svg>"##
    ));
}
