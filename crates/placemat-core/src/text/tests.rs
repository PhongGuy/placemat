//! The hidden set: every table edge, the kept contexts, flags, and the round trip; then the
//! words that mix lookalike scripts.

use super::{
    HIDDEN, Piece, UNIFIED_IDEOGRAPH, clean, common_letter_script, display, first_hidden_past,
    is_hidden, lookalike_scripts, lookalike_words, pieces, shown, tag,
};

const ENGLAND: &str = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";

fn ch(c: u32) -> char {
    char::from_u32(c).unwrap()
}

fn in_ranges(t: &[(u32, u32)], c: u32) -> bool {
    t.iter().any(|&(lo, hi)| (lo..=hi).contains(&c))
}

#[test]
fn the_tables_match_the_ucd_16_note() {
    assert_eq!(HIDDEN.len(), 19);
    assert_eq!(
        HIDDEN.iter().map(|&(lo, hi)| hi - lo + 1).sum::<u32>(),
        4237
    );
    assert_eq!(UNIFIED_IDEOGRAPH.len(), 17);
    for t in [&HIDDEN[..], &UNIFIED_IDEOGRAPH[..]] {
        assert!(t.iter().all(|&(lo, hi)| lo <= hi), "{t:x?}");
        assert!(
            t.windows(2).all(|w| w[0].1 + 1 < w[1].0),
            "ascending, disjoint, merged: {t:x?}"
        );
    }
}

#[test]
fn a_tag_is_uppercase_hex_of_at_least_four_digits() {
    assert_eq!(tag('\u{7}'), "<U+0007>");
    assert_eq!(tag('\u{202E}'), "<U+202E>");
    assert_eq!(tag('\u{E0FFF}'), "<U+E0FFF>");
}

#[test]
fn each_hidden_range_edge_tags_and_its_neighbours_do_not() {
    for &(lo, hi) in &HIDDEN {
        for c in [lo, hi] {
            assert_eq!(display(&ch(c).to_string()), tag(ch(c)), "{c:04X}");
        }
        for n in [lo.checked_sub(1), hi.checked_add(1)].into_iter().flatten() {
            let Some(c) = char::from_u32(n) else { continue };
            if in_ranges(&HIDDEN, n) {
                continue;
            }
            let shown = display(&c.to_string());
            assert!(!shown.contains("<U+"), "{n:04X} gave {shown}");
        }
    }
}

#[test]
fn is_hidden_answers_false_for_kept_and_context_kept_code_points() {
    for c in [
        '\u{202E}',
        '\u{2066}',
        '\u{200B}',
        '\u{180E}',
        '\u{E0001}',
        '\r',
        '\u{0}',
    ] {
        assert!(is_hidden(c), "{c:?}");
    }
    for c in [
        'a', '\n', '\t', '\u{200C}', '\u{200D}', '\u{200E}', '\u{200F}', '\u{061C}',
    ] {
        assert!(!is_hidden(c), "{c:?}");
    }
    for c in [
        '\u{FE0F}',
        '\u{034F}',
        '\u{180B}',
        '\u{E0067}',
        '\u{E007F}',
        '\u{E0100}',
    ] {
        assert!(!is_hidden(c), "context-kept {c:?}");
    }
}

#[test]
fn shaping_and_direction_marks_and_prepended_marks_pass_through() {
    for s in [
        "\u{645}\u{631}\u{62D}\u{628}\u{627}\u{200F} \u{628}\u{627}",
        "\u{645}\u{6CC}\u{200C}\u{62E}\u{648}\u{627}\u{647}\u{645}",
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
        "a\u{061C}b\u{200E}c",
        "\u{0600}\u{0661}",
        "\u{13430}",
    ] {
        assert_eq!(display(s), s, "{s:?}");
    }
}

