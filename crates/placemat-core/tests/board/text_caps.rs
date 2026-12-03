//! The text caps and the line-ending normalisation every text commit goes through.

use std::borrow::Cow;

use placemat_core::board::{Limit, TEXT_LINE_CHARS_MAX, TEXT_LINES_MAX, check_text};
use placemat_core::text::normalise_newlines;

#[test]
fn the_caps_equal_the_display_caps() {
    assert_eq!(TEXT_LINES_MAX, 16);
    assert_eq!(TEXT_LINE_CHARS_MAX, 256);
}

#[test]
fn sixteen_lines_of_256_characters_fit() {
    let full = vec!["日".repeat(TEXT_LINE_CHARS_MAX); TEXT_LINES_MAX].join("\n");
    assert_eq!(check_text(&full), Ok(()));
    assert_eq!(check_text(""), Ok(()));
}

#[test]
fn a_seventeenth_line_is_out_of_range() {
    // Sixteen breaks make seventeen stored lines, the last one empty.
    let text = "x\n".repeat(TEXT_LINES_MAX);
    assert_eq!(check_text(&text).unwrap_err().limit, Limit::Range);
}

#[test]
fn a_line_of_257_characters_is_out_of_range() {
    let text = format!("ok\n{}", "é".repeat(TEXT_LINE_CHARS_MAX + 1));
    assert_eq!(check_text(&text).unwrap_err().limit, Limit::Range);
}

#[test]
fn characters_are_counted_not_bytes() {
    assert_eq!(check_text(&"🎉".repeat(TEXT_LINE_CHARS_MAX)), Ok(()));
    assert_eq!(check_text(&"\u{202e}".repeat(TEXT_LINE_CHARS_MAX)), Ok(()));
}

#[test]
fn crlf_and_lone_cr_become_lf() {
    assert_eq!(normalise_newlines("a\r\nb\rc\nd"), "a\nb\nc\nd");
    // A lone CR, then CRLF, then LF: three breaks.
    assert_eq!(normalise_newlines("\r\r\n\n"), "\n\n\n");
}

#[test]
fn text_without_cr_is_borrowed() {
    assert!(matches!(
        normalise_newlines("日本\nx"),
        Cow::Borrowed("日本\nx")
    ));
}
