//! When a label breaks inside its shape, how wide, and into how many rows.
#![allow(clippy::indexing_slicing, clippy::string_slice)]

use super::{fits, in_shape, wrap_width};
use crate::board::FontFamily;
use crate::scene::rough::Shape::{self, Diamond, Ellipse, Rect};
use crate::scene::{FixedAdvance, TextMeasure};

/// Ten units a char at size 20, lines 25 high.
const TEN: FixedAdvance = FixedAdvance::new(0.5, 1.25);

/// The drawn lines, their block, and whether they were broken.
fn laid(text: &str, shape: Shape, size: (f64, f64)) -> (Vec<String>, (f32, f32), bool) {
    let l = in_shape(text, shape, size, &TEN);
    let lines = l.lines.into_iter().map(|l| l.text).collect();
    (lines, (l.width, l.height), l.wrap.is_some())
}

#[test]
fn a_label_fits_when_its_block_lies_inside_the_outline() {
    let size = (100.0, 50.0);
    for (shape, inside, outside) in [
        (Rect, (100.0, 50.0), (100.5, 25.0)),
        (Rect, (10.0, 50.0), (10.0, 50.5)),
        (Ellipse, (86.0, 25.0), (87.0, 25.0)),
        (Diamond, (50.0, 25.0), (50.5, 25.0)),
    ] {
        assert!(fits(shape, size, inside), "{shape:?} {inside:?}");
        assert!(!fits(shape, size, outside), "{shape:?} {outside:?}");
    }
}

#[test]
fn the_wrap_width_is_the_chord_less_the_pad_or_the_longest_piece() {
    let near = |shape, size, rows, longest, want: f64| {
        let got = wrap_width(shape, size, rows, longest);
        assert!(
            (got - want).abs() < 0.01,
            "{shape:?} {size:?} {rows} rows: {got}"
        );
    };
    let size = (200.0, 100.0);
    near(Rect, size, 1, 50.0, 190.0);
    near(Rect, size, 9, 195.0, 195.0);
    // No more than the chord, and never under 60.
    near(Rect, size, 1, 300.0, 200.0);
    near(Rect, (50.0, 100.0), 1, 20.0, 60.0);
    near(Ellipse, size, 2, 50.0, 163.2);
    near(Ellipse, size, 4, 50.0, 131.42);
    near(Ellipse, size, 40, 50.0, 131.42);
    near(Diamond, size, 1, 50.0, 140.0);
    near(Diamond, size, 3, 50.0, 90.0);
    near(Diamond, size, 3, 95.0, 95.0);
    // A piece past the chord may be as wide as the shape, and past that it is broken.
    near(Diamond, size, 3, 150.0, 150.0);
    near(Diamond, size, 3, 200.0, 200.0);
    near(Diamond, size, 3, 201.0, 100.0);
    near(Ellipse, size, 4, 180.0, 180.0);
    near(Ellipse, size, 4, 201.0, 141.42);
}

#[test]
fn a_label_inside_its_outline_keeps_its_lines_and_their_blanks() {
    let got = laid("  ab \n   ", Rect, (50.0, 50.0));
    assert_eq!(
        got,
        (vec!["  ab ".into(), "   ".into()], (50.0, 50.0), false)
    );
}

#[test]
fn a_label_past_its_outline_breaks_into_what_each_row_shows() {
    /// A label, its shape and size, the rows it breaks into and their block.
    type Case = (
        &'static str,
        Shape,
        (f64, f64),
        &'static [&'static str],
        (f32, f32),
    );
    let cases: [Case; 6] = [
        (
            "Payment gateway",
            Rect,
            (100.0, 100.0),
            &["Payment", "gateway"],
            (70.0, 50.0),
        ),
        // Two rows wrap at 163, where they are still two.
        (
            "Validates the tokens",
            Ellipse,
            (200.0, 100.0),
            &["Validates the", "tokens"],
            (130.0, 50.0),
        ),
        // One row allows 110 and gives two; two would allow 70, but "Validates" needs 90.
        (
            "Validates the token",
            Diamond,
            (160.0, 100.0),
            &["Validates", "the token"],
            (90.0, 50.0),
        ),
        // A source line of only blanks is one empty row.
        (
            "one two three\n   \nx",
            Rect,
            (100.0, 200.0),
            &["one two", "three", "", "x"],
            (70.0, 100.0),
        ),
        // Too tall, not too wide: rows equal the source lines, but the shape's rule laid them out.
        ("ab", Rect, (100.0, 20.0), &["ab"], (20.0, 25.0)),
        // Never narrower than 60, so it runs over the sides.
        (
            "abcdefgh",
            Diamond,
            (10.0, 10.0),
            &["abcdef", "gh"],
            (60.0, 50.0),
        ),
    ];
    for (text, shape, size, rows, block) in cases {
        let rows: Vec<String> = rows.iter().map(|r| (*r).to_owned()).collect();
        assert_eq!(laid(text, shape, size), (rows, block, true), "{text:?}");
    }
}