#[test]
fn an_attached_selector_is_kept_only_after_a_shown_code_point() {
    assert_eq!(display("\u{2764}\u{FE0F}"), "\u{2764}\u{FE0F}");
    assert_eq!(
        display("\u{2764}\u{FE0F}\u{FE0F}"),
        "\u{2764}\u{FE0F}<U+FE0F>"
    );
    assert_eq!(display("\u{1820}\u{180B}"), "\u{1820}\u{180B}");
    assert_eq!(display("a\u{034F}b"), "a\u{034F}b");
    assert_eq!(display("\u{FE0F}x"), "<U+FE0F>x");
    assert_eq!(display("\u{202E}\u{FE0F}"), "<U+202E><U+FE0F>");
    assert_eq!(display("a\n\u{FE0F}"), "a\n<U+FE0F>");
    assert_eq!(display("a\t\u{FE0F}"), "a <U+FE0F>");
}

#[test]
fn an_ideographic_selector_is_kept_only_after_a_unified_ideograph() {
    for &(lo, hi) in &UNIFIED_IDEOGRAPH {
        for c in [lo, hi] {
            let s = format!("{}\u{E0100}", ch(c));
            assert_eq!(display(&s), s, "{c:04X}");
        }
        for n in [lo - 1, hi + 1] {
            if in_ranges(&UNIFIED_IDEOGRAPH, n) {
                continue;
            }
            let c = ch(n);
            assert_eq!(
                display(&format!("{c}\u{E0100}")),
                format!("{c}<U+E0100>"),
                "{n:04X}"
            );
        }
    }
    assert_eq!(display("\u{845B}\u{E0100}"), "\u{845B}\u{E0100}");
    assert_eq!(display("a\u{E0100}"), "a<U+E0100>");
    assert_eq!(
        display("\u{845B}\u{E0100}\u{E0101}"),
        "\u{845B}\u{E0100}<U+E0101>"
    );
}

#[test]
fn a_well_formed_subdivision_flag_is_kept() {
    assert_eq!(display(ENGLAND), ENGLAND);
    assert_eq!(display(&format!("go {ENGLAND}!")), format!("go {ENGLAND}!"));
    assert_eq!(display(&ENGLAND.repeat(2)), ENGLAND.repeat(2));
    let digits = "\u{1F3F4}\u{E0066}\u{E0072}\u{E0037}\u{E0035}\u{E007F}";
    assert_eq!(display(digits), digits);
    let seven = format!("\u{1F3F4}{}\u{E007F}", "\u{E0061}".repeat(7));
    assert_eq!(display(&seven), seven);
    assert_eq!(display("\u{1F3F4}"), "\u{1F3F4}");
}

#[test]
fn stray_or_malformed_tag_characters_are_tagged() {
    assert_eq!(display("a\u{E0067}b"), "a<U+E0067>b");
    assert_eq!(display("\u{E007F}"), "<U+E007F>");
    assert_eq!(
        display("\u{1F3F4}\u{E0047}\u{E0042}\u{E0045}\u{E007F}"),
        "\u{1F3F4}<U+E0047><U+E0042><U+E0045><U+E007F>"
    );
    let eight = format!("\u{1F3F4}{}\u{E007F}", "\u{E0061}".repeat(8));
    assert_eq!(
        display(&eight),
        format!("\u{1F3F4}{}<U+E007F>", "<U+E0061>".repeat(8))
    );
    assert_eq!(
        display("\u{1F3F4}\u{E0061}\u{E0062}\u{E007F}"),
        "\u{1F3F4}<U+E0061><U+E0062><U+E007F>"
    );
    assert_eq!(
        display("\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}"),
        "\u{1F3F4}<U+E0067><U+E0062><U+E0065>"
    );
}

#[test]
fn tab_is_a_space_newline_passes_and_other_controls_tag() {
    assert_eq!(display("a\tb"), "a b");
    assert_eq!(display("a\nb"), "a\nb");
    assert_eq!(display("a\rb"), "a<U+000D>b");
    assert_eq!(display("report\u{202E}txt.exe"), "report<U+202E>txt.exe");
    assert_eq!(
        display("\u{0}\u{7}\u{85}\u{2028}\u{FEFF}\u{E0FFF}"),
        "<U+0000><U+0007><U+0085><U+2028><U+FEFF><U+E0FFF>"
    );
}

