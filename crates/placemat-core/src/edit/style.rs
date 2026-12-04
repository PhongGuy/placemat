//! Restyling: which style rows each kind takes, and the copy of an element a style pick makes.

use super::Document;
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

/// One row of the style card over several elements.
// The app's contract names the variant `Mixed::Mixed`, which clippy would otherwise refuse.
#[allow(clippy::enum_variant_names)]
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mixed<T> {
    /// Every element that takes the row holds this value.
    Uniform(T),
    /// The elements that take the row differ.
    Mixed,
    /// No element takes the row.
    #[default]
    Absent,
}

impl<T: PartialEq> Mixed<T> {
    /// The row after one more element holding `v`.
    fn and(self, v: T) -> Self {
        match self {
            Mixed::Absent => Mixed::Uniform(v),
            Mixed::Uniform(u) if u == v => Mixed::Uniform(u),
            Mixed::Uniform(_) | Mixed::Mixed => Mixed::Mixed,
        }
    }
}

/// Each row of the style card for a set of elements.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StyleSummary {
    /// Outline colour.
    pub stroke_colour: Mixed<Colour>,
    /// Outline width in tenths.
    pub width: Mixed<u16>,
    /// Hand-drawn wobble in tenths.
    pub roughness: Mixed<u16>,
    /// Dash pattern.
    pub dash: Mixed<Dash>,
    /// A box's fill colour, `None` for an unfilled box.
    pub fill_colour: Mixed<Option<Colour>>,
    /// A filled box's pattern.
    pub fill_style: Mixed<FillStyle>,
    /// Mark at an arrow's `from` end.
    pub start_head: Mixed<Head>,
    /// Mark at an arrow's `to` end.
    pub end_head: Mixed<Head>,
}

/// The style of the selected elements: `Absent` for a row none of them takes, `Mixed` where they
/// differ, `Uniform` otherwise. Selected ids no longer on the board are skipped.
pub fn style_summary(doc: &Document) -> StyleSummary {
    // Fold each element into the rows `takes` gives its kind, so the card and a restyle agree on
    // which rows apply. Values are reported as stored, not snapped to the card's choices.
    let board = doc.board();
    let mut s = StyleSummary::default();
    for e in doc.selection().iter().filter_map(|id| board.get(id)) {
        let t = takes(&e.kind);
        if t.stroke_colour {
            s.stroke_colour = s.stroke_colour.and(e.stroke.colour);
        }
        if t.stroke {
            s.width = s.width.and(e.stroke.width);
        }
        if t.shape_stroke {
            s.roughness = s.roughness.and(e.stroke.roughness);
            s.dash = s.dash.and(e.stroke.dash);
        }
        if t.heads
            && let Kind::Arrow(a) = &e.kind
        {
            s.start_head = s.start_head.and(a.heads.start);
            s.end_head = s.end_head.and(a.heads.end);
        }
        if t.fill
            && let Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) = &e.kind
        {
            match b.fill {
                Fill::Colour { colour, style } => {
                    s.fill_colour = s.fill_colour.and(Some(colour));
                    s.fill_style = s.fill_style.and(style);
                }
                Fill::None => s.fill_colour = s.fill_colour.and(None),
            }
        }
    }
    s
}

/// Which style rows a kind takes: the one applicability table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Takes {
    /// The outline colour.
    pub(crate) stroke_colour: bool,
    /// The outline width.
    pub(crate) stroke: bool,
    /// Roughness and dash: every stroked kind but freedraw, whose ink has neither.
    pub(crate) shape_stroke: bool,
    /// The end marks.
    pub(crate) heads: bool,
    /// The interior fill.
    pub(crate) fill: bool,
}

/// The rows `kind` takes. Exhaustive, so a new kind must state its rows here.
pub(crate) fn takes(kind: &Kind) -> Takes {
    let (stroke, shape_stroke, heads, fill) = match kind {
        Kind::Rect(_) | Kind::Ellipse(_) | Kind::Diamond(_) => (true, true, false, true),
        Kind::Line(_) => (true, true, false, false),
        Kind::Freedraw(_) => (true, false, false, false),
        Kind::Arrow(_) => (true, true, true, false),
        Kind::Text(_) => (false, false, false, false),
    };
    Takes {
        stroke_colour: true,
        stroke,
        shape_stroke,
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
    if t.stroke
        && let Some(w) = p.width
    {
        out.stroke.width = w;
    }
    if t.shape_stroke {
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
