//! Labels as glyph outlines: defs and uses, the measure's advances and baseline, alignment,
//! missing chars, hidden-character tags, and text that never reaches the file.

use placemat_core::board::{
    Align, Board, Boxed, Element, ElementId, FontFamily, Kind, Point, Seed, Size, Text, ZKey,
};
use placemat_core::export::{self, Options};
use placemat_core::font::BundledMeasure;
use placemat_core::scene::TextMeasure;

use crate::util::{clean, parses, svg_of};

const M: BundledMeasure = BundledMeasure;

fn text(content: &str, family: FontFamily, align: Align) -> Board {
    sized(content, family, align, 200)
}

fn sized(content: &str, family: FontFamily, align: Align, size: u16) -> Board {
    let mut t = Text::new(Point::new(0, 0), content.into());
    (t.font.family, t.font.align, t.font.size) = (family, align, size);
    let mut b = Board::new();
    b.insert(Element::new(
        ElementId::new("t").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Text(t),
    ))
    .unwrap();
    b
}

/// Each `<use>` as (href, x, y, scale).
fn uses(svg: &str) -> Vec<(String, f64, f64, String)> {
    svg.lines()
        .filter(|l| l.starts_with("<use "))
        .map(|l| {
            let href = l
                .split("href=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .to_owned();
            let t = l
                .split("translate(")
                .nth(1)
                .unwrap()
                .split(')')
                .next()
                .unwrap();
            let (x, y) = t.split_once(' ').unwrap();
            let s = l
                .split("scale(")
                .nth(1)
                .unwrap()
                .split(')')
                .next()
                .unwrap()
                .to_owned();
            (href, x.parse().unwrap(), y.parse().unwrap(), s)
        })
        .collect()
}

fn close(a: f64, b: f32) -> bool {
    (a - f64::from(b)).abs() <= 0.0051
}

#[test]
fn each_distinct_glyph_is_drawn_once_and_used_per_char() {
    let svg = svg_of(&text("abca", FontFamily::Hand, Align::Left));
    let id = |c| format!("#h{}", M.glyph(c, FontFamily::Hand).unwrap());
    let hrefs: Vec<String> = uses(&svg).into_iter().map(|u| u.0).collect();
    assert_eq!(hrefs, [id('a'), id('b'), id('c'), id('a')]);
    assert_eq!(svg.matches("<path id=\"h").count(), 3);
    clean(&svg);
    parses(&svg);
}

#[test]
fn normal_and_code_draw_inter_glyphs() {
    for family in [FontFamily::Normal, FontFamily::Code] {
        let u = uses(&svg_of(&text("a", family, Align::Left)));
        assert_eq!(
            u[0].0,
            format!("#i{}", M.glyph('a', FontFamily::Normal).unwrap())
        );
    }
}

/// A def's path data, by its id.
fn def<'a>(svg: &'a str, id: &str) -> Option<&'a str> {
    let at = format!("<path id=\"{id}\" d=\"");
    let rest = svg.lines().find_map(|l| l.strip_prefix(at.as_str()))?;
    rest.split('"').next()
}

#[test]
fn two_faces_sharing_a_glyph_id_each_get_their_own_def() {
    // Two printable chars, one per face, that the faces map to the same glyph id.
    let printable = || ('!'..='~').chain('\u{a1}'..='\u{17f}');
    let (hand, inter, g) = printable()
        .filter_map(|h| Some((h, M.glyph(h, FontFamily::Hand)?)))
        .filter(|&(_, g)| M.outline(FontFamily::Hand, g).is_some())
        .find_map(|(h, g)| {
            let i = printable().find(|&i| {
                M.glyph(i, FontFamily::Normal) == Some(g)
                    && M.outline(FontFamily::Normal, g).is_some()
            })?;
            Some((h, i, g))
        })
        .expect("a glyph id both faces use");
    let mut b = text(&hand.to_string(), FontFamily::Hand, Align::Left);
    let mut t = Text::new(Point::new(0, 400), inter.to_string());
    t.font.family = FontFamily::Normal;
    b.insert(Element::new(
        ElementId::new("u").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a2").unwrap(),
        Kind::Text(t),
    ))
    .unwrap();
    let svg = svg_of(&b);
    let (h, i) = (format!("h{g}"), format!("i{g}"));
    let hrefs: Vec<String> = uses(&svg).into_iter().map(|u| u.0).collect();
    assert_eq!(hrefs, [format!("#{h}"), format!("#{i}")], "{svg}");
    let (hd, id) = (def(&svg, &h).unwrap(), def(&svg, &i).unwrap());
    assert_ne!(hd, id, "each face keeps its own outline");
    clean(&svg);
    parses(&svg);
}

