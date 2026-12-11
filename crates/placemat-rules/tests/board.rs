//! The gating rules and the header rule: size, text, the frozen header and its version.

use placemat_rules::{MAX_BOARD_BYTES, RULE_SET};
use potluck_kind::{Blob, Change, Code, Role};

use crate::common::{PATH, assert_passes, verdicts};

const HEADER: (Code, &str, Option<String>) = (Code::FormatUnsupported, "board_header", None);

fn version(digits: &str) -> (Code, &'static str, Option<String>) {
    (
        Code::FormatUnsupported,
        "board_version",
        Some(digits.to_owned()),
    )
}

fn not_text(at: usize) -> (Code, &'static str, Option<String>) {
    (Code::SecretValue, "board_not_text", Some(at.to_string()))
}

#[test]
fn a_plain_board_passes() {
    for text in [
        "placemat-board version=1\n",
        "placemat-board version=1",
        "placemat-board version=1 shiny=#true\n\nrect \"a\" {\n    at 0 0\n}\n",
        "placemat-board version=001\n",
        "placemat-board version=000000001;",
        "\u{feff}placemat-board version=1\n",
        "\u{feff}placemat-board version=000000001\n",
    ] {
        assert_passes(text.as_bytes());
    }
}

#[test]
fn every_terminator_and_the_end_of_input_end_the_header() {
    for t in ["", " ", "\t", "\r", "\n", ";"] {
        assert_passes(format!("placemat-board version=1{t}").as_bytes());
        assert_eq!(
            verdicts(format!("placemat-board version=2{t}").as_bytes()),
            [version("2")],
            "terminator {t:?}"
        );
    }
}

#[test]
fn a_header_the_rule_does_not_match_is_board_header() {
    for text in [
        "",
        "\n",
        "\u{feff}",
        " placemat-board version=1\n",
        "\nplacemat-board version=1\n",
        "// c\nplacemat-board version=1\n",
        "placemat-board /* c */ version=1\n",
        "placemat-board  version=1\n",
        "placemat-board version = 1\n",
        "placemat-board shiny=#true version=1\n",
        "placemat-board version=+1\n",
        "placemat-board version=1x\n",
        "placemat-board version=1.0\n",
        "placemat-board version=\n",
        "placemat-board version=",
        "placemat-board version=1234567890\n",
        "Placemat-board version=1\n",
        "placemat-workspace version=1\n",
    ] {
        assert_eq!(verdicts(text.as_bytes()), [HEADER], "{text:?}");
    }
}

#[test]
fn a_version_this_rule_set_does_not_list_is_board_version_with_its_digits() {
    for digits in ["0", "2", "02", "000000002", "999999999"] {
        let text = format!("placemat-board version={digits}\n");
        assert_eq!(verdicts(text.as_bytes()), [version(digits)], "{text}");
    }
}

#[test]
fn bytes_that_are_not_utf8_are_board_not_text_at_the_first_bad_byte() {
    assert_eq!(verdicts(b"\xff"), [not_text(0)]);
    assert_eq!(verdicts(b"\xff;base64,"), [not_text(0)], "ends the check");
    assert_eq!(verdicts(b"placemat-board version=1\n\xff"), [not_text(25)]);
    assert_eq!(
        verdicts(b"placemat-board version=1\nlabel \"\xc3\""),
        [not_text(32)]
    );
    assert_eq!(
        verdicts(b"placemat-board version=1\n\x00\xff"),
        [not_text(25)],
        "a banned code point before the bad byte comes first"
    );
}

#[test]
fn a_banned_code_point_is_board_not_text_and_its_neighbours_pass() {
    for ch in [
        '\u{0}', '\u{8}', '\u{e}', '\u{1f}', '\u{7f}', '\u{200e}', '\u{200f}', '\u{202a}',
        '\u{202e}', '\u{2066}', '\u{2069}', '\u{feff}',
    ] {
        let text = format!("placemat-board version=1\nx \"{ch}\"\n");
        assert_eq!(verdicts(text.as_bytes()), [not_text(28)], "{ch:?}");
    }
    for ch in [
        '\t', '\n', '\u{b}', '\u{c}', '\r', ' ', '\u{85}', '\u{200d}', '\u{2028}', '\u{2029}',
        '\u{2065}', '\u{206a}', '\u{202f}', 'é', '🎉',
    ] {
        assert_passes(format!("placemat-board version=1\nx \"{ch}\"\n").as_bytes());
    }
}

#[test]
fn only_a_leading_bom_is_skipped_and_offsets_count_it() {
    assert_eq!(
        verdicts("\u{feff}placemat-board version=1\n\u{0}".as_bytes()),
        [not_text(28)]
    );
    assert_eq!(
        verdicts("\u{feff}\u{feff}placemat-board version=1\n".as_bytes()),
        [not_text(3)]
    );
}

#[test]
fn a_board_over_the_cap_is_board_too_large_and_nothing_else() {
    let mut big = b"placemat-board version=1\n".to_vec();
    big.resize(MAX_BOARD_BYTES + 1, b'\xff');
    assert_eq!(
        verdicts(&big),
        [(
            Code::SecretValue,
            "board_too_large",
            Some((MAX_BOARD_BYTES + 1).to_string())
        )]
    );
    let mut at_cap = b"placemat-board version=1\n".to_vec();
    at_cap.resize(MAX_BOARD_BYTES, b'\n');
    assert_passes(&at_cap);
}

#[test]
fn a_too_large_new_side_is_refused_without_a_detail() {
    let found = RULE_SET.check(&Change::history(PATH, Blob::TooLarge, Role::Write));
    assert_eq!(found.len(), 1);
    assert_eq!(
        (
            found[0].code(),
            found[0].rule(),
            found[0].detail(),
            found[0].path()
        ),
        (Code::SecretValue, "board_too_large", None, PATH)
    );
}

#[test]
fn a_deleted_board_passes() {
    let old = Blob::Bytes(b"\xff");
    assert!(
        RULE_SET
            .check(&Change::tip(PATH, Some(old), None, Role::Write))
            .is_empty()
    );
}

#[test]
fn only_the_new_side_is_judged() {
    let bad = Blob::Bytes(b"\xff");
    let good = Blob::Bytes(b"placemat-board version=1\n");
    assert!(
        RULE_SET
            .check(&Change::tip(PATH, Some(bad), Some(good), Role::Read))
            .is_empty()
    );
    assert_eq!(
        RULE_SET
            .check(&Change::tip(PATH, Some(good), Some(bad), Role::Admin))
            .len(),
        1
    );
}

#[test]
fn an_upper_case_board_path_is_judged_too() {
    let found = RULE_SET.check(&Change::history("X.BOARD", Blob::Bytes(b""), Role::Write));
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].rule(), found[0].path()),
        ("board_header", "X.BOARD")
    );
}
