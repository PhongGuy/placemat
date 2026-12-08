//! The header sniff: a board that fails to load but whose header names a newer version
//! reports `Newer`; anything else keeps the original error.

use placemat_core::board::{Access, LIMITS, LoadError, VERSION, load};

const NEXT: u32 = VERSION + 1;

fn err(bytes: &[u8]) -> LoadError {
    load(bytes).unwrap_err()
}

/// `text` padded with newlines to one byte past the hard cap.
fn oversized(text: &str) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.resize(LIMITS.hard_bytes + 1, b'\n');
    bytes
}

/// Five nested children blocks, one past the reader's depth bound.
fn deep(version: u32) -> String {
    format!(
        "placemat-board version={version}\n\nw {{\n    a {{\n        b {{\n            c {{\n                d {{\n                    e 1\n                }}\n            }}\n        }}\n    }}\n}}\n"
    )
}

/// An unknown node whose line is not KDL.
fn broken(version: u32) -> String {
    format!("placemat-board version={version}\n\nw {{\n    corner 0 = 1\n}}\n")
}

/// A rect whose `at` line has a shape this build refuses.
fn new_shape(version: u32) -> String {
    format!(
        "placemat-board version={version}\n\nrect \"a\" {{\n    at \"left\" 0\n    seed 1\n    size 1 1\n    fill none\n    stroke \"#000000\" width=1 roughness=0 dash=solid\n    z \"a1\"\n}}\n"
    )
}

/// An unknown node holding a string one byte past the reader's string bound.
fn over_limit(version: u32) -> String {
    let big = "x".repeat((1 << 20) + 1);
    format!("placemat-board version={version}\n\nw \"k\" b=\"{big}\"\n")
}

#[test]
fn a_newer_board_nested_past_the_depth_cap_is_newer() {
    assert!(
        matches!(err(deep(VERSION).as_bytes()), LoadError::Syntax { .. }),
        "the current version keeps its syntax error"
    );
    assert_eq!(err(deep(NEXT).as_bytes()), LoadError::Newer { found: NEXT });
}

#[test]
fn a_newer_board_with_a_line_this_build_cannot_read_is_newer() {
    assert!(
        matches!(err(broken(VERSION).as_bytes()), LoadError::Syntax { .. }),
        "syntax error kept"
    );
    assert_eq!(
        err(broken(NEXT).as_bytes()),
        LoadError::Newer { found: NEXT }
    );
    assert!(
        matches!(
            err(new_shape(VERSION).as_bytes()),
            LoadError::Invalid { .. }
        ),
        "invalid kept"
    );
    assert_eq!(
        err(new_shape(NEXT).as_bytes()),
        LoadError::Newer { found: NEXT }
    );
}

#[test]
fn a_newer_board_over_a_limit_is_newer() {
    assert!(
        matches!(
            err(over_limit(VERSION).as_bytes()),
            LoadError::OverLimit { .. }
        ),
        "over-limit kept"
    );
    assert_eq!(
        err(over_limit(NEXT).as_bytes()),
        LoadError::Newer { found: NEXT }
    );
}

#[test]
fn a_newer_board_over_the_byte_cap_or_not_utf8_is_newer() {
    let header = |v: u32| format!("placemat-board version={v}\n");
    assert_eq!(err(&oversized(&header(VERSION))), LoadError::TooLarge);
    assert_eq!(
        err(&oversized(&header(NEXT))),
        LoadError::Newer { found: NEXT }
    );
    let not_utf8 = |v: u32| [header(v).as_bytes(), b"\xff"].concat();
    assert_eq!(err(&not_utf8(VERSION)), LoadError::NotUtf8);
    assert_eq!(err(&not_utf8(NEXT)), LoadError::Newer { found: NEXT });
}

#[test]
fn every_terminator_ends_the_version() {
    for t in [" ", "\t", "\r", "\n", ";"] {
        let text = format!("placemat-board version={NEXT}{t}");
        assert_eq!(
            err(&oversized(&text)),
            LoadError::Newer { found: NEXT },
            "terminator {t:?}"
        );
    }
    let entries = format!("placemat-board version={NEXT} future=#true \"x\"\n");
    assert_eq!(
        err(&oversized(&entries)),
        LoadError::Newer { found: NEXT },
        "later header entries are not inspected"
    );
}

#[test]
fn nine_digits_match_and_ten_do_not() {
    let nine = format!("placemat-board version={NEXT:09}\n");
    assert_eq!(err(&oversized(&nine)), LoadError::Newer { found: NEXT });
    let ten = format!("placemat-board version={NEXT:010}\n");
    assert_eq!(err(&oversized(&ten)), LoadError::TooLarge);
}

#[test]
fn anything_but_the_exact_prefix_keeps_the_original_error() {
    for text in [
        format!(" placemat-board version={NEXT}\n"),
        format!("\u{feff}placemat-board version={NEXT}\n"),
        format!("// c\nplacemat-board version={NEXT}\n"),
        format!("placemat-board /* c */ version={NEXT}\n"),
        format!("placemat-board  version={NEXT}\n"),
        format!("placemat-board version={NEXT}x\n"),
        format!("placemat-board version=+{NEXT}\n"),
        "placemat-board version=\n".to_owned(),
        format!("Placemat-board version={NEXT}\n"),
    ] {
        assert_eq!(err(&oversized(&text)), LoadError::TooLarge, "{text:?}");
    }
}

#[test]
fn a_header_only_newer_board_loads_read_only() {
    // End of file is no terminator, but such a file loads, so the sniff never runs on it.
    let loaded = load(format!("placemat-board version={NEXT}").as_bytes()).unwrap();
    assert_eq!(loaded.access, Access::ReadOnly { found: NEXT });
}