#[test]
fn glyphs_advance_by_the_measure_and_sit_on_its_baseline() {
    let u = uses(&svg_of(&text("Wa", FontFamily::Hand, Align::Left)));
    assert!(
        close(u[0].1, 0.0) && close(u[1].1, M.advance('W', 20.0, FontFamily::Hand).unwrap()),
        "{u:?}"
    );
    assert!(close(u[0].2, M.baseline(20.0, FontFamily::Hand)), "{u:?}");
}

#[test]
fn the_scale_is_the_size_over_units_per_em_in_eight_digits() {
    let u = uses(&svg_of(&text("a", FontFamily::Hand, Align::Left)));
    let s: f64 = u[0].3.parse().unwrap();
    let upem = f64::from(M.units_per_em(FontFamily::Hand));
    assert!((s * upem - 20.0).abs() < 20.0 * 1e-7, "{s}");
    let digits = u[0].3.trim_start_matches(['0', '.']).replace('.', "");
    assert!(digits.len() <= 8, "{}", u[0].3);
}

#[test]
fn lines_align_within_the_widest_line_one_line_height_apart() {
    let (w1, w2) = (
        M.line_width("WWW", 20.0, FontFamily::Normal),
        M.line_width("W", 20.0, FontFamily::Normal),
    );
    for (align, x) in [
        (Align::Left, 0.0),
        (Align::Center, (w1 - w2) / 2.0),
        (Align::Right, w1 - w2),
    ] {
        let u = uses(&svg_of(&text("WWW\nW", FontFamily::Normal, align)));
        assert!(close(u[3].1, x), "{align:?}: {u:?}");
        assert!(close(u[3].2 - u[0].2, 25.0), "{align:?}: {u:?}");
    }
}

#[test]
fn a_box_label_centres_its_lines() {
    let mut body = Boxed::new(Point::new(0, 0), Size::new(400, 200));
    body.label = Some("ab\na".into());
    let mut b = Board::new();
    b.insert(Element::new(
        ElementId::new("r").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Rect(body),
    ))
    .unwrap();
    let u = uses(&svg_of(&b));
    let (w1, w2) = (
        M.line_width("ab", 20.0, FontFamily::Hand),
        M.line_width("a", 20.0, FontFamily::Hand),
    );
    assert!(close(u[2].1 - u[0].1, (w1 - w2) / 2.0), "{u:?}");
}

