//! The ops applied to a board in memory, each against the board the ones before it left. The
//! core builds and checks every element; this module adds the caller's words: which field is at
//! fault, and whether an id is taken.

use placemat_core::board::{
    Anchor, ArrowEnd, Board, Colour, Dash, Element, ElementId, Fill, FillStyle, Head, Kind, Limit,
    LimitReached, Loaded, Point, Rng, Size,
};
use placemat_core::edit::{
    Batch, BoxShape, Edit, EditError, FillSet, Geometry, NewElement, NewElementError, NewStyle,
    StylePatch, Takes, facing_anchor, facing_anchors, new_element, takes,
};
use placemat_core::font::BundledMeasure;
use placemat_core::scene::Scene;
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
        Verb::Place => place(batch, op).map(|did| (None, did)),
        Verb::Restyle => restyle(batch, op).map(|did| (None, did)),
        Verb::Move => shift(batch, op).map(|did| (None, did)),
        Verb::Label => label(batch, op).map(|did| (None, did)),
        Verb::Delete => delete(batch, op).map(|did| (None, did)),
    }
}

/// Moves every element of `ids` by `dx`, `dy`; the core frees or carries the bound arrows.
fn shift(batch: &mut Batch, op: &Op) -> Result<bool, Fault> {
    let ids = listed(batch.board(), op)?;
    let (dx, dy) = (need(op.dx, "dx")?, need(op.dy, "dy")?);
    Ok(batch.apply(Edit::Translate { ids, dx, dy }, &BundledMeasure)?)
}

/// Sets a free text's content or a box's or arrow's label. A blank free text is refused,
/// since the core would delete it and that is `delete`'s to ask for.
fn label(batch: &mut Batch, op: &Op) -> Result<bool, Fault> {
    let element = known(batch.board(), need(op.id.as_deref(), "id")?, "id")?;
    let free = match &element.kind {
        Kind::Text(_) => true,
        Kind::Rect(_) | Kind::Ellipse(_) | Kind::Diamond(_) | Kind::Arrow(_) => false,
        Kind::Line(_) | Kind::Freedraw(_) | _ => {
            return Err(Refusal::on("wrong_kind", "id").into());
        }
    };
    let id = element.id.clone();
    let text = typed(need(op.text.as_deref(), "text")?, "text")?;
    if free && text.trim().is_empty() {
        return Err(Refusal::on("blank_text", "text").into());
    }
    Ok(batch.apply(Edit::SetText { id, text }, &BundledMeasure)?)
}

/// Removes every element of `ids`; the core frees the arrows bound to them.
fn delete(batch: &mut Batch, op: &Op) -> Result<bool, Fault> {
    let ids = listed(batch.board(), op)?;
    Ok(batch.apply(Edit::Delete { ids }, &BundledMeasure)?)
}

/// Puts element `id` with its top left where `read_board` prints it: a box by its stored
/// corner, resized by a given `w` or `h`; anything else moved by its painted bounds.
fn place(batch: &mut Batch, op: &Op) -> Result<bool, Fault> {
    let id = need(op.id.as_deref(), "id")?;
    let element = known(batch.board(), id, "id")?;
    let (x, y) = (need(op.x, "x")?, need(op.y, "y")?);
    let edit = match &element.kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => {
            // An absent side keeps the stored one, even a hand-edited negative one.
            let w = op.w.map_or(Ok(b.size.w), |w| extent(w, "w"))?;
            let h = op.h.map_or(Ok(b.size.h), |h| extent(h, "h"))?;
            Edit::Resize {
                id: element.id.clone(),
                geometry: Geometry::Box {
                    at: Point::new(x, y),
                    size: Size::new(w, h),
                },
            }
        }
        Kind::Text(_) | Kind::Line(_) | Kind::Freedraw(_) => {
            if op.w.is_some() {
                return Err(Refusal::on("unexpected_field", "w").into());
            }
            if op.h.is_some() {
                return Err(Refusal::on("unexpected_field", "h").into());
            }
            // The painted box, not the stored origin, is what `read_board` reports.
            let bounds = Scene::draft(element, batch.board(), &BundledMeasure).bounds;
            Edit::Translate {
                ids: vec![element.id.clone()],
                dx: offset(x, bounds.x0)?,
                dy: offset(y, bounds.y0)?,
            }
        }
        Kind::Arrow(_) | _ => return Err(Refusal::on("wrong_kind", "id").into()),
    };
    Ok(batch.apply(edit, &BundledMeasure)?)
}

/// How far an edge at `from` moves to reach `to` once floored as `read_board` floors it.
fn offset(to: i32, from: f64) -> Result<i32, Fault> {
    // A board coordinate is bounded far inside i64; the checked steps answer anything else.
    let delta = i64::from(to).checked_sub(from.floor() as i64);
    delta
        .and_then(|d| i32::try_from(d).ok())
        .ok_or_else(|| Refusal::new("out_of_range").into())
}