#[test]
fn deprecated_and_blank_code_points_are_tagged_on_purpose() {
    for c in [
        '\u{AD}',
        '\u{115F}',
        '\u{1160}',
        '\u{3164}',
        '\u{FFA0}',
        '\u{17B4}',
        '\u{206A}',
        '\u{1BCA0}',
        '\u{1D173}',
        '\u{FFF9}',
        '\u{FFFB}',
    ] {
        assert_eq!(display(&c.to_string()), tag(c), "{c:?}");
    }
}

#[test]
fn pieces_reproduce_the_input_and_split_out_each_hidden_code_point() {
    let s = format!("a\t\u{202E}\u{202E}b{ENGLAND}\u{FE0F}\u{FE0F}\r");
    let got: Vec<Piece<'_>> = pieces(&s).collect();
    let text = format!("b{ENGLAND}\u{FE0F}");
    assert_eq!(
        got,
        [
            Piece::Text("a\t"),
            Piece::Hidden('\u{202E}'),
            Piece::Hidden('\u{202E}'),
            Piece::Text(&text),
            Piece::Hidden('\u{FE0F}'),
            Piece::Hidden('\r'),
        ]
    );
    let back: String = got
        .iter()
        .map(|p| match p {
            Piece::Text(t) => (*t).to_owned(),
            Piece::Hidden(c) => c.to_string(),
        })
        .collect();
    assert_eq!(back, s);
    assert_eq!(pieces("").count(), 0);
}

#[test]
fn shown_draws_a_tab_as_a_space_and_keeps_everything_else() {
    assert_eq!(shown('\t'), ' ');
    assert_eq!(shown('\n'), '\n');
    assert_eq!(shown('a'), 'a');
}

#[test]
fn first_hidden_past_finds_the_first_hidden_code_point_at_or_after_the_offset() {
    let s = "\u{202E}ab\u{200B}c\u{7}";
    assert_eq!(first_hidden_past(s, 0), Some('\u{202E}'));
    assert_eq!(first_hidden_past(s, 1), Some('\u{200B}'));
    assert_eq!(first_hidden_past(s, 3), Some('\u{200B}'));
    assert_eq!(first_hidden_past(s, 4), Some('\u{7}'));
    assert_eq!(first_hidden_past(s, 6), None);
    assert_eq!(first_hidden_past("", 0), None);
    assert_eq!(first_hidden_past("plain", 0), None);
}

#[test]
fn first_hidden_past_judges_a_selector_by_what_stands_before_the_offset() {
    // The heart's emoji selector is kept, even though the heart sits before the offset.
    assert_eq!(first_hidden_past("ab\u{2764}\u{FE0F}", 3), None);
    assert_eq!(
        first_hidden_past("ab\u{2764}\u{FE0F}\u{202E}", 3),
        Some('\u{202E}')
    );
    // A selector after a tab or after another selector is hidden.
    assert_eq!(first_hidden_past("ab\t\u{FE0F}", 3), Some('\u{FE0F}'));
    assert_eq!(
        first_hidden_past("\u{2764}\u{FE0F}\u{FE0F}", 2),
        Some('\u{FE0F}')
    );
}

/// The flagged words of `s`, as text.
fn flagged(s: &str) -> Vec<&str> {
    lookalike_words(s).map(|r| &s[r]).collect()
}

#[test]
fn a_word_mixing_latin_with_cyrillic_or_greek_is_flagged() {
    // Cyrillic U+0430 and Greek U+03BF stand for Latin a and o.
    let cases = [
        ("p\u{430}ypal", vec!["p\u{430}ypal"]),
        ("go to g\u{3BF}ogle.com now", vec!["g\u{3BF}ogle"]),
        (
            "\u{43F}\u{440}\u{438}\u{3B2}\u{3B5}\u{442}",
            vec!["\u{43F}\u{440}\u{438}\u{3B2}\u{3B5}\u{442}"],
        ),
        ("ok, p\u{430}y; \u{3BF}k!", vec!["p\u{430}y", "\u{3BF}k"]),
    ];
    for (s, want) in cases {
        assert_eq!(flagged(s), want, "{s:?}");
    }
}

