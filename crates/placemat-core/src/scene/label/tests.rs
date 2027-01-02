//! Text blocks: the line and character caps, CRLF, and a measurer that misbehaves.

// A line's ranges are compared with literal ranges, and many lines have exactly one.
#![allow(clippy::single_range_in_vec_init)]

use super::{CHARS_MAX, LINES_MAX, layout};
use crate::board::{Align, FontFamily};
use crate::scene::{FixedAdvance, Label, LabelLine, TextMeasure};

const STUB: FixedAdvance = FixedAdvance::new(0.5, 1.25);

#[test]
fn the_block_is_the_widest_of_the_first_16_lines() {
    let text = (1..=20)
        .map(|n| "x".repeat(n))
        .collect::<Vec<_>>()
        .join("\n");
    let (lines, w, h) = layout(&text, 20.0, FontFamily::Hand, &STUB);
    assert_eq!(lines.len(), LINES_MAX);
    let last = format!("{}\u{2026}", "x".repeat(16));
    assert_eq!(lines.last().map(|l| l.text.as_str()), Some(last.as_str()));
    assert_eq!((w, h), (17.0 * 0.5 * 20.0, 16.0 * 1.25 * 20.0));
}

#[test]
fn long_lines_are_cut_at_256_characters_and_crlf_is_one_break() {
    let (lines, w, _) = layout(
        &format!("{}\r\nb", "é".repeat(300)),
        10.0,
        FontFamily::Hand,
        &STUB,
    );
    let counts: Vec<usize> = lines.iter().map(|l| l.text.chars().count()).collect();
    assert_eq!(counts, [CHARS_MAX + 1, 1]);
    let first = lines.first().map(|l| l.text.clone());
    assert_eq!(first, Some(format!("{}\u{2026}", "é".repeat(CHARS_MAX))));
    assert_eq!(w, 257.0 * 0.5 * 10.0);
}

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
fn a_hostile_measurer_gives_an_empty_block() {
    for v in [f32::NAN, f32::INFINITY, -1.0] {
        let (lines, w, h) = layout("abc\ndef", 20.0, FontFamily::Hand, &Hostile(v));
        assert_eq!((lines.len(), w, h), (2, 0.0, 0.0), "{v}");
    }
}

const ENGLAND: &str = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";

fn texts(lines: &[LabelLine]) -> Vec<&str> {
    lines.iter().map(|l| l.text.as_str()).collect()
}

#[test]
fn the_cap_counts_source_chars_and_expansion_follows() {
    let (lines, _, _) = layout(&"\u{202E}".repeat(300), 20.0, FontFamily::Hand, &STUB);
    let [line] = lines.as_slice() else {
        panic!("{lines:?}")
    };
    let want = format!("{}\u{2026}<U+202E>", "<U+202E>".repeat(CHARS_MAX));
    assert_eq!(line.text, want);
    assert_eq!(line.hidden.len(), CHARS_MAX + 1);
}

#[test]
fn the_hidden_ranges_slice_to_exactly_the_tags_and_the_block_measures_them() {
    let (lines, w, _) = layout("a\u{202E}b\u{200B}\r\n\u{7}", 10.0, FontFamily::Hand, &STUB);
    assert_eq!(texts(&lines), ["a<U+202E>b<U+200B>", "<U+0007>"]);
    let tags: Vec<Vec<&str>> = lines
        .iter()
        .map(|l| {
            l.hidden
                .iter()
                .map(|r| l.text.get(r.clone()).unwrap())
                .collect()
        })
        .collect();
    assert_eq!(tags, [vec!["<U+202E>", "<U+200B>"], vec!["<U+0007>"]]);
    assert_eq!(w, 18.0 * 0.5 * 10.0, "the block measures the display text");
}

#[test]
fn a_mid_line_cr_tags_a_trailing_one_breaks_and_a_tab_is_a_space() {
    let (lines, _, _) = layout("a\rb\r\nc\td", 10.0, FontFamily::Hand, &STUB);
    assert_eq!(texts(&lines), ["a<U+000D>b", "c d"]);
    assert_eq!(
        lines.iter().map(|l| l.hidden.len()).collect::<Vec<_>>(),
        [1, 0]
    );
}

