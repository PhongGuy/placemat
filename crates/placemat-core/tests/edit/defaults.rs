//! Tools' creation defaults: what the card shows with nothing selected, and how the next shape
//! drawn looks after a pick.

use placemat_core::board::{Colour, Dash, Fill, FillStyle, Head, Kind};
use placemat_core::edit::{Document, FillSet, Mixed, StyleSummary, ToolKind, Tools};

use crate::create::{boxed, draw, empty, only, tools};
use crate::style::{RED, patch};
use crate::util::STUB;

const INK: Colour = Colour::rgb(0x1e, 0x1e, 0x1e);
const PINK: Colour = Colour::rgb(0xff, 0xc9, 0xc9);

/// The defaults the card shows once `tool` is picked.
fn defaults(t: &mut Tools, tool: ToolKind) -> StyleSummary {
    t.set(tool, &empty());
    assert_eq!(t.active(), tool, "the tool was not picked");
    t.style_defaults()
}

/// A fresh board with one `kind` shape drawn on it by `t`.
fn drawn(t: &mut Tools, kind: ToolKind) -> Document {
    let mut d = empty();
    draw(t, &mut d, kind, (0.0, 0.0), (100.0, 50.0), false);
    d
}

fn heads(d: &Document) -> (Head, Head) {
    let Kind::Arrow(a) = only(d).kind else {
        panic!("the drawn shape is not an arrow");
    };
    (a.heads.start, a.heads.end)
}

#[test]
fn select_with_nothing_selected_shows_no_row() {
    let t = tools();
    assert_eq!(t.active(), ToolKind::Select);
    assert_eq!(t.style_defaults(), StyleSummary::default());
}

#[test]
fn box_tools_show_stroke_and_fill_rows() {
    for tool in [ToolKind::Rect, ToolKind::Ellipse, ToolKind::Diamond] {
        let s = defaults(&mut tools(), tool);
        assert_eq!(s.stroke_colour, Mixed::Uniform(INK), "{tool:?}");
        assert_eq!(s.width, Mixed::Uniform(20), "{tool:?}");
        assert_eq!(s.roughness, Mixed::Uniform(10), "{tool:?}");
        assert_eq!(s.dash, Mixed::Uniform(Dash::Solid), "{tool:?}");
        assert_eq!(s.fill_colour, Mixed::Uniform(None), "{tool:?}");
        // The style shows even while unfilled, so it can be chosen before a colour.
        assert_eq!(s.fill_style, Mixed::Uniform(FillStyle::Hachure), "{tool:?}");
        assert_eq!(s.start_head, Mixed::Absent, "{tool:?}");
        assert_eq!(s.end_head, Mixed::Absent, "{tool:?}");
    }
}

#[test]
fn the_line_tool_shows_stroke_rows_only() {
    let s = defaults(&mut tools(), ToolKind::Line);
    assert_eq!(s.stroke_colour, Mixed::Uniform(INK));
    assert_eq!(s.width, Mixed::Uniform(20));
    assert_eq!(s.fill_colour, Mixed::Absent);
    assert_eq!(s.fill_style, Mixed::Absent);
    assert_eq!(s.start_head, Mixed::Absent);
    assert_eq!(s.end_head, Mixed::Absent);
}

#[test]
fn the_arrow_tool_shows_stroke_and_head_rows() {
    let s = defaults(&mut tools(), ToolKind::Arrow);
    assert_eq!(s.dash, Mixed::Uniform(Dash::Solid));
    assert_eq!(s.fill_colour, Mixed::Absent);
    assert_eq!(s.fill_style, Mixed::Absent);
    assert_eq!(s.start_head, Mixed::Uniform(Head::None));
    assert_eq!(s.end_head, Mixed::Uniform(Head::Arrow));
}

#[test]
fn a_stroke_pick_styles_the_next_box_and_line() {
    let mut t = tools();
    t.restyle(&patch(|p| {
        p.stroke_colour = Some(RED);
        p.width = Some(40);
        p.roughness = Some(0);
        p.dash = Some(Dash::Dotted);
    }));
    for kind in [ToolKind::Rect, ToolKind::Line] {
        let s = only(&drawn(&mut t, kind)).stroke;
        assert_eq!(
            (s.colour, s.width, s.roughness, s.dash),
            (RED, 40, 0, Dash::Dotted),
            "{kind:?}"
        );
    }
    let s = defaults(&mut t, ToolKind::Rect);
    assert_eq!(s.stroke_colour, Mixed::Uniform(RED));
    assert_eq!(s.width, Mixed::Uniform(40));
}

