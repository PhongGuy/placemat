//! The fields each op takes: which it needs, which it may have, and the rules between them.
//! Values are not looked at here; the op that uses a field checks it.

use super::args::{End, Op, Shape, Verb};
use crate::error::ToolError;

/// Why one op was refused: the `reason` word, the field at fault when one named field is, and
/// the id at fault when it is a well-formed one.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) reason: &'static str,
    pub(crate) field: Option<&'static str>,
    pub(crate) id: Option<String>,
}

impl Refusal {
    /// A refusal no one field is the cause of.
    pub(crate) fn new(reason: &'static str) -> Self {
        Refusal {
            reason,
            field: None,
            id: None,
        }
    }

    /// A refusal that names `field`.
    pub(crate) fn on(reason: &'static str, field: &'static str) -> Self {
        Refusal {
            field: Some(field),
            ..Refusal::new(reason)
        }
    }

    /// The call's answer when op `index` is refused for this.
    pub(crate) fn at(self, index: usize) -> ToolError {
        ToolError::InvalidOp {
            index,
            reason: self.reason,
            field: self.field,
            id: self.id,
        }
    }
}

/// Every field an op can carry besides `op`, in the schema's order: stray fields are named in it.
const FIELDS: [&str; 22] = [
    "kind",
    "id",
    "ids",
    "x",
    "y",
    "dx",
    "dy",
    "w",
    "h",
    "from",
    "to",
    "label",
    "content",
    "text",
    "stroke_colour",
    "fill_colour",
    "width",
    "roughness",
    "dash",
    "fill_style",
    "start_head",
    "end_head",
];

/// Whether `op` carries the field called `name`.
fn has(op: &Op, name: &str) -> bool {
    match name {
        "kind" => op.kind.is_some(),
        "id" => op.id.is_some(),
        "ids" => op.ids.is_some(),
        "x" => op.x.is_some(),
        "y" => op.y.is_some(),
        "dx" => op.dx.is_some(),
        "dy" => op.dy.is_some(),
        "w" => op.w.is_some(),
        "h" => op.h.is_some(),
        "from" => op.from.is_some(),
        "to" => op.to.is_some(),
        "label" => op.label.is_some(),
        "content" => op.content.is_some(),
        "text" => op.text.is_some(),
        "stroke_colour" => op.stroke_colour.is_some(),
        "fill_colour" => op.fill_colour.is_some(),
        "width" => op.width.is_some(),
        "roughness" => op.roughness.is_some(),
        "dash" => op.dash.is_some(),
        "fill_style" => op.fill_style.is_some(),
        "start_head" => op.start_head.is_some(),
        "end_head" => op.end_head.is_some(),
        _ => false,
    }
}

/// The fields `op` needs, in the order a missing one is named, and the fields it may have.
fn row(op: &Op) -> (&'static [&'static str], &'static [&'static str]) {
    match (op.op, op.kind) {
        (Verb::Add, None) => (&["kind"], &[]),
        (Verb::Add, Some(Shape::Rect | Shape::Ellipse | Shape::Diamond)) => (
            &["kind", "x", "y"],
            &[
                "id",
                "w",
                "h",
                "label",
                "stroke_colour",
                "width",
                "roughness",
                "dash",
                "fill_colour",
                "fill_style",
            ],
        ),
        (Verb::Add, Some(Shape::Text)) => {
            (&["kind", "x", "y", "content"], &["id", "stroke_colour"])
        }
        (Verb::Add, Some(Shape::Line)) => (
            &["kind", "x", "y", "to"],
            &["id", "stroke_colour", "width", "roughness", "dash"],
        ),
        (Verb::Connect, _) => (
            &["from", "to"],
            &[
                "id",
                "label",
                "stroke_colour",
                "width",
                "roughness",
                "dash",
                "start_head",
                "end_head",
            ],
        ),
        (Verb::Move, _) => (&["ids", "dx", "dy"], &[]),
        (Verb::Place, _) => (&["id", "x", "y"], &["w", "h"]),
        (Verb::Restyle, _) => (
            &["ids"],
            &[
                "stroke_colour",
                "width",
                "roughness",
                "dash",
                "fill_colour",
                "fill_style",
                "start_head",
                "end_head",
            ],
        ),
        (Verb::Label, _) => (&["id", "text"], &[]),
        (Verb::Delete, _) => (&["ids"], &[]),
    }
}

/// Checks `op` against its row: a required field that is absent is named first, then the
/// first stray one in the schema's order, then the rules between fields.
pub(crate) fn check(op: &Op) -> Result<(), Refusal> {
    let (required, optional) = row(op);
    if let Some(absent) = required.iter().find(|name| !has(op, name)) {
        return Err(Refusal::on("missing_field", absent));
    }
    let taken = |name: &&str| required.contains(name) || optional.contains(name);
    if let Some(stray) = FIELDS.iter().find(|name| has(op, name) && !taken(name)) {
        return Err(Refusal::on("unexpected_field", stray));
    }
    if op.ids.as_ref().is_some_and(Vec::is_empty) {
        return Err(Refusal::on("missing_field", "ids"));
    }
    if op.op == Verb::Restyle && !optional.iter().any(|name| has(op, name)) {
        return Err(Refusal::new("missing_field"));
    }
    if op.op == Verb::Add {
        match (op.w, op.h) {
            (Some(_), None) => return Err(Refusal::on("missing_field", "h")),
            (None, Some(_)) => return Err(Refusal::on("missing_field", "w")),
            _ => {}
        }
    }
    if op.fill_style.is_some() {
        match op.fill_colour.as_deref() {
            None if op.op != Verb::Restyle => {
                return Err(Refusal::on("missing_field", "fill_colour"));
            }
            Some("none") => return Err(Refusal::on("unexpected_field", "fill_style")),
            _ => {}
        }
    }
    if let Some(from) = &op.from {
        end(from, "from")?;
    }
    if let Some(to) = &op.to {
        // A line's far end is a point and follows nothing. Asked first, or an anchor alone would
        // be told to name the element a line cannot take.
        if op.op == Verb::Add && (to.id.is_some() || to.anchor.is_some()) {
            return Err(Refusal::on("unexpected_field", "to"));
        }
        end(to, "to")?;
    }
    Ok(())
}

/// Checks that an end is an element, with an anchor or not, or a whole point, and never both.
/// An anchor alone lacks its element; beside any part of a point it is a stray.
fn end(end: &End, field: &'static str) -> Result<(), Refusal> {
    let point = (end.x.is_some(), end.y.is_some());
    if end.id.is_some() {
        if point != (false, false) {
            return Err(Refusal::on("unexpected_field", field));
        }
        return Ok(());
    }
    if end.anchor.is_some() && point != (false, false) {
        return Err(Refusal::on("unexpected_field", field));
    }
    if point != (true, true) {
        return Err(Refusal::on("missing_field", field));
    }
    Ok(())
}