#[test]
fn a_cap_inside_a_flag_tags_its_leftover_tag_characters() {
    let (lines, _, _) = layout(
        &format!("{}{ENGLAND}", "a".repeat(250)),
        10.0,
        FontFamily::Hand,
        &STUB,
    );
    // The cut cancel tag closes a whole flag in the source, so the tail adds no tag.
    let want = format!(
        "{}\u{1F3F4}<U+E0067><U+E0062><U+E0065><U+E006E><U+E0067>\u{2026}",
        "a".repeat(250)
    );
    assert_eq!(texts(&lines), [want.as_str()]);
}

#[test]
fn a_label_line_of_plain_text_has_no_hidden_ranges() {
    let line = LabelLine::new("plain");
    assert_eq!((line.text.as_str(), line.hidden.len()), ("plain", 0));
}

#[test]
fn no_line_of_free_text_continues_another() {
    let long = "word ".repeat(80);
    let text = format!("  one\n\n{long}");
    let (lines, ..) = layout(&text, 20.0, FontFamily::Hand, &STUB);
    assert_eq!(lines.len(), 3);
    assert!(lines.iter().all(|l| !l.continues), "{lines:?}");
}

#[test]
fn a_label_line_reads_as_the_display_text() {
    let s = "a\tb\u{202E}\tc";
    assert_eq!(LabelLine::new(s).text, crate::text::display(s));
}

/// The display text a hidden range covers, for each range of `line`.
fn tags(line: &LabelLine) -> Vec<&str> {
    line.hidden
        .iter()
        .map(|r| line.text.get(r.clone()).unwrap())
        .collect()
}

#[test]
fn a_cut_line_ends_in_an_ellipsis_and_a_whole_one_does_not() {
    let (lines, _, _) = layout(
        &format!("{}\n{}", "a".repeat(CHARS_MAX + 1), "b".repeat(CHARS_MAX)),
        10.0,
        FontFamily::Hand,
        &STUB,
    );
    let cut = format!("{}\u{2026}", "a".repeat(CHARS_MAX));
    let whole = "b".repeat(CHARS_MAX);
    assert_eq!(texts(&lines), [cut.as_str(), whole.as_str()]);
    assert!(lines.iter().all(|l| l.hidden.is_empty()));
}

#[test]
fn dropped_lines_put_an_ellipsis_on_the_last_kept_line() {
    let text = format!("{}z", "a\n".repeat(LINES_MAX));
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    assert_eq!(lines.len(), LINES_MAX);
    assert_eq!(
        texts(lines.get(LINES_MAX - 2..).unwrap()),
        ["a", "a\u{2026}"]
    );
}

#[test]
fn a_trailing_empty_line_adds_no_mark() {
    for text in [
        "a\n".repeat(LINES_MAX),
        "a\r\n".repeat(LINES_MAX),
        format!("{}\n\n", "a\n".repeat(LINES_MAX - 1) + "a"),
    ] {
        let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
        assert_eq!(lines.len(), LINES_MAX, "{text:?}");
        assert!(lines.iter().all(|l| l.text == "a"), "{text:?}");
    }
}

#[test]
fn a_hidden_char_past_the_cut_is_tagged_after_the_ellipsis() {
    let text = format!("{}bb\u{202E}c", "a".repeat(CHARS_MAX));
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    let [line] = lines.as_slice() else {
        panic!("{lines:?}")
    };
    assert_eq!(
        line.text,
        format!("{}\u{2026}<U+202E>", "a".repeat(CHARS_MAX))
    );
    assert_eq!(tags(line), ["<U+202E>"]);
}

#[test]
fn a_hidden_char_in_a_dropped_line_is_tagged_on_the_last_kept_line() {
    let text = format!("{}x\ny\u{200B}z", "a\n".repeat(LINES_MAX));
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    let last = lines.last().unwrap();
    assert_eq!(last.text, "a\u{2026}<U+200B>");
    assert_eq!(tags(last), ["<U+200B>"]);
    let above = lines.get(..LINES_MAX - 1).unwrap();
    assert!(above.iter().all(|l| l.hidden.is_empty()));
}

