//! The kit's own rule, and the width at which its rows are core's.
#![allow(clippy::indexing_slicing, clippy::string_slice)]

use proptest::prelude::*;
use unicode_segmentation::UnicodeSegmentation as _;

use super::super::breaks::Breaks;
use super::{editor_width, kit_range, kit_rows};
use crate::board::FontFamily::{self, Hand};
use crate::scene::{FixedAdvance, LabelLine, TextMeasure};

/// Ten units a char at size 20.
const TEN: FixedAdvance = FixedAdvance::new(0.5, 1.25);

fn lines(source: &str, m: &dyn TextMeasure) -> Vec<Breaks> {
    source
        .split('\n')
        .map(|l| Breaks::new(&LabelLine::new(l), 20.0, Hand, m))
        .collect()
}

fn rows(lines: &[Breaks], width: f64) -> Vec<Vec<usize>> {
    lines.iter().map(|l| l.rows(width)).collect()
}

#[test]
fn the_kit_counts_trailing_blanks_and_breaks_inside_a_run_of_them() {
    // Ends are bytes; the no-break space has two.
    let cases: [(&str, f64, &[usize]); 5] = [
        ("Payment gateway", 80.0, &[8, 15]),
        // The space does not fit after "Payment", so it gets a row.
        ("Payment gateway", 75.0, &[7, 8, 15]),
        (" Authentication", 140.0, &[1, 15]),
        ("Payment \u{A0}gateway", 85.0, &[8, 17]),
        ("", 60.0, &[0]),
    ];
    for (source, width, want) in cases {
        let line = &lines(source, &TEN)[0];
        assert_eq!(kit_rows(line, width), want, "{source:?} at {width}");
    }
}

#[test]
fn the_range_runs_from_the_widest_row_to_the_first_that_could_take_more() {
    let range = |source: &str, width: f64| {
        let lines = lines(source, &TEN);
        kit_range(&lines, &rows(&lines, width))
    };
    // "Payment " is the widest row, and the whole line would be 150.
    assert_eq!(range("Payment gateway", 70.0), 80.0..150.0);
    // Broken inside the word, the next piece is one letter.
    assert_eq!(range("Authentication", 64.0), 60.0..70.0);
    // Each row ends its source line.
    assert_eq!(range("ab\ncd", 60.0), 20.0..f64::INFINITY);
    // One cluster or tag to a row sets no lower bound.
    assert_eq!(range("a\u{202E}b", 20.0), 0.0..90.0);
}

#[test]
fn each_row_of_the_width_table() {
    let cases = [
        // The middle of 80..150, and of 0..90.
        ("Payment gateway", 70.0, 115.0, true),
        ("a\u{202E}b", 20.0, 45.0, true),
        // Nothing could take more: the widest row and one em.
        ("ab\ncd", 60.0, 40.0, true),
        (" Authentication", 140.0, 170.0, true),
        // Empty range, "Validates " against "the tokens": the kit's rows at 90 + 8 hold in 90..100.
        ("Validates the tokens", 90.0, 95.0, false),
        // Empty too, " Authen" against "ticatio": the kit's rows at 70, the space alone on the
        // first, hold in 70..80.
        (" Authentication", 64.0, 75.0, false),
        // The range is 90..100, but in it the kit breaks between the space and the no-break space,
        // so the check fails: its rows at 70 + 8 hold in 70..80.
        ("Payment \u{A0}gateway", 70.0, 75.0, false),
    ];
    for (source, wrap, width, matches) in cases {
        let lines = lines(source, &TEN);
        let got = editor_width(&lines, &rows(&lines, wrap), wrap);
        assert_eq!(
            (got.width, got.matches),
            (width, matches),
            "{source:?} at {wrap}"
        );
    }
}

/// Every char as wide as a number gets.
struct Huge;

impl TextMeasure for Huge {
    fn line_width(&self, line: &str, _: f32, _: FontFamily) -> f32 {
        if line.is_empty() { 0.0 } else { f32::MAX }
    }
    fn line_height(&self, _: f32, _: FontFamily) -> f32 {
        25.0
    }
}

#[test]
fn a_width_past_every_number_falls_back_to_the_wrap_width() {
    let lines = lines("  ", &Huge);
    let got = editor_width(&lines, &rows(&lines, 60.0), 60.0);
    assert_eq!((got.width, got.matches), (60.0, false));
}

/// The kit's rule read straight off the string, one row at a time, as a second opinion.
fn by_hand(line: &LabelLine, width: f64) -> Vec<usize> {
    let text = line.text.as_str();
    let whole = |i: &usize| !line.hidden.iter().any(|t| t.start < *i && *i < t.end);
    let clusters: Vec<usize> = text
        .grapheme_indices(true)
        .map(|(i, g)| i + g.len())
        .filter(whole)
        .collect();
    let words: Vec<usize> = unicode_linebreak::linebreaks(text)
        .map(|(i, _)| i)
        .filter(|i| clusters.contains(i))
        .collect();
    let (mut rows, mut from) = (Vec::new(), 0);
    while from < text.len() {
        let last = |ends: &[usize]| {
            ends.iter()
                .copied()
                .filter(|end| *end > from)
                .take_while(|end| f64::from(TEN.line_width(&text[from..*end], 20.0, Hand)) <= width)
                .last()
        };
        let first = clusters.iter().copied().find(|end| *end > from);
        from = last(&words).or_else(|| last(&clusters)).or(first).unwrap();
        rows.push(from);
    }
    if rows.is_empty() {
        rows.push(0);
    }
    rows
}

fn label() -> impl Strategy<Value = String> {
    let piece = prop::sample::select(vec![
        "a",
        "bc",
        "word ",
        "Wide",
        " ",
        "   ",
        " \u{A0}",
        "\u{3000}",
        "\u{1680}",
        " \u{301}",
        "e\u{301}",
        "\u{202E}",
        "-",
        "漢",
        "字",
        "\u{1F468}\u{200D}\u{1F469}",
        "\n",
    ]);
    prop::collection::vec(piece, 0..40).prop_map(|v| v.concat())
}

proptest! {
    #[test]
    fn a_width_said_to_match_gives_cores_rows_by_the_kits_rule(
        source in label(),
        wrap in 60.0..200.0_f64,
    ) {
        let lines = lines(&source, &TEN);
        let core = rows(&lines, wrap);
        let got = editor_width(&lines, &core, wrap);
        prop_assert!(got.width.is_finite());
        let at = f64::from(got.width);
        let kit: Vec<_> = source.split('\n').map(|l| by_hand(&LabelLine::new(l), at)).collect();
        prop_assert_eq!(got.matches, kit == core, "{:?} at {}", source, at);
    }
}
