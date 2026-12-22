//! The arguments of `edit_board` as they decode: one flat op object whose `op` names the
//! change, every other field optional, and no key the schema does not have.

use schemars::JsonSchema;
use serde::Deserialize;

use crate::server::no_null_defaults;

/// The arguments of `edit_board`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(transform = no_null_defaults)]
pub(crate) struct EditArgs {
    /// The board, relative to the root with `/` separators.
    #[expect(dead_code, reason = "read by the commit path")]
    pub(crate) path: String,
    /// The `revision` `read_board` gave. When the file no longer has it the call answers `conflict` and changes nothing.
    #[serde(default)]
    #[schemars(with = "String")]
    #[expect(dead_code, reason = "read by the commit path")]
    pub(crate) if_revision: Option<String>,
    /// The changes, applied in order: all of them are saved, or none.
    #[schemars(length(min = 1, max = 200))]
    pub(crate) ops: Vec<Op>,
}

/// One change. `op` decides which of the other fields it takes; one it does not take is refused.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline, transform = no_null_defaults)]
#[expect(dead_code, reason = "read by the field rules")]
pub(crate) struct Op {
    /// `add` (kind, x, y), `connect` (from, to), `move` (ids, dx, dy), `place` (id, x, y), `restyle` (ids and a style field), `label` (id, text) or `delete` (ids).
    pub(crate) op: Verb,
    /// What `add` makes: `rect`, `ellipse`, `diamond`, `text` (needs `content`) or `line` (needs `to`).
    #[serde(default)]
    #[schemars(with = "Shape")]
    pub(crate) kind: Option<Shape>,
    /// The element `place` or `label` changes. On `add` and `connect`, the id to give the new element: 1 to 32 of `A-Z a-z 0-9 _ -`, not yet on the board; one is made when omitted.
    #[serde(default)]
    #[schemars(with = "String")]
    pub(crate) id: Option<String>,
    /// The elements `move`, `restyle` or `delete` changes.
    #[serde(default)]
    #[schemars(with = "Vec<String>", length(min = 1, max = 500))]
    pub(crate) ids: Option<Vec<String>>,
    /// Left edge in board units, as `read_board` gives it; a line's start.
    #[serde(default)]
    #[schemars(with = "i32")]
    pub(crate) x: Option<i32>,
    /// Top edge in board units, as `read_board` gives it; a line's start.
    #[serde(default)]
    #[schemars(with = "i32")]
    pub(crate) y: Option<i32>,
    /// How far `move` goes to the right, in board units.
    #[serde(default)]
    #[schemars(with = "i32")]
    pub(crate) dx: Option<i32>,
    /// How far `move` goes down, in board units.
    #[serde(default)]
    #[schemars(with = "i32")]
    pub(crate) dy: Option<i32>,
    /// Width of a rect, ellipse or diamond. On `add`, give `w` and `h` or neither: without them the box fits its label.
    #[serde(default)]
    #[schemars(with = "i32", range(min = 1))]
    pub(crate) w: Option<i32>,
    /// Height of a rect, ellipse or diamond.
    #[serde(default)]
    #[schemars(with = "i32", range(min = 1))]
    pub(crate) h: Option<i32>,
    /// Where `connect`'s arrow starts.
    #[serde(default)]
    #[schemars(with = "End")]
    pub(crate) from: Option<End>,
    /// Where `connect`'s arrow ends; for `add` with kind `line`, the point the line ends at.
    #[serde(default)]
    #[schemars(with = "End")]
    pub(crate) to: Option<End>,
    /// The text inside a new rect, ellipse or diamond, or along a new arrow.
    #[serde(default)]
    #[schemars(with = "String")]
    pub(crate) label: Option<String>,
    /// The text of a new `text` element.
    #[serde(default)]
    #[schemars(with = "String")]
    pub(crate) content: Option<String>,
    /// What `label` sets: a text's content, or the label of a rect, ellipse, diamond or arrow, where an empty string removes it.
    #[serde(default)]
    #[schemars(with = "String")]
    pub(crate) text: Option<String>,
    /// Outline colour, `#rrggbb` or `#rrggbbaa`.
    #[serde(default)]
    #[schemars(with = "String")]
    pub(crate) stroke_colour: Option<String>,
    /// Fill colour of a rect, ellipse or diamond, `#rrggbb` or `#rrggbbaa`, or `none`.
    #[serde(default)]
    #[schemars(with = "String")]
    pub(crate) fill_colour: Option<String>,
    /// Outline width in board units, to one decimal.
    #[serde(default)]
    #[schemars(with = "f64", range(min = 0, max = 100))]
    pub(crate) width: Option<f64>,
    /// Hand-drawn wobble, to one decimal; 0 is straight.
    #[serde(default)]
    #[schemars(with = "f64", range(min = 0, max = 10))]
    pub(crate) roughness: Option<f64>,
    /// Outline pattern: `solid`, `dashed` or `dotted`.
    #[serde(default)]
    #[schemars(with = "DashWord")]
    pub(crate) dash: Option<DashWord>,
    /// Fill pattern: `hachure` (used when omitted), `cross-hatch`, `solid` or `zigzag`.
    #[serde(default)]
    #[schemars(with = "FillWord")]
    pub(crate) fill_style: Option<FillWord>,
    /// The mark where an arrow starts: `none`, `arrow`, `triangle`, `bar` or `dot`.
    #[serde(default)]
    #[schemars(with = "HeadWord")]
    pub(crate) start_head: Option<HeadWord>,
    /// The mark where an arrow ends: `none`, `arrow`, `triangle`, `bar` or `dot`.
    #[serde(default)]
    #[schemars(with = "HeadWord")]
    pub(crate) end_head: Option<HeadWord>,
}

/// One end of an arrow, or the far end of a line: an element to follow (`id`, and optionally where on it), or a free point (`x` and `y`), never both.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline, transform = no_null_defaults)]
#[expect(dead_code, reason = "read by the field rules")]
pub(crate) struct End {
    /// The rect, ellipse, diamond or text this end follows.
    #[serde(default)]
    #[schemars(with = "String")]
    pub(crate) id: Option<String>,
    /// Where on that element the end sits, as fractions of its width and height from the top left, each 0 to 1. Omitted, the end takes the middle of the side facing the other end.
    #[serde(default)]
    #[schemars(with = "[f64; 2]")]
    pub(crate) anchor: Option<[f64; 2]>,
    /// A free end's position in board units.
    #[serde(default)]
    #[schemars(with = "i32")]
    pub(crate) x: Option<i32>,
    /// A free end's position in board units.
    #[serde(default)]
    #[schemars(with = "i32")]
    pub(crate) y: Option<i32>,
}

// A doc comment on a variant would turn each enum below into `oneOf`, so the words are
// documented on the fields that take them.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum Verb {
    Add,
    Connect,
    Move,
    Place,
    Restyle,
    Label,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum Shape {
    Rect,
    Ellipse,
    Diamond,
    Text,
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum DashWord {
    Solid,
    Dashed,
    Dotted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
#[schemars(inline)]
pub(crate) enum FillWord {
    Hachure,
    CrossHatch,
    Solid,
    Zigzag,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum HeadWord {
    None,
    Arrow,
    Triangle,
    Bar,
    Dot,
}