#[test]
fn the_ranges_are_byte_ranges_of_whole_words() {
    let s = "see p\u{430}ypal and c\u{430}t";
    let ranges: Vec<_> = lookalike_words(s).collect();
    assert_eq!(ranges, [4..11, 16..20]);
}

#[test]
fn single_script_words_and_allowed_mixes_are_quiet() {
    for s in [
        "plain ascii, with punctuation!",
        "Hello \u{41F}\u{440}\u{438}\u{432}\u{435}\u{442}",
        "\u{6771}\u{4EAC}Tokyo",
        "\u{30E9}\u{30FC}\u{30E1}\u{30F3}",
        "\u{6642}\u{3005}",
        "\u{645}\u{631}\u{62D}\u{628}\u{627} abc",
        "\u{E6}\u{F8}\u{E5}",
        "cafe\u{301}",
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} family",
        "\u{2211}x\u{B2}",
        "\u{663}4",
        "",
    ] {
        assert_eq!(flagged(s), Vec::<&str>::new(), "{s:?}");
    }
}

#[test]
fn punctuation_ends_a_word_and_a_combining_mark_never_does() {
    // Each side of the hyphen is one script, so nothing mixes.
    assert!(flagged("abc-\u{430}\u{431}\u{432}").is_empty());
    // A combining acute on the Cyrillic letter stays inside the word.
    assert_eq!(flagged("p\u{430}\u{301}y"), ["p\u{430}\u{301}y"]);
}

#[test]
fn lookalike_scripts_names_the_mixed_scripts_in_reading_order() {
    assert!(lookalike_scripts("plain").is_empty());
    assert!(lookalike_scripts("Hello \u{41F}\u{440}\u{438}").is_empty());
    assert_eq!(lookalike_scripts("p\u{430}ypal"), ["Latin", "Cyrillic"]);
    assert_eq!(
        lookalike_scripts("\u{3BF}k p\u{430}y \u{3BF}\u{430}"),
        ["Greek", "Latin", "Cyrillic"]
    );
}

#[test]
fn the_letter_fast_path_agrees_with_the_script_tables() {
    use unicode_script::{ScriptExtension, UnicodeScript};
    let mut covered = 0;
    for c in (0xC0..=0x4FF).filter_map(char::from_u32) {
        if let Some(script) = common_letter_script(c) {
            assert_eq!(c.script_extension(), ScriptExtension::from(script), "{c:?}");
            covered += 1;
        }
    }
    assert!(covered > 500, "{covered}");
}

#[test]
fn clean_flattens_tags_and_cuts_at_the_bound() {
    assert_eq!(
        clean("one\ntwo\tthree\u{7}\u{85}", 240),
        "one two three<U+0007><U+0085>"
    );
    assert_eq!(clean("a\u{1b}[31m", 240), "a<U+001B>[31m");
    assert_eq!(clean("abcde", 5), "abcde");
    assert_eq!(clean("abcdef", 5), "abcd\u{2026}");
    // A tag stays whole or goes.
    assert_eq!(clean("ab\u{202E}", 10), "ab<U+202E>");
    assert_eq!(clean("ab\u{202E}c", 10), "ab\u{2026}");
    assert_eq!(clean("ab\u{202E}", 9), "ab\u{2026}");
    let long = clean(&"\u{e9}".repeat(241), 240);
    assert_eq!(long.chars().count(), 240);
    assert!(long.ends_with('\u{2026}'));
}

#[test]
fn a_blank_is_white_space_that_paints_nothing() {
    for c in [' ', '\t', '\u{A0}', '\u{2003}', '\u{3000}'] {
        assert!(super::is_blank(c), "{c:?}");
    }
    for c in ['a', '\u{1680}', '\u{200B}', '\u{301}'] {
        assert!(!super::is_blank(c), "{c:?}");
    }
}
