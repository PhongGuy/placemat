//! The bundled measure: hmtx advances in each family's face, a width by script for a char the
//! face lacks and none for a mark or a joiner, the line height, the baseline, and the glyph
//! outlines export draws.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use placemat_core::board::FontFamily;
use placemat_core::font::{
    BundledMeasure, GlyphOp, HAND_TTF, INTER_REGULAR, MISSING_ADVANCE_EM, advance_sum,
    missing_advance_em,
};
use placemat_core::scene::{LINE_HEIGHT_EM, TextMeasure, label_size};
use sha2::{Digest, Sha256};
use ttf_parser::Face;

#[path = "font/painted.rs"]
mod painted;

const FACES: [(FontFamily, &[u8]); 2] = [
    (FontFamily::Hand, HAND_TTF),
    (FontFamily::Normal, INTER_REGULAR),
];

fn hmtx(ttf: &[u8], c: char, size: f32) -> f32 {
    let f = Face::parse(ttf, 0).unwrap();
    let g = f.glyph_index(c).unwrap();
    f32::from(f.glyph_hor_advance(g).unwrap()) * size / f32::from(f.units_per_em())
}

fn coords(op: GlyphOp) -> Vec<f32> {
    match op {
        GlyphOp::Move(x, y) | GlyphOp::Line(x, y) => vec![x, y],
        GlyphOp::Quad(p) => p.to_vec(),
        GlyphOp::Cubic(p) => p.to_vec(),
        GlyphOp::Close | _ => vec![],
    }
}

#[test]
fn hand_measures_in_the_hand_face_and_normal_and_code_in_inter() {
    let m = BundledMeasure;
    assert_eq!(
        m.line_width("W", 20.0, FontFamily::Hand),
        hmtx(HAND_TTF, 'W', 20.0)
    );
    for family in [FontFamily::Normal, FontFamily::Code] {
        assert_eq!(
            m.line_width("W", 20.0, family),
            hmtx(INTER_REGULAR, 'W', 20.0)
        );
    }
    assert_ne!(
        hmtx(HAND_TTF, 'W', 20.0),
        hmtx(INTER_REGULAR, 'W', 20.0),
        "the faces differ"
    );
}

#[test]
fn a_line_is_the_sum_of_its_advances_in_order() {
    let m = BundledMeasure;
    let line = "Hello, world";
    let want = line.chars().fold(0.0_f32, |w, c| {
        w + m.advance(c, 18.0, FontFamily::Hand).unwrap()
    });
    assert_eq!(m.line_width(line, 18.0, FontFamily::Hand), want);
}

#[test]
fn a_char_the_face_lacks_counts_one_em() {
    assert_eq!(MISSING_ADVANCE_EM, 1.0);
    let m = BundledMeasure;
    for (family, _) in FACES {
        assert_eq!(m.advance('漢', 20.0, family), None);
        assert_eq!(m.glyph('漢', family), None);
        let a = m.advance('a', 20.0, family).unwrap();
        assert_eq!(m.line_width("a漢", 20.0, family), a + 20.0);
    }
    assert_eq!(advance_sum("ab", 10.0, |c| (c == 'a').then_some(3.0)), 13.0);
}

#[test]
fn coverage_reads_each_family_s_parsed_face() {
    let m = BundledMeasure;
    for (family, ttf) in FACES {
        // The family's own cmap, parsed afresh: a glyph other than `.notdef`.
        let own = Face::parse(ttf, 0).unwrap();
        for c in ['a', 'W', '\u{416}', '\u{3A9}', '\u{6F22}', '\0', '\u{202E}'] {
            let mapped = own.glyph_index(c).is_some_and(|g| g.0 != 0);
            assert_eq!(m.covers(c, family), mapped, "{family:?} {c:?}");
        }
    }
    assert!(m.covers('\u{416}', FontFamily::Hand), "Cyrillic Zhe");
    assert!(!m.covers('\u{3A9}', FontFamily::Hand), "Greek Omega");
    for family in [FontFamily::Normal, FontFamily::Code] {
        assert!(m.covers('\u{3A9}', family), "Inter has Greek Omega");
        assert!(!m.covers('\u{6F22}', family), "a CJK ideograph");
    }
}

