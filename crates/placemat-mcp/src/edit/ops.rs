//! The ops applied to a board in memory, each against the board the ones before it left. The
//! core builds and checks every element; this module adds the caller's words: which field is at
//! fault, and whether an id is taken.

use placemat_core::board::{
    Anchor, ArrowEnd, Board, Colour, Dash, Element, ElementId, Fill, FillStyle, Head, Limit,
    LimitReached, Loaded, Point, Rng, Size,
};
use placemat_core::edit::{
    Batch, BoxShape, Edit, EditError, NewElement, NewElementError, NewStyle, facing_anchor,
    facing_anchors, new_element,
};
use placemat_core::font::BundledMeasure;
use placemat_core::text::{self, Piece};

use super::args::{DashWord, End, FillWord, HeadWord, Op, Shape, Verb};
use super::fields::{self, Refusal};
use crate::error::ToolError;
use crate::slot::Failed;

/// A loaded board after every op of a call.
#[derive(Debug)]
pub(crate) struct Edited {
    /// The board as edited.
    pub(crate) batch: Batch,
    /// One entry per op: the id of the element it made, if it made one.
    pub(crate) ids: Vec<Option<String>>,
    /// Whether any op changed an element.
    pub(crate) changed: bool,
}

/// Why one op was not applied, before the op's index is known.
enum Fault {
    /// The op broke a rule a caller can fix.
    Op(Refusal),
    /// The edit would break the board limit of this name.
    Limit(&'static str),
    /// Something this server has no word for.
    Internal,
}

impl From<Refusal> for Fault {
    fn from(refusal: Refusal) -> Self {
        Fault::Op(refusal)
    }
}

impl From<LimitReached> for Fault {
    // A value outside its format is the caller's to fix; any other limit is the board's.
    fn from(reached: LimitReached) -> Self {
        if reached.limit == Limit::Range {
            Refusal::new("out_of_range").into()
        } else {
            Fault::Limit(reached.limit.as_str())
        }
    }
}

impl From<NewElementError> for Fault {
    fn from(error: NewElementError) -> Self {
        match error {
            NewElementError::Blank => Refusal::new("blank_text").into(),
            NewElementError::Empty => Refusal::new("no_extent").into(),
            NewElementError::Unbindable => Refusal::new("unbindable").into(),
            NewElementError::Limit(reached) => reached.into(),
            _ => Fault::Internal,
        }
    }
}

impl From<EditError> for Fault {
    fn from(error: EditError) -> Self {
        match error {
            EditError::OutOfRange { .. } => Refusal::new("out_of_range").into(),
            EditError::Exists { id } => taken(id.as_str()).into(),
            EditError::Unbindable => Refusal::new("unbindable").into(),
            EditError::Limit(reached) => reached.into(),
            EditError::ReadOnly | _ => Fault::Internal,
        }
    }
}

impl Fault {
    /// The call's answer when op `index` failed for this.
    fn at(self, index: usize) -> Failed {
        Failed::Tool(match self {
            Fault::Op(refusal) => refusal.at(index),
            Fault::Limit(limit) => ToolError::Limit {
                limit,
                index: Some(index),
            },
            Fault::Internal => ToolError::Internal,
        })
    }
}

/// Applies `ops` to `loaded` in order, each against the board the ones before it left. `stop`
/// is asked before each op; the first op that is refused ends the call under its index.
pub(crate) fn apply_all(
    loaded: Loaded,
    ops: &[Op],
    stop: &dyn Fn() -> bool,
) -> Result<Edited, Failed> {
    let mut batch = Batch::new(loaded);
    let mut rng = Rng::from_entropy();
    let mut ids = Vec::with_capacity(ops.len());
    let mut changed = false;
    for (index, op) in ops.iter().enumerate() {
        if stop() {
            return Err(Failed::Stopped);
        }
        let (made, did) = fields::check(op)
            .map_err(Fault::from)
            .and_then(|()| apply(&mut batch, &mut rng, op))
            .map_err(|fault| fault.at(index))?;
        ids.push(made);
        changed |= did;
    }
    Ok(Edited {
        batch,
        ids,
        changed,
    })
}

/// Applies one op that passed the field rules: the id it made, and whether anything changed.
fn apply(batch: &mut Batch, rng: &mut Rng, op: &Op) -> Result<(Option<String>, bool), Fault> {
    match op.op {
        Verb::Add => add(batch, rng, op),
        Verb::Connect => connect(batch, rng, op),
        Verb::Move | Verb::Place | Verb::Restyle | Verb::Label | Verb::Delete => {
            Err(Fault::Internal)
        }
    }
}

/// Makes the element `op` describes and inserts it, under the caller's id when one is given.
fn add(batch: &mut Batch, rng: &mut Rng, op: &Op) -> Result<(Option<String>, bool), Fault> {
    let wanted = op.id.as_deref().map(|id| fresh_id(batch, id)).transpose()?;
    let at = Point::new(need(op.x, "x")?, need(op.y, "y")?);
    let style = new_style(op)?;
    let spec = match need(op.kind, "kind")? {
        Shape::Rect => boxed(BoxShape::Rect, at, op)?,
        Shape::Ellipse => boxed(BoxShape::Ellipse, at, op)?,
        Shape::Diamond => boxed(BoxShape::Diamond, at, op)?,
        Shape::Text => {
            let content = typed(need(op.content.as_deref(), "content")?, "content")?;
            // The core refuses a blank text too, but cannot name the field.
            if content.trim().is_empty() {
                return Err(Refusal::on("blank_text", "content").into());
            }
            NewElement::Text { at, content }
        }
        Shape::Line => {
            let to = need(op.to.as_ref(), "to")?;
            let to = Point::new(need(to.x, "to")?, need(to.y, "to")?);
            NewElement::Line { from: at, to }
        }
    };
    insert(batch, rng, spec, &style, wanted)
}

/// Builds `spec` against the board as it stands and inserts it, under `wanted` when given.
fn insert(
    batch: &mut Batch,
    rng: &mut Rng,
    spec: NewElement,
    style: &NewStyle,
    wanted: Option<ElementId>,
) -> Result<(Option<String>, bool), Fault> {
    let mut element = new_element(batch.board(), rng, spec, style, &BundledMeasure)?;
    if let Some(id) = wanted {
        element.id = id;
    }
    let made = element.id.as_str().to_owned();
    let changed = batch.apply(
        Edit::Insert {
            elements: vec![element],
        },
        &BundledMeasure,
    )?;
    Ok((Some(made), changed))
}

/// One end of a new arrow as the caller gave it, its target looked up.
enum Side<'a> {
    Bound(&'a Element, Option<Anchor>),
    Free(Point),
}

/// Makes the arrow `op` describes. A bound end without an anchor takes the middle of the
/// side facing the other end; which kinds may hold an arrow is the core's to say.
fn connect(batch: &mut Batch, rng: &mut Rng, op: &Op) -> Result<(Option<String>, bool), Fault> {
    let wanted = op.id.as_deref().map(|id| fresh_id(batch, id)).transpose()?;
    let style = new_style(op)?;
    let label = op.label.as_deref().map(|l| typed(l, "label")).transpose()?;
    let board = batch.board();
    let from = side(board, need(op.from.as_ref(), "from")?, "from")?;
    let to = side(board, need(op.to.as_ref(), "to")?, "to")?;
    let m = &BundledMeasure;
    let unbindable = || Fault::Op(Refusal::new("unbindable"));
    // Each end is worked out against the other as the caller gave it, so a given anchor on
    // one end does not change which side the other end faces.
    let bound = |e: &Element, anchor: Option<Anchor>, facing: &dyn Fn() -> Option<Anchor>| {
        let anchor = anchor.or_else(facing).ok_or_else(unbindable)?;
        Ok::<_, Fault>(ArrowEnd::Bound {
            target: e.id.clone(),
            anchor,
        })
    };
    let (start, end) = match (&from, &to) {
        (Side::Bound(a, fa), Side::Bound(b, fb)) => (
            bound(a, *fa, &|| facing_anchors(a, b, m).map(|pair| pair.0))?,
            bound(b, *fb, &|| facing_anchors(a, b, m).map(|pair| pair.1))?,
        ),
        (Side::Bound(a, fa), Side::Free(p)) => (
            bound(a, *fa, &|| facing_anchor(a, *p, m))?,
            ArrowEnd::Free(*p),
        ),
        (Side::Free(p), Side::Bound(b, fb)) => (
            ArrowEnd::Free(*p),
            bound(b, *fb, &|| facing_anchor(b, *p, m))?,
        ),
        (Side::Free(p), Side::Free(q)) => (ArrowEnd::Free(*p), ArrowEnd::Free(*q)),
    };
    let spec = NewElement::Arrow {
        from: start,
        to: end,
        label,
    };
    insert(batch, rng, spec, &style, wanted)
}

/// The end the caller gave on `field`: an element on the board with its anchor checked, or a
/// free point.
fn side<'a>(board: &'a Board, end: &End, field: &'static str) -> Result<Side<'a>, Fault> {
    let Some(id) = end.id.as_deref() else {
        let point = Point::new(need(end.x, field)?, need(end.y, field)?);
        return Ok(Side::Free(point));
    };
    let parsed = ElementId::new(id);
    let Some(target) = parsed.as_ref().and_then(|parsed| board.get(parsed)) else {
        return Err(Refusal {
            id: parsed.map(|_| id.to_owned()),
            ..Refusal::on("unknown_id", field)
        }
        .into());
    };
    let anchor = end.anchor.map(|xy| anchor(xy, field)).transpose()?;
    Ok(Side::Bound(target, anchor))
}

/// Fractions of a box from its top left, each 0 to 1, as the board stores them.
fn anchor([x, y]: [f64; 2], field: &'static str) -> Result<Anchor, Fault> {
    let part = |f: f64| {
        if !(0.0..=1.0).contains(&f) {
            return Err(Fault::Op(Refusal::on("out_of_range", field)));
        }
        // In 0 to 1, so at most 10000: the cast cannot truncate.
        Ok((f * 10_000.0).round() as u16)
    };
    Ok(Anchor::new(part(x)?, part(y)?))
}

/// A new box at `at`, sized by `w` and `h` when the op gives them, else fitted to its label.
fn boxed(shape: BoxShape, at: Point, op: &Op) -> Result<NewElement, Fault> {
    let size = match (op.w, op.h) {
        (Some(w), Some(h)) => Some(Size::new(extent(w, "w")?, extent(h, "h")?)),
        _ => None,
    };
    let label = op.label.as_deref().map(|l| typed(l, "label")).transpose()?;
    Ok(NewElement::Box {
        shape,
        at,
        size,
        label,
    })
}

/// The caller's id for a new element: well formed, and held by nothing on the board, an
/// element or a node this build does not understand.
fn fresh_id(batch: &Batch, id: &str) -> Result<ElementId, Fault> {
    let parsed = ElementId::new(id).ok_or(Refusal::on("bad_id", "id"))?;
    if batch.board().contains_id(id) {
        return Err(taken(id).into());
    }
    Ok(parsed)
}

/// `id_taken` on `id`, echoing the id.
fn taken(id: &str) -> Refusal {
    Refusal {
        id: Some(id.to_owned()),
        ..Refusal::on("id_taken", "id")
    }
}

/// A field the field rules proved present; `missing_field` should it ever not be.
fn need<T>(value: Option<T>, field: &'static str) -> Result<T, Fault> {
    value.ok_or(Fault::Op(Refusal::on("missing_field", field)))
}

/// A box side, which must be at least 1.
fn extent(side: i32, field: &'static str) -> Result<i32, Fault> {
    if side < 1 {
        return Err(Refusal::on("no_extent", field).into());
    }
    Ok(side)
}

/// Text from the caller as the core will store it: line endings normalised first, so that
/// only they pass, and any other hidden character refused on `field`.
fn typed(given: &str, field: &'static str) -> Result<String, Fault> {
    let text = text::normalise_newlines(given).into_owned();
    if text::pieces(&text).any(|piece| matches!(piece, Piece::Hidden(_))) {
        return Err(Refusal::on("hidden_text", field).into());
    }
    Ok(text)
}

/// The style of a new element: the default, with each style field the op gives over it.
fn new_style(op: &Op) -> Result<NewStyle, Fault> {
    let mut style = NewStyle::default();
    if let Some(given) = &op.stroke_colour {
        style.stroke.colour = colour(given, "stroke_colour")?;
    }
    if let Some(width) = op.width {
        style.stroke.width = tenths(width, 100.0, "width")?;
    }
    if let Some(roughness) = op.roughness {
        style.stroke.roughness = tenths(roughness, 10.0, "roughness")?;
    }
    if let Some(word) = op.dash {
        style.stroke.dash = dash(word);
    }
    if let Some(word) = op.start_head {
        style.heads.start = head(word);
    }
    if let Some(word) = op.end_head {
        style.heads.end = head(word);
    }
    if let Some(given) = op.fill_colour.as_deref()
        && given != "none"
    {
        style.fill = Fill::Colour {
            colour: colour(given, "fill_colour")?,
            style: op.fill_style.map_or(FillStyle::Hachure, fill_style),
        };
    }
    Ok(style)
}

/// `#rrggbb` or `#rrggbbaa`, else `bad_colour` on `field`.
fn colour(given: &str, field: &'static str) -> Result<Colour, Fault> {
    Colour::parse(given).ok_or(Fault::Op(Refusal::on("bad_colour", field)))
}

/// A number in `0..=max` as the board stores it, in tenths; else `out_of_range` on `field`.
fn tenths(value: f64, max: f64, field: &'static str) -> Result<u16, Fault> {
    if !(0.0..=max).contains(&value) {
        return Err(Refusal::on("out_of_range", field).into());
    }
    // In range, so at most 1000 tenths: the cast cannot truncate.
    Ok((value * 10.0).round() as u16)
}

fn dash(word: DashWord) -> Dash {
    match word {
        DashWord::Solid => Dash::Solid,
        DashWord::Dashed => Dash::Dashed,
        DashWord::Dotted => Dash::Dotted,
    }
}

fn fill_style(word: FillWord) -> FillStyle {
    match word {
        FillWord::Hachure => FillStyle::Hachure,
        FillWord::CrossHatch => FillStyle::CrossHatch,
        FillWord::Solid => FillStyle::Solid,
        FillWord::Zigzag => FillStyle::Zigzag,
    }
}

fn head(word: HeadWord) -> Head {
    match word {
        HeadWord::None => Head::None,
        HeadWord::Arrow => Head::Arrow,
        HeadWord::Triangle => Head::Triangle,
        HeadWord::Bar => Head::Bar,
        HeadWord::Dot => Head::Dot,
    }
}
