//! Restyling: which style rows each kind takes, and the copy of an element a style pick makes.

use crate::board::{Colour, Dash, Element, Head, Kind};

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
}

/// The rows `kind` takes. Exhaustive, so a new kind must state its rows here.
pub(crate) fn takes(kind: &Kind) -> Takes {
    let (stroke, heads) = match kind {
        Kind::Rect(_) | Kind::Ellipse(_) | Kind::Diamond(_) => (true, false),
        Kind::Line(_) | Kind::Freedraw(_) => (true, false),
        Kind::Arrow(_) => (true, true),
        Kind::Text(_) => (false, false),
    };
    Takes {
        stroke_colour: true,
        stroke,
        heads,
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
    out
}