#[test]
fn glyph_ids_come_from_each_family_s_face() {
    for (family, ttf) in FACES {
        let f = Face::parse(ttf, 0).unwrap();
        assert_eq!(
            BundledMeasure.glyph('a', family),
            Some(f.glyph_index('a').unwrap().0)
        );
        assert_eq!(BundledMeasure.units_per_em(family), f.units_per_em());
    }
}

#[test]
fn the_line_height_is_a_fixed_multiple_of_the_size() {
    assert_eq!(LINE_HEIGHT_EM, 1.25);
    for family in [FontFamily::Hand, FontFamily::Normal, FontFamily::Code] {
        assert_eq!(BundledMeasure.line_height(16.0, family), 20.0);
    }
}

#[test]
fn the_baseline_sits_where_gpui_centres_ascent_and_descent_in_the_line() {
    for (family, ttf) in FACES {
        let f = Face::parse(ttf, 0).unwrap();
        let em = |v: i16| f32::from(v) * 40.0 / f32::from(f.units_per_em());
        let (ascent, descent) = (em(f.ascender()), -em(f.descender()));
        let want = (LINE_HEIGHT_EM * 40.0 - ascent - descent) / 2.0 + ascent;
        let got = BundledMeasure.baseline(40.0, family);
        assert!((got - want).abs() < 1e-4, "{family:?}: {got} vs {want}");
    }
}

#[test]
fn an_outline_is_in_font_units_with_y_down_and_closes() {
    let f = Face::parse(INTER_REGULAR, 0).unwrap();
    let g = f.glyph_index('l').unwrap();
    let ops = BundledMeasure.outline(FontFamily::Normal, g.0).unwrap();
    let top = ops
        .iter()
        .flat_map(|op| coords(*op).into_iter().skip(1).step_by(2))
        .fold(f32::INFINITY, f32::min);
    assert_eq!(top, -f32::from(f.glyph_bounding_box(g).unwrap().y_max));
    assert!(matches!(ops.first(), Some(GlyphOp::Move(..))), "{ops:?}");
    assert!(matches!(ops.last(), Some(GlyphOp::Close)), "{ops:?}");
}

#[test]
fn ascii_outlines_sit_on_whole_or_half_font_units() {
    for (family, ttf) in FACES {
        let f = Face::parse(ttf, 0).unwrap();
        for c in '!'..='~' {
            let g = f.glyph_index(c).unwrap();
            for op in BundledMeasure.outline(family, g.0).unwrap_or_default() {
                for v in coords(op) {
                    assert_eq!((v * 2.0).fract(), 0.0, "{family:?} {c:?}: {v}");
                }
            }
        }
    }
}

#[test]
fn a_blank_glyph_has_no_outline() {
    let g = BundledMeasure.glyph(' ', FontFamily::Hand).unwrap();
    assert_eq!(BundledMeasure.outline(FontFamily::Hand, g), None);
}

#[test]
fn inter_regular_is_the_file_its_provenance_note_records() {
    let note = include_str!("../../../assets/fonts/inter/PROVENANCE.md");
    let recorded: Vec<&str> = note
        .lines()
        .filter_map(|l| l.strip_prefix("SHA-256: "))
        .map(str::trim)
        .collect();
    let hash = hex::encode(Sha256::digest(INTER_REGULAR));
    assert_eq!(recorded, [hash.as_str()]);
    assert_eq!(
        hash,
        "40d692fce188e4471e2b3cba937be967878f631ad3ebbbdcd587687c7ebe0c82"
    );
}

