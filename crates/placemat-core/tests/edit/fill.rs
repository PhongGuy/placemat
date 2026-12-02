//! Edit::Style on fills: a colour keeps the fill's pattern, a pattern needs a fill, and a mixed
//! selection takes each field only where it applies.

use placemat_core::board::{Colour, FillStyle, Head};
use placemat_core::edit::FillSet;

use crate::board_util::ALL_KINDS;
use crate::style::{RED, WEB, WEB_STROKE, canonical, golden, patch, style, unchanged};
use crate::util::{STUB, changed_lines, doc_from_text, in_block, text};

const PINK: Colour = Colour::rgb(0xff, 0xc9, 0xc9);
const BLUE: Colour = Colour::rgb(0xa5, 0xd8, 0xff);
/// The fill line of `WEB`.
const WEB_FILL: &str = r##"fill "#a5d8ff" style=hachure"##;

fn colour(colour: Colour, style_if_unfilled: FillStyle) -> FillSet {
    FillSet::Colour {
        colour,
        style_if_unfilled,
    }
}

#[test]
fn each_fill_pick_rewrites_only_the_fill_line() {
    let rect = canonical("rect");
    let pink = patch(|p| p.fill = Some(colour(PINK, FillStyle::Solid)));
    golden(
        &rect,
        WEB,
        pink,
        WEB_FILL,
        r##"fill "#ffc9c9" style=hachure"##,
    );
    let zigzag = patch(|p| p.fill = Some(FillSet::Style(FillStyle::Zigzag)));
    golden(
        &rect,
        WEB,
        zigzag,
        WEB_FILL,
        r##"fill "#a5d8ff" style=zigzag"##,
    );
    let none = patch(|p| p.fill = Some(FillSet::None));
    golden(&rect, WEB, none, WEB_FILL, "fill none");
}

#[test]
fn a_zigzag_fill_survives_a_colour_change() {
    golden(
        &canonical("ellipse"),
        "b2Dy6sKu",
        patch(|p| p.fill = Some(colour(BLUE, FillStyle::Hachure))),
        r##"fill "#ffec99" style=zigzag"##,
        r##"fill "#a5d8ff" style=zigzag"##,
    );
}

#[test]
fn an_unfilled_shape_takes_the_colour_in_style_if_unfilled() {
    golden(
        &canonical("unknown"),
        "d",
        patch(|p| p.fill = Some(colour(PINK, FillStyle::CrossHatch))),
        "fill none",
        r##"fill "#ffc9c9" style=cross-hatch"##,
    );
}

#[test]
fn a_pattern_change_keeps_the_fill_colour_and_its_alpha() {
    golden(
        &canonical("diamond"),
        "d1Mn5pQr",
        patch(|p| p.fill = Some(FillSet::Style(FillStyle::Hachure))),
        r##"fill "#ffec99ff" style=solid"##,
        r##"fill "#ffec99ff" style=hachure"##,
    );
}

#[test]
fn a_fill_pick_that_cannot_apply_records_nothing() {
    let unknown = canonical("unknown");
    // A pattern alone does not fill an unfilled shape, and "none" on one is already true.
    unchanged(
        &unknown,
        &["d"],
        patch(|p| p.fill = Some(FillSet::Style(FillStyle::Solid))),
    );
    unchanged(&unknown, &["d"], patch(|p| p.fill = Some(FillSet::None)));
    let pink = patch(|p| p.fill = Some(colour(PINK, FillStyle::Solid)));
    unchanged(&canonical("arrow"), &["aFree001"], pink);
    unchanged(&canonical("line"), &["e5Gp0vXa"], pink);
    unchanged(&canonical("text"), &["q1Nf3jTb"], pink);
    // The same colour on a filled shape keeps its own pattern, so nothing changes.
    let same = patch(|p| p.fill = Some(colour(BLUE, FillStyle::Solid)));
    unchanged(&canonical("rect"), &[WEB], same);
}

#[test]
fn a_mixed_selection_takes_each_field_only_where_it_applies() {
    const ARROW: &str = "aFree001";
    const LINE: &str = "e5Gp0vXa";
    let every = patch(|p| {
        p.stroke_colour = Some(RED);
        p.fill = Some(colour(PINK, FillStyle::Solid));
        p.start_head = Some(Head::Dot);
    });
    let mut d = doc_from_text(ALL_KINDS);
    assert!(d.apply(style(&[WEB, ARROW, LINE], every), &STUB).unwrap());
    assert_eq!(d.history_len(), 1);
    let red = r##"stroke "#e03131" width=2 roughness=1 dash=solid"##;
    let want = in_block(
        ALL_KINDS,
        WEB,
        WEB_FILL,
        r##"fill "#ffc9c9" style=hachure"##,
    );
    let want = in_block(&want, WEB, WEB_STROKE, red);
    let want = in_block(&want, ARROW, "head start=bar", "head start=dot");
    let want = in_block(&want, ARROW, WEB_STROKE, red);
    let want = in_block(
        &want,
        LINE,
        r##"stroke "#868e96" width=1 roughness=1 dash=dashed"##,
        r##"stroke "#e03131" width=1 roughness=1 dash=dashed"##,
    );
    let got = text(&d);
    assert_eq!(got, want);
    assert_eq!(changed_lines(ALL_KINDS, &got).len(), 5);
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), ALL_KINDS);
}
