//! Restyling: which style rows each kind takes, and the copy of an element a style pick makes.

use crate::board::{Colour, Dash, Element, Fill, FillStyle, Head, Kind};

/// A restyle: each set field is written into every element whose kind takes it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StylePatch {
    /// Outline colour.
    pub stroke_colour: Option<Colour>,
    /// Outline width in tenths.
    pub width: Option<u16>,
    /// Hand-drawn wobble in tenths.
    pub roughness: Option<u16>,
    /// Dash pattern.
    pub dash: Option<Dash>,
    /// Mark at an arrow's `from` end.
    pub start_head: Option<Head>,
    /// Mark at an arrow's `to` end.
    pub end_head: Option<Head>,
    /// A box's fill.
    pub fill: Option<FillSet>,
}

/// A change to a box's fill.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillSet {
    /// Unfilled.
    None,
    /// Fill with `colour`, keeping a filled shape's style; an unfilled shape takes
    /// `style_if_unfilled`.
    Colour {
        /// The fill colour.
        colour: Colour,
        /// The pattern an unfilled shape is given.
        style_if_unfilled: FillStyle,
    },
    /// Restyle a filled shape's fill; an unfilled shape stays unfilled.
    Style(FillStyle),
}

/// Which style rows a kind takes: the one applicability table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Takes {
    /// The outline colour.
    pub(crate) stroke_colour: bool,
    /// The outline width, roughness and dash.
    pub(crate) stroke: bool,
    /// The end marks.
    pub(crate) heads: bool,
    /// The interior fill.
    pub(crate) fill: bool,
}

/// The rows `kind` takes. Exhaustive, so a new kind must state its rows here.
pub(crate) fn takes(kind: &Kind) -> Takes {
    let (stroke, heads, fill) = match kind {
        Kind::Rect(_) | Kind::Ellipse(_) | Kind::Diamond(_) => (true, false, true),
        Kind::Line(_) | Kind::Freedraw(_) => (true, false, false),
        Kind::Arrow(_) => (true, true, false),
        Kind::Text(_) => (false, false, false),
    };
    Takes {
        stroke_colour: true,
        stroke,
        heads,
        fill,
    }
}

/// A copy of `e` with every field of `p` its kind takes set; nothing else changes.
pub(crate) fn restyled(e: &Element, p: &StylePatch) -> Element {
    // Assign into a clone rather than rebuild, so seed, z, geometry and unknown data survive.
    let mut out = e.clone();
    let t = takes(&out.kind);
    if t.stroke_colour
        && let Some(c) = p.stroke_colour
    {
        out.stroke.colour = c;
    }
    if t.stroke {
        if let Some(w) = p.width {
            out.stroke.width = w;
        }
        if let Some(r) = p.roughness {
            out.stroke.roughness = r;
        }
        if let Some(d) = p.dash {
            out.stroke.dash = d;
        }
    }
    if t.heads
        && let Kind::Arrow(a) = &mut out.kind
    {
        if let Some(h) = p.start_head {
            a.heads.start = h;
        }
        if let Some(h) = p.end_head {
            a.heads.end = h;
        }
    }
    if t.fill
        && let Some(set) = p.fill
        && let Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) = &mut out.kind
    {
        b.fill = filled(b.fill, set);
    }
    out
}

/// `fill` after `set`, by the rule on `FillSet`'s variants.
pub(crate) fn filled(fill: Fill, set: FillSet) -> Fill {
    // A colour pick keeps an existing pattern and a pattern pick keeps an existing colour, so
    // neither row clobbers the other; only a colour pick can fill an unfilled shape.
    match (set, fill) {
        (FillSet::None, _) => Fill::None,
        (FillSet::Colour { colour, .. }, Fill::Colour { style, .. }) => {
            Fill::Colour { colour, style }
        }
        (
            FillSet::Colour {
                colour,
                style_if_unfilled,
            },
            _,
        ) => Fill::Colour {
            colour,
            style: style_if_unfilled,
        },
        (FillSet::Style(style), Fill::Colour { colour, .. }) => Fill::Colour { colour, style },
        (FillSet::Style(_), other) => other,
    }
}
