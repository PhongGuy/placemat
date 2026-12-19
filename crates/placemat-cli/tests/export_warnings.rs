//! What an export says on standard error while still exiting 0.

use std::path::Path;

use placemat_cli::export::{glyph_warning, load_warnings, unconfirmed_warning};
use placemat_core::board::{Access, ElementId, End, Warning};
use placemat_core::export::{Format, PNG_SCALE};

use crate::export_bin::{BOX, folder, names, rendered, run, stderr};

const NEWER: &str =
    "this board was written by a newer Placemat; parts of it may be missing from the image";

fn id(s: &str) -> ElementId {
    ElementId::new(s).unwrap()
}

fn seeds(n: usize) -> Vec<Warning> {
    (0..n)
        .map(|i| Warning::SeedClamped {
            id: id(&format!("e{i}")),
        })
        .collect()
}

#[test]
fn each_repair_has_its_sentence() {
    let dangling = |end, target| Warning::DanglingBinding {
        arrow: id("k"),
        end,
        target: id(target),
    };
    let warnings = [
        Warning::DuplicateId {
            original: id("a"),
            renamed: id("b"),
        },
        dangling(End::From, "x"),
        dangling(End::To, "y"),
        Warning::SeedClamped { id: id("s") },
        Warning::InvalidZ { id: id("z") },
    ];
    let want = [
        "repeated id a renamed to b",
        "arrow k: its start was bound to missing x and is now free",
        "arrow k: its end was bound to missing y and is now free",
        "the seed of s was out of range and was clamped",
        "malformed z key on z replaced; it paints last",
    ];
    assert_eq!(load_warnings(&warnings, Access::ReadWrite), want);
}

#[test]
fn a_newer_board_is_said_once_and_the_team_limit_never() {
    let read_only = Access::ReadOnly { found: 2 };
    let newer = |elements| [Warning::NewerData { elements }];
    assert_eq!(load_warnings(&newer(2), read_only), [NEWER]);
    assert_eq!(load_warnings(&newer(0), Access::ReadWrite), [NEWER]);
    assert_eq!(load_warnings(&[], read_only), [NEWER]);
    let clamped = "the seed of e0 was out of range and was clamped";
    assert_eq!(load_warnings(&seeds(1), read_only), [NEWER, clamped]);
    let big = [Warning::OverTeamLimit { bytes: 2 << 20 }];
    assert!(load_warnings(&big, Access::ReadWrite).is_empty());
    assert!(load_warnings(&[], Access::ReadWrite).is_empty());
}

#[test]
fn a_long_list_shows_five_and_counts_the_rest() {
    assert_eq!(load_warnings(&seeds(5), Access::ReadWrite).len(), 5);
    let six = load_warnings(&seeds(6), Access::ReadWrite);
    assert_eq!((six.len(), six[5].as_str()), (6, "and 1 more"));
    // The newer sentence is one of the five.
    let many = load_warnings(&seeds(40), Access::ReadOnly { found: 9 });
    assert_eq!(
        (many[0].as_str(), many[5].as_str(), many.len()),
        (NEWER, "and 36 more", 6)
    );
}

#[test]
fn missing_glyphs_and_an_unconfirmed_write_have_their_sentences() {
    assert_eq!(glyph_warning(0), None);
    let one = "1 character has no glyph in the bundled fonts; drawn as a box";
    assert_eq!(glyph_warning(1).as_deref(), Some(one));
    let many = "12 characters have no glyph in the bundled fonts; drawn as boxes";
    assert_eq!(glyph_warning(12).as_deref(), Some(many));
    let unconfirmed =
        r#"wrote "out.svg", but the disk did not confirm it; export again to be sure"#;
    assert_eq!(unconfirmed_warning(Path::new("out.svg")), unconfirmed);
}

/// A text holding one character neither bundled face draws.
const GLYPH: &str = r##"placemat-board version=1

text "t" {
    at 0 0
    seed 1
    content "a漢"
    font family=normal size=20 align=left
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a1"
}
"##;

#[test]
fn a_missing_glyph_warns_for_both_formats_and_exits_0() {
    for (flag, format) in [("svg", Format::Svg), ("png", Format::Png)] {
        let dir = folder(&[("g.board", GLYPH)]);
        let out = run(dir.path(), &["g.board", "-f", flag, "-o", "-"]);
        assert_eq!(out.status.code(), Some(0), "{flag}");
        let want = "placemat: 1 character has no glyph in the bundled fonts; drawn as a box\n";
        assert_eq!(stderr(&out), want, "{flag}");
        assert!(
            out.stdout == rendered(GLYPH, format, PNG_SCALE),
            "{flag}: the bytes differ"
        );
    }
}

/// A board of the core's fixtures, read from the sibling crate.
pub fn core_fixture(rel: &str) -> String {
    let boards =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../placemat-core/tests/fixtures/boards");
    std::fs::read_to_string(boards.join(rel)).unwrap()
}

#[test]
fn a_repaired_board_warns_line_by_line_and_exits_0() {
    let dir = folder(&[("r.board", core_fixture("repair/duplicate.board").as_str())]);
    let out = run(dir.path(), &["r.board"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        stderr(&out),
        "placemat: repeated id a1Xq renamed to 8nZl40fQKON\n\
         placemat: repeated id a1Xq renamed to 8nZlNMpj4Ju\n\
         placemat: arrow k4Ar: its end was bound to missing zz9 and is now free\n\
         placemat: the seed of 8nZl40fQKON was out of range and was clamped\n\
         placemat: malformed z key on 8nZlNMpj4Ju replaced; it paints last\n"
    );
    assert_eq!(names(dir.path()), ["r.board", "r.svg", "sub"]);
}

#[test]
fn a_newer_board_warns_once_and_a_clean_one_says_nothing() {
    let dir = folder(&[
        ("n.board", core_fixture("readonly/newer.board").as_str()),
        ("plan.board", BOX),
    ]);
    let out = run(dir.path(), &["n.board"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stderr(&out), format!("placemat: {NEWER}\n"));
    let out = run(dir.path(), &["plan.board", "-f", "png"]);
    assert!(out.stderr.is_empty(), "{}", stderr(&out));
}
