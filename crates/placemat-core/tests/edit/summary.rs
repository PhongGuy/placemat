//! style_summary: each row of the selection's style is uniform, mixed, or taken by none.

use placemat_core::board::{Colour, Dash, FillStyle, Head};
use placemat_core::edit::{Mixed, StyleSummary, style_summary};

use crate::board_util::ALL_KINDS;
use crate::style::{WEB, canonical};
use crate::util::{board_of, doc, doc_from_text, filled, rect, sel};

const INK: Colour = Colour::rgb(0x1e, 0x1e, 0x1e);
const GREY: Colour = Colour::rgb(0x86, 0x8e, 0x96);
const BLUE: Colour = Colour::rgb(0xa5, 0xd8, 0xff);

/// The summary of `ids` selected on `board`; every id must be on it.
fn summary(board: &str, ids: &[&str]) -> StyleSummary {
    let mut d = doc_from_text(board);
    d.select(sel(ids));
    assert_eq!(d.selection().len(), ids.len(), "an id is not on the board");
    style_summary(&d)
}

#[test]
fn nothing_selected_shows_no_row() {
    assert_eq!(summary(ALL_KINDS, &[]), StyleSummary::default());
    let none = StyleSummary::default();
    assert_eq!(none.stroke_colour, Mixed::Absent);
    assert_eq!(none.fill_style, Mixed::Absent);
    assert_eq!(none.end_head, Mixed::Absent);
}

#[test]
fn one_rect_shows_its_stroke_and_fill_but_no_heads() {
    let s = summary(ALL_KINDS, &[WEB]);
    assert_eq!(s.stroke_colour, Mixed::Uniform(INK));
    assert_eq!(s.width, Mixed::Uniform(20));
    assert_eq!(s.roughness, Mixed::Uniform(10));
    assert_eq!(s.dash, Mixed::Uniform(Dash::Solid));
    assert_eq!(s.fill_colour, Mixed::Uniform(Some(BLUE)));
    assert_eq!(s.fill_style, Mixed::Uniform(FillStyle::Hachure));
    assert_eq!(s.start_head, Mixed::Absent);
    assert_eq!(s.end_head, Mixed::Absent);
}

#[test]
fn a_value_outside_the_fixed_choices_is_reported_as_it_is() {
    // 2.5 is not one of the card's widths; the app shows no choice checked for it.
    let s = summary(ALL_KINDS, &["7hWc4nRd"]);
    assert_eq!(s.width, Mixed::Uniform(25));
    assert_eq!(s.roughness, Mixed::Uniform(0));
}

#[test]
fn rows_that_differ_are_mixed() {
    let s = summary(ALL_KINDS, &[WEB, "7hWc4nRd"]);
    assert_eq!(s.stroke_colour, Mixed::Uniform(INK));
    assert_eq!(s.width, Mixed::Mixed);
    assert_eq!(s.roughness, Mixed::Mixed);
    assert_eq!(s.dash, Mixed::Mixed);
    assert_eq!(s.fill_colour, Mixed::Mixed);
    assert_eq!(s.fill_style, Mixed::Mixed);
    assert_eq!(s.start_head, Mixed::Absent);
}

#[test]
fn arrows_show_heads_and_no_fill() {
    let s = summary(ALL_KINDS, &["aFree001"]);
    assert_eq!(s.stroke_colour, Mixed::Uniform(INK));
    assert_eq!(s.fill_colour, Mixed::Absent);
    assert_eq!(s.fill_style, Mixed::Absent);
    assert_eq!(s.start_head, Mixed::Uniform(Head::Bar));
    assert_eq!(s.end_head, Mixed::Uniform(Head::Triangle));
    let both = summary(ALL_KINDS, &["aFree001", "9rLm2xQe"]);
    assert_eq!(both.start_head, Mixed::Mixed);
    assert_eq!(both.end_head, Mixed::Mixed);
    assert_eq!(both.width, Mixed::Uniform(20));
}