#[test]
fn only_the_first_hidden_char_past_the_cut_is_tagged() {
    // The last kept line's own tail comes before the dropped lines.
    let text = format!(
        "{}{}\u{2066}b\u{202E}\nc\u{200B}",
        "a\n".repeat(LINES_MAX - 1),
        "a".repeat(CHARS_MAX)
    );
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    let last = lines.last().unwrap();
    assert_eq!(
        last.text,
        format!("{}\u{2026}<U+2066>", "a".repeat(CHARS_MAX))
    );
    assert_eq!(tags(last), ["<U+2066>"]);
}

#[test]
fn an_emoji_selector_in_the_tail_is_not_tagged() {
    // The cut falls between the heart and its selector; read alone, the selector would tag.
    let text = format!("{}\u{2764}\u{FE0F}", "a".repeat(CHARS_MAX - 1));
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    let [line] = lines.as_slice() else {
        panic!("{lines:?}")
    };
    let want = format!("{}\u{2764}\u{2026}", "a".repeat(CHARS_MAX - 1));
    assert_eq!(line.text, want);
    assert!(line.hidden.is_empty());
}

/// Each laid-out line's lookalike ranges.
fn marks(text: &str) -> Vec<Vec<std::ops::Range<usize>>> {
    let (lines, _, _) = layout(text, 10.0, FontFamily::Hand, &STUB);
    lines.into_iter().map(|l| l.lookalike).collect()
}

#[test]
fn a_flagged_word_is_ranged_in_display_bytes() {
    assert_eq!(marks("p\u{430}ypal.com login"), [vec![0..7]]);
    assert_eq!(
        marks("see p\u{430}ypal and c\u{430}t"),
        [vec![4..11, 16..20]]
    );
}

#[test]
fn a_tag_before_the_word_shifts_its_range() {
    let (lines, _, _) = layout("x\u{202E}p\u{430}ypal", 10.0, FontFamily::Hand, &STUB);
    let line = lines.first().unwrap();
    assert_eq!(line.text, "x<U+202E>p\u{430}ypal");
    assert_eq!(line.lookalike, [9..16]);
    assert_eq!(line.text.get(9..16), Some("p\u{430}ypal"));
}

#[test]
fn a_stray_selector_inside_the_word_is_covered_with_its_tag() {
    // The first selector attaches to the p; the second is stray, tagged, and Inherited, so it
    // stays in the word.
    let (lines, _, _) = layout(
        "p\u{FE0F}\u{FE0F}\u{430}ypal",
        10.0,
        FontFamily::Hand,
        &STUB,
    );
    let line = lines.first().unwrap();
    assert_eq!(line.text, "p\u{FE0F}<U+FE0F>\u{430}ypal");
    assert_eq!(line.lookalike, [0..18]);
}

#[test]
fn a_word_opening_on_a_stray_selector_starts_at_its_tag() {
    // A selector cannot attach to a tab, so it is tagged, and being Inherited it opens the
    // word: the range starts where the tag does.
    let (lines, _, _) = layout("a\t\u{FE0F}p\u{430}ypal", 10.0, FontFamily::Hand, &STUB);
    let line = lines.first().unwrap();
    assert_eq!(line.text, "a <U+FE0F>p\u{430}ypal");
    assert_eq!(line.lookalike, [2..17]);
    assert_eq!(
        LabelLine::marked("\u{FE0F}p\u{430}ypal", &[0..10]).lookalike,
        [0..15]
    );
}

#[test]
fn a_word_closing_on_a_stray_selector_ends_at_its_tag() {
    // The first trailing selector attaches to the l; the second is stray, tagged, and still in
    // the word, so the range runs to the end of the tag: the whole display line.
    let s = "p\u{430}ypal\u{FE0F}\u{FE0F}";
    let (lines, _, _) = layout(s, 10.0, FontFamily::Hand, &STUB);
    let line = lines.first().unwrap();
    assert_eq!(line.text, "p\u{430}ypal\u{FE0F}<U+FE0F>");
    assert_eq!(line.lookalike, [0..18]);
    assert_eq!(LabelLine::marked(s, &[0..13]).lookalike, [0..18]);
}