#[test]
fn a_char_that_draws_nothing_takes_no_width() {
    let m = BundledMeasure;
    for (family, _) in FACES {
        let bare = m.line_width("ab", 20.0, family);
        // Direction marks, joiners and an emoji selector.
        for c in [
            '\u{61C}', '\u{200C}', '\u{200D}', '\u{200E}', '\u{200F}', '\u{FE0F}',
        ] {
            if m.covers(c, family) {
                continue;
            }
            let line = format!("a{c}b");
            assert_eq!(m.line_width(&line, 20.0, family), bare, "{family:?} {c:?}");
        }
        // England's flag is one black flag and six tag characters.
        let flag = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
        assert_eq!(m.line_width(flag, 20.0, family), 20.0, "{family:?}");
    }
}

#[test]
fn a_combining_mark_stands_over_its_letter_and_a_spacing_one_beside_it() {
    // Hebrew qamats, Arabic fatha, Devanagari u and virama, Thai sara i and mai tho, an
    // enclosing circle.
    for c in [
        '\u{5B8}', '\u{64E}', '\u{941}', '\u{94D}', '\u{E34}', '\u{E49}', '\u{20DD}',
    ] {
        assert_eq!(missing_advance_em(c), 0.0, "{c:?}");
    }
    // Devanagari aa, Thai sara aa and sara am.
    for c in ['\u{93E}', '\u{E32}', '\u{E33}'] {
        assert!(missing_advance_em(c) > 0.0, "{c:?}");
    }
}

#[test]
fn a_hidden_char_keeps_the_width_of_its_tag() {
    let m = BundledMeasure;
    let hidden = ('\0'..=char::MAX).filter(|&c| placemat_core::text::is_hidden(c) && c != '\r');
    let mut seen = 0;
    for c in hidden {
        // A box label is set in the hand face at 20.
        let tag = m.line_width(&placemat_core::text::tag(c), 20.0, FontFamily::Hand);
        let (w, _) = label_size(&c.to_string(), &m);
        assert!(tag > 40.0 && w == tag, "{c:?} is {w} wide, its tag {tag}");
        seen += 1;
    }
    assert!(seen > 100, "{seen} hidden chars");
}

#[test]
fn a_line_in_a_script_the_hand_face_lacks_measures_near_its_painted_width() {
    let mut off = Vec::new();
    for (script, line, painted) in painted::PAINTED {
        let measured = BundledMeasure.line_width(line, 20.0, FontFamily::Hand);
        let gap = measured / painted - 1.0;
        if gap.abs() > painted::TOLERANCE {
            off.push(format!(
                "{script} {line:?}: measured {measured:.1}, painted {painted}, gap {:+.0}%",
                gap * 100.0
            ));
        }
    }
    assert!(off.is_empty(), "{}", off.join("\n"));
}

#[test]
fn a_char_in_no_row_of_the_table_counts_one_em() {
    // CJK, kana, a Hangul syllable, an emoji, an arrow, a private-use char, a fullwidth letter.
    for c in [
        '漢',
        'ラ',
        '한',
        '\u{1F600}',
        '\u{2192}',
        '\u{E000}',
        '\u{FF21}',
    ] {
        assert_eq!(missing_advance_em(c), MISSING_ADVANCE_EM, "{c:?}");
    }
}

#[test]
fn a_script_the_face_covers_measures_by_its_own_advances() {
    for (family, ttf) in FACES {
        for line in [
            "The quick brown fox, 0123456789",
            "\u{C6}r\u{F8}sk\u{F8}bing caf\u{E9} na\u{EF}ve",
            "Γειά σου κόσμε",
            "Привет, мир",
        ] {
            let want: f32 = line.chars().map(|c| hmtx(ttf, c, 20.0)).sum();
            assert_eq!(
                BundledMeasure.line_width(line, 20.0, family),
                want,
                "{line}"
            );
        }
    }
}