#[test]
fn each_row_counts_only_the_kinds_that_take_it() {
    let s = summary(ALL_KINDS, &[WEB, "aFree001"]);
    assert_eq!(s.fill_colour, Mixed::Uniform(Some(BLUE)));
    assert_eq!(s.fill_style, Mixed::Uniform(FillStyle::Hachure));
    assert_eq!(s.start_head, Mixed::Uniform(Head::Bar));
    // A text takes the stroke colour only, so the line alone decides width and dash.
    let s = summary(ALL_KINDS, &["q1Nf3jTb", "e5Gp0vXa"]);
    assert_eq!(s.stroke_colour, Mixed::Mixed);
    assert_eq!(s.width, Mixed::Uniform(10));
    assert_eq!(s.dash, Mixed::Uniform(Dash::Dashed));
    let line = summary(ALL_KINDS, &["e5Gp0vXa"]);
    assert_eq!(line.stroke_colour, Mixed::Uniform(GREY));
    let text = summary(ALL_KINDS, &["q1Nf3jTb"]);
    assert_eq!(text.stroke_colour, Mixed::Uniform(INK));
    assert_eq!(text.width, Mixed::Absent);
    assert_eq!(text.roughness, Mixed::Absent);
    assert_eq!(text.dash, Mixed::Absent);
    assert_eq!(text.fill_colour, Mixed::Absent);
    assert_eq!(text.start_head, Mixed::Absent);
}

#[test]
fn unfilled_shapes_show_no_fill_colour_and_hide_the_style() {
    let s = summary(&canonical("unknown"), &["c", "d"]);
    assert_eq!(s.stroke_colour, Mixed::Uniform(Colour::rgb(0, 0, 0)));
    assert_eq!(s.fill_colour, Mixed::Uniform(None));
    assert_eq!(s.fill_style, Mixed::Absent);
}

#[test]
fn the_fill_style_counts_only_filled_shapes() {
    let mut d = doc(&board_of(vec![
        rect("a", "a1", 0, 0),
        filled("b", "a2", 300, 0),
    ]));
    d.select(sel(&["a", "b"]));
    let s = style_summary(&d);
    assert_eq!(s.fill_colour, Mixed::Mixed);
    assert_eq!(s.fill_style, Mixed::Uniform(FillStyle::Solid));
}

#[test]
fn every_kind_at_once_mixes_every_row() {
    let all = [
        WEB, "7hWc4nRd", "9rLm2xQe", "aFree001", "b2Dy6sKu", "d1Mn5pQr", "e5Gp0vXa", "f7Hj2kLm",
        "q1Nf3jTb", "q2Code00",
    ];
    let s = summary(ALL_KINDS, &all);
    assert_eq!(s.stroke_colour, Mixed::Mixed);
    assert_eq!(s.width, Mixed::Mixed);
    assert_eq!(s.roughness, Mixed::Mixed);
    assert_eq!(s.dash, Mixed::Mixed);
    assert_eq!(s.fill_colour, Mixed::Mixed);
    assert_eq!(s.fill_style, Mixed::Mixed);
    assert_eq!(s.start_head, Mixed::Mixed);
    assert_eq!(s.end_head, Mixed::Mixed);
}

#[test]
fn a_freehand_shows_colour_and_width_only() {
    let s = summary(&canonical("freedraw"), &["f7Hj2kLm"]);
    assert_eq!(s.stroke_colour, Mixed::Uniform(INK));
    assert_eq!(s.width, Mixed::Uniform(20));
    assert_eq!(s.roughness, Mixed::Absent);
    assert_eq!(s.dash, Mixed::Absent);
    assert_eq!(s.fill_colour, Mixed::Absent);
    assert_eq!(s.start_head, Mixed::Absent);
}

#[test]
fn beside_a_line_the_line_alone_decides_roughness_and_dash() {
    let s = summary(ALL_KINDS, &["e5Gp0vXa", "f7Hj2kLm"]);
    assert_eq!(s.width, Mixed::Mixed, "1 and 2");
    assert_eq!(s.roughness, Mixed::Uniform(10));
    assert_eq!(s.dash, Mixed::Uniform(Dash::Dashed));
}