#[test]
fn a_hidden_format_char_ends_the_word() {
    // U+200B is Common: "pаy" is judged alone and flagged, "pal" alone is Latin.
    let (lines, _, _) = layout("p\u{430}y\u{200B}pal", 10.0, FontFamily::Hand, &STUB);
    let line = lines.first().unwrap();
    assert_eq!(line.text, "p\u{430}y<U+200B>pal");
    assert_eq!(line.lookalike, [0..4]);
}

#[test]
fn tabs_line_breaks_and_carriage_returns_keep_the_offsets_right() {
    assert_eq!(marks("a\tp\u{430}ypal"), [vec![2..9]]);
    assert_eq!(
        marks("ok\r\np\u{430}ypal\r\nc\u{430}t"),
        [vec![], vec![0..7], vec![0..4]]
    );
    // A lone CR mid-line is a tag eight bytes long.
    assert_eq!(marks("a\rp\u{430}y"), [vec![9..13]]);
}

#[test]
fn allowed_mixes_and_ascii_get_no_ranges() {
    for text in [
        "plain ascii",
        "abc\u{6F22}\u{5B57}",
        "Hello \u{41F}\u{440}\u{438}",
    ] {
        assert_eq!(marks(text), [vec![]], "{text:?}");
    }
}

#[test]
fn marked_maps_source_ranges_and_new_marks_nothing() {
    let s = "x\u{202E}p\u{430}ypal";
    assert_eq!(LabelLine::marked(s, &[4..11]).lookalike, [9..16]);
    assert_eq!(LabelLine::new(s), LabelLine::marked(s, &[]));
    assert!(LabelLine::new("p\u{430}ypal").lookalike.is_empty());
}

#[test]
fn a_flagged_word_past_the_cut_underlines_the_cut_mark_only() {
    let text = format!("{} p\u{430}ypal", "a".repeat(CHARS_MAX));
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    let line = lines.first().unwrap();
    assert_eq!(line.text, format!("{}\u{2026}", "a".repeat(CHARS_MAX)));
    assert_eq!(line.lookalike, [CHARS_MAX..CHARS_MAX + 3]);
}

#[test]
fn a_flagged_word_on_a_dropped_line_underlines_the_last_kept_lines_mark() {
    let text = format!("{}p\u{430}ypal", "a\n".repeat(LINES_MAX));
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    let last = lines.last().unwrap();
    assert_eq!(last.text, "a\u{2026}");
    assert_eq!(last.lookalike, [1..4]);
    let above = lines.get(..LINES_MAX - 1).unwrap();
    assert!(above.iter().all(|l| l.lookalike.is_empty()));
}

#[test]
fn a_word_straddling_the_cap_covers_its_shown_part_and_the_mark() {
    // 250 a's, a space, then "pаypa" fills the cap and the final l is cut.
    let text = format!("{} p\u{430}ypal", "a".repeat(250));
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    let line = lines.first().unwrap();
    assert_eq!(
        line.text,
        format!("{} p\u{430}ypa\u{2026}", "a".repeat(250))
    );
    assert_eq!(line.lookalike, [251..260]);
}

#[test]
fn a_word_running_through_the_cap_covers_its_shown_part_and_the_mark() {
    // No break before the Cyrillic letter, so the whole line is one mixed word.
    let text = format!("{}p\u{430}ypal", "a".repeat(CHARS_MAX));
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    assert_eq!(lines.first().unwrap().lookalike, [0..CHARS_MAX + 3]);
}

#[test]
fn the_tag_after_the_cut_mark_is_not_underlined() {
    let text = format!("{}\u{202E} p\u{430}y", "a".repeat(CHARS_MAX));
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    let line = lines.first().unwrap();
    assert_eq!(
        line.text,
        format!("{}\u{2026}<U+202E>", "a".repeat(CHARS_MAX))
    );
    assert_eq!(line.lookalike, [CHARS_MAX..CHARS_MAX + 3]);
    assert_eq!(tags(line), ["<U+202E>"]);
}

#[test]
fn a_cut_with_no_flagged_word_in_it_leaves_the_mark_bare() {
    let (lines, _, _) = layout(&"a".repeat(300), 10.0, FontFamily::Hand, &STUB);
    assert!(lines.first().unwrap().lookalike.is_empty());
    let text = format!("p\u{430}y {}", "a".repeat(300));
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    assert_eq!(lines.first().unwrap().lookalike, [0..4]);
}