#[test]
fn only_a_row_after_the_first_of_its_source_line_continues_it() {
    let box_100 = |text: &str| {
        let lines = in_shape(text, Rect, (100.0, 200.0), &TEN).lines;
        lines
            .into_iter()
            .map(|l| (l.text, l.continues))
            .collect::<Vec<_>>()
    };
    let row = |text: &str, continues| (text.to_owned(), continues);
    // A label that fits keeps its source lines.
    assert_eq!(box_100("ab\ncd"), [row("ab", false), row("cd", false)]);
    // Each source line starts anew, an empty one between two others too.
    assert_eq!(
        box_100("Payment gateway\n\nOrder service"),
        [
            row("Payment", false),
            row("gateway", true),
            row("", false),
            row("Order", false),
            row("service", true),
        ]
    );
    // A first row that dropped its leading blanks is still the first.
    assert_eq!(
        box_100("   Payment gateway"),
        [row("Payment", false), row("gateway", true)]
    );
    // A line cut at its cap ends in a row that continues it.
    let cut = box_100(&"abcdefg ".repeat(40));
    assert!(cut.last().unwrap().0.ends_with('\u{2026}'), "{cut:?}");
    let firsts = cut.iter().filter(|(_, continues)| !continues).count();
    assert_eq!((firsts, cut[0].1), (1, false));
}

#[test]
fn a_flat_box_never_breaks_its_label() {
    for size in [(0.0, 100.0), (100.0, 0.0), (0.0, 0.0)] {
        let got = laid("Payment gateway", Rect, size);
        assert_eq!(got, (vec!["Payment gateway".into()], (150.0, 25.0), false));
    }
}

#[test]
fn a_long_label_in_a_diamond_of_any_height_ends_with_every_word_whole() {
    // Each row more narrows the chord, so a paragraph can take several passes.
    let text = "word ".repeat(51);
    for height in (100..12_000).step_by(100) {
        let size = (400.0, f64::from(height));
        let (rows, _, broken) = laid(&text, Diamond, size);
        assert!(broken, "2,550 units never fit in 400");
        let words = rows.iter().map(|r| r.split(' ').count()).sum::<usize>();
        assert_eq!(words, 51, "at {height}");
        assert!(rows.iter().all(|r| r.len() <= 39), "at {height}: {rows:?}");
    }
}

#[test]
fn a_label_still_gaining_rows_after_16_passes_takes_the_least_chord() {
    // At 16 to 31 rows the width is 834.2 down to 683.45, 10.05 a row. Each line of two words is
    // one char shorter than the line before, so every pass breaks one line more.
    let chars = std::iter::once(85).chain((69..=83).rev());
    let lines: Vec<String> = chars
        .map(|n| format!("{} {}", "a".repeat(40), "b".repeat(n - 41)))
        .collect();
    let l = in_shape(&lines.join("\n"), Diamond, (1005.0, 2500.0), &TEN);
    let wrap = l.wrap.unwrap();
    assert!(wrap.rows.iter().all(|r| r.len() == 2), "{:?}", wrap.rows);
    // A 17th pass would hold at 32 rows, 673.4 wide. Half the diamond less the pad is narrower.
    assert!((wrap.width - 492.5).abs() < 0.01, "{}", wrap.width);
}

/// Answers every question with one number.
struct Hostile(f32);

impl TextMeasure for Hostile {
    fn line_width(&self, _: &str, _: f32, _: FontFamily) -> f32 {
        self.0
    }
    fn line_height(&self, _: f32, _: FontFamily) -> f32 {
        self.0
    }
}

#[test]
fn a_hostile_measurer_cannot_make_it_loop() {
    for v in [f32::NAN, f32::INFINITY, -1.0] {
        let l = in_shape("ab cd", Rect, (100.0, 100.0), &Hostile(v));
        assert_eq!((l.lines.len(), l.width, l.height), (1, 0.0, 0.0), "{v}");
    }
    let l = in_shape("ab cd", Rect, (100.0, 100.0), &Hostile(f32::MAX));
    let texts: Vec<&str> = l.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["a", "b", "c", "d"], "one cluster to a row");
}
