//! Where one display line breaks: every row but the first starts with text, and blanks hang.
#![allow(clippy::indexing_slicing, clippy::string_slice)]

use proptest::prelude::*;
use unicode_segmentation::UnicodeSegmentation as _;

use super::Breaks;
use crate::board::FontFamily::Hand;
use crate::font::BundledMeasure;
use crate::scene::{FixedAdvance, LabelLine, TextMeasure};
use crate::text::is_blank;

/// Ten units a char at size 20.
const TEN: FixedAdvance = FixedAdvance::new(0.5, 1.25);

/// `source` broken at `width`, its rows with all their blanks joined by '|'.
fn broken(source: &str, width: f64) -> String {
    let line = LabelLine::new(source);
    let mut from = 0;
    let rows = Breaks::new(&line, 20.0, Hand, &TEN).rows(width);
    let parts: Vec<&str> = rows
        .iter()
        .map(|&end| {
            let part = &line.text[from..end];
            from = end;
            part
        })
        .collect();
    parts.join("|")
}

#[test]
fn a_row_ends_at_the_last_opportunity_whose_text_fits() {
    let cases = [
        ("Payment gateway", 70.0, "Payment |gateway"),
        ("Payment gateway", 69.0, "Paymen|t |gatewa|y"),
        ("Validates the token", 90.0, "Validates |the token"),
        ("Validates the token", 80.0, "Validate|s the |token"),
        ("client-side", 70.0, "client-|side"),
        ("", 60.0, ""),
    ];
    for (source, width, want) in cases {
        assert_eq!(broken(source, width), want, "{source:?} at {width}");
    }
}

#[test]
fn blanks_belong_to_the_row_before_them_and_never_count() {
    let cases = [
        // Leading blanks stay on the first row.
        (" Authentication", 140.0, " Authentication"),
        (" Authentication", 130.0, " Authenticatio|n"),
        ("   indented label", 80.0, "   indented |label"),
        // A break is allowed between the space and the no-break space; the row takes both.
        ("Payment \u{A0}gateway", 70.0, "Payment \u{A0}|gateway"),
        ("a\u{A0}b", 20.0, "a\u{A0}|b"),
        ("日本\u{3000}語", 20.0, "日本\u{3000}|語"),
        ("a          b", 60.0, "a          |b"),
        ("ab   ", 20.0, "ab   "),
        ("     ", 20.0, "     "),
    ];
    for (source, width, want) in cases {
        assert_eq!(broken(source, width), want, "{source:?} at {width}");
    }
}

#[test]
fn a_cluster_and_a_tag_are_never_split() {
    let cases = [
        ("a\u{202E}b", 20.0, "a|<U+202E>|b"),
        // A family is three chars, 30 wide, and alone on its row though it does not fit.
        (
            "\u{1F468}\u{200D}\u{1F469}  x",
            20.0,
            "\u{1F468}\u{200D}\u{1F469}  |x",
        ),
        // A space with a mark on it paints, so it is text and may start a row.
        ("ab \u{301}cd", 20.0, "ab| \u{301}|cd"),
        // The ogham space has a glyph.
        ("a\u{1680}\u{1680}b", 20.0, "a\u{1680}|\u{1680}b"),
    ];
    for (source, width, want) in cases {
        assert_eq!(broken(source, width), want, "{source:?} at {width}");
    }
}

#[test]
fn what_a_stretch_shows_leaves_out_the_blanks_at_its_ends() {
    let b = Breaks::new(&LabelLine::new("  ab  cd "), 20.0, Hand, &TEN);
    assert_eq!(b.shown(0..9), 2..8);
    assert_eq!(b.shown(4..9), 6..8);
    assert_eq!((b.width(0..9), b.width(2..8)), (90.0, 60.0));
    assert!(b.shown(4..6).is_empty() && b.shown(8..9).is_empty());
}

#[test]
fn the_longest_piece_is_measured_without_its_blanks() {
    let longest = |s: &str| Breaks::new(&LabelLine::new(s), 20.0, Hand, &TEN).longest();
    assert_eq!(longest("Validates the token"), 90.0);
    assert_eq!(longest("ab    "), 20.0);
    assert_eq!((longest("    "), longest("")), (0.0, 0.0));
}

fn label() -> impl Strategy<Value = String> {
    let piece = prop::sample::select(vec![
        "a",
        "bc",
        "word ",
        "Wide",
        " ",
        "   ",
        "\t",
        "\u{A0}",
        "\u{3000}",
        "\u{1680}",
        " \u{301}",
        "e\u{301}",
        "\u{202E}",
        "-",
        "/",
        ".",
        "漢",
        "字",
        "\u{1F468}\u{200D}\u{1F469}",
        "\u{5D0}\u{5D1}",
    ]);
    prop::collection::vec(piece, 0..40).prop_map(|v| v.concat())
}

proptest! {
    #[test]
    fn every_row_shows_text_that_fits(source in label(), width in 10.0..200.0_f64) {
        let line = LabelLine::new(&source);
        let all_blank = line.text.chars().all(is_blank);
        for m in [&TEN as &dyn TextMeasure, &BundledMeasure] {
            let b = Breaks::new(&line, 20.0, Hand, m);
            let rows = b.rows(width);
            prop_assert_eq!(rows.last(), Some(&line.text.len()));
            if all_blank {
                prop_assert_eq!(rows.len(), 1);
                continue;
            }
            let mut from = 0;
            for end in rows {
                prop_assert!(line.hidden.iter().all(|t| end <= t.start || t.end <= end));
                let shown = b.shown(from..end);
                let text = &line.text[shown.clone()];
                prop_assert!(!text.is_empty(), "a row of blanks in {:?}", line.text);
                prop_assert!(from == 0 || shown.start == from, "a leading blank");
                let one = text.graphemes(true).count() == 1 || line.hidden.contains(&shown);
                let wide = f64::from(m.line_width(text, 20.0, Hand));
                prop_assert!(one || wide <= width + 0.01, "{:?} is {} wide", text, wide);
                from = end;
            }
        }
    }
}