#[test]
fn a_char_neither_face_has_is_a_hollow_box_and_counted() {
    let b = text("a漢b", FontFamily::Hand, Align::Left);
    let mut out = Vec::new();
    let stats = export::svg(&b, &Options::default(), &mut out).unwrap();
    let svg = String::from_utf8(out).unwrap();
    assert_eq!(stats.missing_glyphs, 1);
    let u = uses(&svg);
    assert_eq!(u.len(), 2);
    assert!(
        close(
            u[1].1,
            M.advance('a', 20.0, FontFamily::Hand).unwrap() + 20.0
        ),
        "{u:?}"
    );
    assert_eq!(
        svg.lines()
            .filter(|l| l.starts_with("<path d=")
                && l.contains(r#"fill="none""#)
                && l.contains(" Z\""))
            .count(),
        1,
        "{svg}"
    );
}

#[test]
fn covered_text_counts_no_missing_glyphs_and_a_space_only_advances() {
    let b = text("a b", FontFamily::Hand, Align::Left);
    let mut out = Vec::new();
    assert_eq!(
        export::svg(&b, &Options::default(), &mut out)
            .unwrap()
            .missing_glyphs,
        0
    );
    let u = uses(&String::from_utf8(out).unwrap());
    let x = M.advance('a', 20.0, FontFamily::Hand).unwrap()
        + M.advance(' ', 20.0, FontFamily::Hand).unwrap();
    assert_eq!(u.len(), 2);
    assert!(close(u[1].1, x), "{u:?}");
}

#[test]
fn a_hidden_char_shows_its_tag_on_a_muted_band() {
    let svg = svg_of(&text("a\u{200b}b", FontFamily::Hand, Align::Left));
    let band = svg
        .lines()
        .filter(|l| l.contains(r##"fill="#f7f7f9""##))
        .collect::<Vec<_>>();
    assert_eq!(band.len(), 1, "{svg}");
    let x = format!(
        "x=\"{}\"",
        (f64::from(M.advance('a', 20.0, FontFamily::Hand).unwrap()) * 100.0).round() / 100.0
    );
    assert!(
        band[0].contains(&x) && band[0].contains(r#"height="25""#),
        "{}",
        band[0]
    );
    assert_eq!(svg.matches(r##"fill="#52525e""##).count(), "<U+200B>".len());
    assert_eq!(
        svg.matches(r##"<use href="#h"##).count() - "<U+200B>".len(),
        2
    );
}

#[test]
fn label_text_never_reaches_the_file() {
    let svg = svg_of(&text(
        r#"<script>alert("x")</script> url(#a) @import & <text>"#,
        FontFamily::Normal,
        Align::Left,
    ));
    clean(&svg);
    assert!(!svg.contains("alert") && !svg.contains('&'), "{svg}");
    parses(&svg);
}

#[test]
fn a_zero_size_label_draws_nothing() {
    let svg = svg_of(&sized("abc", FontFamily::Hand, Align::Left, 0));
    assert!(!svg.contains("<use") && !svg.contains("<defs"), "{svg}");
}

fn placed(content: &str, x: i32, y: i32) -> Board {
    let mut b = Board::new();
    let t = Text::new(Point::new(x, y), content.into());
    b.insert(Element::new(
        ElementId::new("t").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Text(t),
    ))
    .unwrap();
    b
}

#[test]
fn glyphs_and_bands_sit_in_the_element_group_local_to_its_origin() {
    let svg = svg_of(&placed("a\u{200b}b", 100, 50));
    let lines: Vec<&str> = svg.lines().collect();
    let open = lines
        .iter()
        .position(|l| *l == r#"<g transform="translate(100 50)">"#)
        .unwrap();
    let close = open + lines[open..].iter().position(|l| *l == "</g>").unwrap();
    let inside = |p: &str| {
        lines[open..close]
            .iter()
            .filter(|l| l.starts_with(p))
            .count()
    };
    assert_eq!(inside("<use "), uses(&svg).len(), "{svg}");
    assert_eq!(inside("<rect "), 1, "the tag band: {svg}");
    assert_eq!(uses(&svg), uses(&svg_of(&placed("a\u{200b}b", 0, 0))));
}

/// The left and right edge of every missing-glyph box, in file order.
fn hollow(svg: &str) -> Vec<(f64, f64)> {
    svg.lines()
        .filter(|l| l.contains(r#"fill="none""#) && l.contains(" Z\""))
        .filter_map(|l| l.strip_prefix("<path d=\"M"))
        .map(|l| {
            let mut points = l.split('L').map(|p| p.split(' ').next().unwrap());
            let mut x = || points.next().unwrap().parse::<f64>().unwrap();
            (x(), x())
        })
        .collect()
}

fn exported(content: &str) -> (String, usize) {
    let mut out = Vec::new();
    let b = text(content, FontFamily::Hand, Align::Left);
    let stats = export::svg(&b, &Options::default(), &mut out).unwrap();
    let svg = String::from_utf8(out).unwrap();
    clean(&svg);
    parses(&svg);
    (svg, stats.missing_glyphs)
}

#[test]
fn a_mark_with_no_glyph_is_counted_and_a_char_that_draws_nothing_is_not() {
    // Hebrew shin and lamed, the shin under a qamats: a box a letter and a small one for the mark.
    let (svg, missing) = exported("\u{5E9}\u{5B8}\u{5DC}");
    assert_eq!((hollow(&svg).len(), missing), (3, 3), "{svg}");
    let (svg, missing) = exported("a\u{200F}b\u{200D}");
    assert_eq!((hollow(&svg).len(), missing), (0, 0), "{svg}");
    assert_eq!(uses(&svg).len(), 2);
}

#[test]
fn a_mark_with_no_glyph_changes_the_picture_of_its_letter() {
    let (plain, none) = exported("=");
    let (struck, one) = exported("=\u{338}");
    assert_eq!((none, one), (0, 1));
    assert_ne!(
        plain, struck,
        "an unequal sign must not read as an equal sign"
    );
    assert_eq!(uses(&plain), uses(&struck));

    // Every letter of a struck-through word shows its own mark, inside the letter's advance.
    let (svg, missing) = exported("a\u{336}b\u{336}");
    let boxes = hollow(&svg);
    assert_eq!((boxes.len(), missing), (2, 2), "{svg}");
    let a = f64::from(M.line_width("a", 20.0, FontFamily::Hand));
    let b = f64::from(M.line_width("ab", 20.0, FontFamily::Hand));
    assert!(boxes[0].0 > 0.0 && boxes[0].1 < a, "{boxes:?} in {a}");
    assert!(boxes[1].0 > a && boxes[1].1 < b, "{boxes:?} in {a} to {b}");
}

#[test]
fn marks_with_nothing_before_them_are_not_blank() {
    for content in ["\u{338}", "\u{338}\u{20D2}\u{336}", "\u{200F}\u{338}"] {
        let (svg, missing) = exported(content);
        assert_eq!(hollow(&svg), [(-2.0, 2.0)], "{content:?}: {svg}");
        assert_eq!(
            missing,
            content.trim_start_matches('\u{200F}').chars().count()
        );
    }
    // Each line starts anew.
    let (svg, missing) = exported("a\n\u{338}");
    assert_eq!((hollow(&svg), missing), (vec![(-2.0, 2.0)], 1), "{svg}");
}

#[test]
fn a_text_of_marks_alone_shows_its_box_inside_the_picture_at_any_size() {
    let numbers = |s: &str| -> Vec<f64> {
        let split = s.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'));
        split
            .filter(|n| !n.is_empty())
            .map(|n| n.parse().unwrap())
            .collect()
    };
    // Up to size 100, the largest a board takes.
    for size in [200, 500, 1000] {
        let svg = svg_of(&sized(
            "\u{338}\u{336}",
            FontFamily::Hand,
            Align::Left,
            size,
        ));
        let view = svg
            .split("viewBox=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let [x, y, w, h] = numbers(view)[..] else {
            panic!("{view}");
        };
        let path = svg
            .lines()
            .find_map(|l| l.strip_prefix("<path d=\"M"))
            .unwrap();
        let p = numbers(path.split(" Z").next().unwrap());
        let (left, top, right, bottom) = (p[0], p[1], p[2], p[5]);
        assert!(
            x < left && right < x + w && y < top && bottom < y + h,
            "size {size}: {p:?} in {view}"
        );
        assert_eq!(
            right - left,
            0.02 * f64::from(size),
            "size {size}: a fifth of an em"
        );
    }
}

#[test]
fn a_long_run_of_marks_shares_one_box_and_counts_each() {
    for (before, joiner) in [("a", ""), ("a", "\u{200D}"), ("", "")] {
        let run = format!("{before}{}", format!("\u{338}{joiner}").repeat(120));
        let (svg, missing) = exported(&run);
        assert_eq!((hollow(&svg).len(), missing), (1, 120), "{joiner:?}");
    }
}

#[test]
fn missing_glyph_boxes_keep_to_their_own_advance() {
    let content = "\u{5E9}\u{5DC}\u{5D5}\u{5DD}漢字";
    let (svg, missing) = exported(content);
    let boxes = hollow(&svg);
    assert_eq!((boxes.len(), missing), (6, 6), "{svg}");
    let mut left = 0.0;
    for (c, (x0, x1)) in content.chars().zip(boxes) {
        let right = left + f64::from(M.line_width(&c.to_string(), 20.0, FontFamily::Hand));
        assert!(
            left < x0 && x0 < x1 && x1 < right,
            "{c:?}: the box {x0} to {x1} in {left} to {right}"
        );
        left = right;
    }
}