#[test]
fn a_head_pick_styles_the_next_arrow() {
    let mut t = tools();
    t.restyle(&patch(|p| {
        p.start_head = Some(Head::Dot);
        p.end_head = Some(Head::Bar);
    }));
    assert_eq!(
        heads(&drawn(&mut t, ToolKind::Arrow)),
        (Head::Dot, Head::Bar)
    );
    let s = defaults(&mut t, ToolKind::Arrow);
    assert_eq!(
        (s.start_head, s.end_head),
        (Mixed::Uniform(Head::Dot), Mixed::Uniform(Head::Bar))
    );
}

#[test]
fn the_remembered_fill_style_carries_into_the_next_fill() {
    let mut t = tools();
    assert_eq!(t.fill_style(), FillStyle::Hachure);
    // A style alone is remembered but fills nothing.
    t.restyle(&patch(|p| p.fill = Some(FillSet::Style(FillStyle::Zigzag))));
    assert_eq!(t.fill_style(), FillStyle::Zigzag);
    assert_eq!(boxed(&drawn(&mut t, ToolKind::Rect)).fill, Fill::None);
    let s = defaults(&mut t, ToolKind::Rect);
    assert_eq!(s.fill_colour, Mixed::Uniform(None));
    assert_eq!(s.fill_style, Mixed::Uniform(FillStyle::Zigzag));
    // The app builds a colour pick with the remembered style.
    let remembered = t.fill_style();
    t.restyle(&patch(|p| {
        p.fill = Some(FillSet::Colour {
            colour: PINK,
            style_if_unfilled: remembered,
        })
    }));
    let pink_zigzag = Fill::Colour {
        colour: PINK,
        style: FillStyle::Zigzag,
    };
    assert_eq!(boxed(&drawn(&mut t, ToolKind::Ellipse)).fill, pink_zigzag);
    assert_eq!(
        defaults(&mut t, ToolKind::Diamond).fill_colour,
        Mixed::Uniform(Some(PINK))
    );
}

#[test]
fn a_style_pick_on_a_filled_default_restyles_it_and_a_colour_pick_keeps_it() {
    let mut t = tools();
    t.restyle(&patch(|p| {
        p.fill = Some(FillSet::Colour {
            colour: PINK,
            style_if_unfilled: FillStyle::Hachure,
        })
    }));
    t.restyle(&patch(|p| p.fill = Some(FillSet::Style(FillStyle::Solid))));
    assert_eq!(t.fill_style(), FillStyle::Solid);
    let solid = |colour| Fill::Colour {
        colour,
        style: FillStyle::Solid,
    };
    assert_eq!(boxed(&drawn(&mut t, ToolKind::Rect)).fill, solid(PINK));
    // A colour pick keeps a filled default's style and leaves the remembered style alone.
    t.restyle(&patch(|p| {
        p.fill = Some(FillSet::Colour {
            colour: RED,
            style_if_unfilled: FillStyle::CrossHatch,
        })
    }));
    assert_eq!(t.fill_style(), FillStyle::Solid);
    assert_eq!(boxed(&drawn(&mut t, ToolKind::Rect)).fill, solid(RED));
    // "None" unfills the next shape but keeps the remembered style for the next colour.
    t.restyle(&patch(|p| p.fill = Some(FillSet::None)));
    assert_eq!(boxed(&drawn(&mut t, ToolKind::Rect)).fill, Fill::None);
    assert_eq!(t.fill_style(), FillStyle::Solid);
    assert_eq!(
        defaults(&mut t, ToolKind::Rect).fill_style,
        Mixed::Uniform(FillStyle::Solid)
    );
}

#[test]
fn undo_does_not_revert_the_defaults() {
    let mut t = tools();
    let mut d = drawn(&mut t, ToolKind::Rect);
    t.restyle(&patch(|p| p.stroke_colour = Some(RED)));
    assert!(d.undo(&STUB));
    assert_eq!(
        defaults(&mut t, ToolKind::Rect).stroke_colour,
        Mixed::Uniform(RED)
    );
}

#[test]
fn the_pen_shows_colour_and_width_only() {
    let s = defaults(&mut tools(), ToolKind::Pen);
    assert_eq!(s.stroke_colour, Mixed::Uniform(INK));
    assert_eq!(s.width, Mixed::Uniform(20));
    assert_eq!(s.roughness, Mixed::Absent);
    assert_eq!(s.dash, Mixed::Absent);
    assert_eq!(s.fill_colour, Mixed::Absent);
    assert_eq!(s.fill_style, Mixed::Absent);
    assert_eq!(s.start_head, Mixed::Absent);
    assert_eq!(s.end_head, Mixed::Absent);
}