#[test]
fn a_cut_line_above_the_last_takes_no_mark_for_a_word_on_a_later_line() {
    let text = format!("{}\np\u{430}y", "a".repeat(300));
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    assert!(lines.first().unwrap().lookalike.is_empty());
    assert_eq!(lines.get(1).unwrap().lookalike, [0..4]);
}

#[test]
fn a_flagged_word_ending_at_the_cap_stops_before_a_plain_tails_mark() {
    // The flagged word ends on the last shown char; only " plain" is cut.
    let text = format!("{} p\u{430}ypa plain", "a".repeat(250));
    let (lines, _, _) = layout(&text, 10.0, FontFamily::Hand, &STUB);
    let line = lines.first().unwrap();
    assert!(line.text.ends_with("ypa\u{2026}"));
    assert_eq!(line.lookalike, [251..257]);
}

/// `text` laid out as a label.
fn label(text: &str) -> Label {
    let (lines, w, _) = layout(text, 10.0, FontFamily::Hand, &STUB);
    Label::new(lines, 10.0, FontFamily::Hand, (0.0, 0.0), w, Align::Left)
}

#[test]
fn a_label_counts_the_chars_under_its_marks() {
    assert_eq!(label("plain").marks(), 0);
    assert_eq!(label("p\u{430}ypal.com login").marks(), 6);
    assert_eq!(label("p\u{430}y\nc\u{430}t").marks(), 6);
    // p, its selector, the eight chars of the stray selector's tag, then "аypal".
    assert_eq!(label("p\u{FE0F}\u{FE0F}\u{430}ypal").marks(), 15);
    let cut = format!("{} p\u{430}ypal", "a".repeat(CHARS_MAX));
    assert_eq!(label(&cut).marks(), 1, "the cut mark alone");
}

#[test]
fn a_labels_overhang_is_bounded_and_takes_nothing_from_what_has_no_width() {
    // At size 10, so 2 em is 20 units.
    for (name, c, overhang) in [
        ("Hebrew", "\u{5E9}", 20.0),
        ("CJK", "\u{6F22}", 20.0),
        ("marks", "\u{5B8}", 0.0),
        ("joiners", "\u{200D}", 0.0),
        ("covered", "x", 0.0),
    ] {
        assert_eq!(label(&c.repeat(CHARS_MAX)).overhang, overhang, "{name}");
    }
    // A short line keeps what its own chars may add: an emoji a quarter em past its 1 em.
    assert_eq!(label("\u{1F600}").overhang, 2.5);
}

#[test]
fn a_part_keeps_the_ranges_on_the_same_characters() {
    // "ne tw" is flagged and the override becomes a tag: "one two<U+202E>x".
    let line = LabelLine::marked("one two\u{202E}x", &[1..6]);
    let first = line.part(0..3);
    assert_eq!(first.text, "one");
    assert_eq!((first.lookalike, first.hidden), (vec![1..3], vec![]));
    let second = line.part(4..16);
    assert_eq!(second.text, "two<U+202E>x");
    assert_eq!((second.lookalike, second.hidden), (vec![0..2], vec![3..11]));
    assert_eq!(line.part(0..16), line);
    assert_eq!(line.part(3..3), LabelLine::new(""));
}

#[test]
fn a_part_of_a_line_full_of_tags_keeps_only_its_own() {
    // Each soft hyphen shows as a tag of 8 bytes, and every one is flagged.
    let source = "\u{AD}".repeat(CHARS_MAX);
    let flagged: Vec<_> = (0..CHARS_MAX).map(|i| i * 2..i * 2 + 2).collect();
    let line = LabelLine::marked(&source, &flagged);
    assert_eq!(line.hidden.len(), CHARS_MAX);
    for i in 0..CHARS_MAX - 1 {
        let whole = line.part(i * 8..i * 8 + 16);
        assert_eq!(whole.text, "<U+00AD><U+00AD>");
        assert_eq!(
            (whole.hidden, whole.lookalike),
            (vec![0..8, 8..16], vec![0..8, 8..16])
        );
        let cut = line.part(i * 8 + 3..i * 8 + 10);
        assert_eq!(
            (cut.hidden, cut.lookalike),
            (vec![0..5, 5..7], vec![0..5, 5..7])
        );
    }
}