/// Writes the op's style fields into every element of `ids` whose kind takes them. A field
/// that suits none of them is refused, once the ids and the values have passed.
fn restyle(batch: &mut Batch, op: &Op) -> Result<bool, Fault> {
    let ids = listed(batch.board(), op)?;
    let mut patch = StylePatch::default();
    if let Some(given) = &op.stroke_colour {
        patch.stroke_colour = Some(colour(given, "stroke_colour")?);
    }
    if let Some(width) = op.width {
        patch.width = Some(tenths(width, 100.0, "width")?);
    }
    if let Some(roughness) = op.roughness {
        patch.roughness = Some(tenths(roughness, 10.0, "roughness")?);
    }
    patch.dash = op.dash.map(dash);
    patch.start_head = op.start_head.map(head);
    patch.end_head = op.end_head.map(head);
    let style = op.fill_style.map(fill_style);
    // A colour with a pattern needs two patches: the core's colour patch keeps a filled box's
    // pattern, so the pattern follows on its own.
    let mut then = None;
    patch.fill = match op.fill_colour.as_deref() {
        Some("none") => Some(FillSet::None),
        Some(given) => {
            then = style;
            Some(FillSet::Colour {
                colour: colour(given, "fill_colour")?,
                style_if_unfilled: style.unwrap_or(FillStyle::Hachure),
            })
        }
        None => style.map(FillSet::Style),
    };
    suits(batch.board(), &ids, op)?;
    let mut changed = batch.apply(
        Edit::Style {
            ids: ids.clone(),
            patch,
        },
        &BundledMeasure,
    )?;
    if let Some(style) = then {
        let mut patch = StylePatch::default();
        patch.fill = Some(FillSet::Style(style));
        changed |= batch.apply(Edit::Style { ids, patch }, &BundledMeasure)?;
    }
    Ok(changed)
}

/// Checks that each style field of `op` has an element among `ids` to land on, in the schema's
/// order: `unexpected_field` when no listed kind takes it, `missing_field` on `fill_colour` for
/// a pattern alone when no listed box is filled.
fn suits(board: &Board, ids: &[ElementId], op: &Op) -> Result<(), Refusal> {
    /// A field's name, whether the op gives it, and whether a kind takes it.
    type Row = (&'static str, bool, fn(Takes) -> bool);
    let rows: [Row; 8] = [
        ("stroke_colour", op.stroke_colour.is_some(), |t| {
            t.stroke_colour
        }),
        ("fill_colour", op.fill_colour.is_some(), |t| t.fill),
        ("width", op.width.is_some(), |t| t.stroke),
        ("roughness", op.roughness.is_some(), |t| t.shape_stroke),
        ("dash", op.dash.is_some(), |t| t.shape_stroke),
        ("fill_style", op.fill_style.is_some(), |t| t.fill),
        ("start_head", op.start_head.is_some(), |t| t.heads),
        ("end_head", op.end_head.is_some(), |t| t.heads),
    ];
    let elements = || ids.iter().filter_map(|id| board.get(id));
    for (field, given, suited) in rows {
        if !given {
            continue;
        }
        if !elements().any(|e| suited(takes(&e.kind))) {
            return Err(Refusal::on("unexpected_field", field));
        }
        // A pattern needs a colour to draw in: the op's own, or one a listed box already has.
        if field == "fill_style" && op.fill_colour.is_none() && !elements().any(is_filled) {
            return Err(Refusal::on("missing_field", "fill_colour"));
        }
    }
    Ok(())
}

/// Whether `element` is a box with a fill.
fn is_filled(element: &Element) -> bool {
    if let Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) = &element.kind {
        matches!(b.fill, Fill::Colour { .. })
    } else {
        false
    }
}

/// The op's `ids`, every one on the board, else `unknown_id` on `ids` for the first that is not.
fn listed(board: &Board, op: &Op) -> Result<Vec<ElementId>, Fault> {
    need(op.ids.as_deref(), "ids")?
        .iter()
        .map(|id| Ok(known(board, id, "ids")?.id.clone()))
        .collect()
}

/// The element `id` names on the board, else `unknown_id` on `field`, echoing a well-formed id.
fn known<'a>(board: &'a Board, id: &str, field: &'static str) -> Result<&'a Element, Fault> {
    let parsed = ElementId::new(id);
    parsed
        .as_ref()
        .and_then(|parsed| board.get(parsed))
        .ok_or_else(|| {
            Refusal {
                id: parsed.as_ref().map(|_| id.to_owned()),
                ..Refusal::on("unknown_id", field)
            }
            .into()
        })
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
    let bound = |e: &Element, anchor: Option<Anchor>| {
        Ok::<_, Fault>(ArrowEnd::Bound {
            target: e.id.clone(),
            anchor: anchor.ok_or_else(unbindable)?,
        })
    };
    let (start, end) = match (&from, &to) {
        (Side::Bound(a, fa), Side::Bound(b, fb)) => {
            // One pair answers for both ends; with both anchors given there is nothing to ask.
            let pair = if fa.is_some() && fb.is_some() {
                None
            } else {
                facing_anchors(a, b, m)
            };
            (
                bound(a, fa.or(pair.map(|pair| pair.0)))?,
                bound(b, fb.or(pair.map(|pair| pair.1)))?,
            )
        }
        (Side::Bound(a, fa), Side::Free(p)) => (
            bound(a, fa.or_else(|| facing_anchor(a, *p, m)))?,
            ArrowEnd::Free(*p),
        ),
        (Side::Free(p), Side::Bound(b, fb)) => (
            ArrowEnd::Free(*p),
            bound(b, fb.or_else(|| facing_anchor(b, *p, m)))?,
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
    let target = known(board, id, field)?;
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
/// element or a node this build does not understand. The core checks again on insert, so that
/// nothing is silently replaced; the check here puts `id_taken` ahead of the op's later errors.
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
