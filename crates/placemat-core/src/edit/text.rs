//! Committing an in-place text session: the text an editor opens with, and the one change a
//! `SetText` makes to a free text's content or a box's or arrow's label.

use std::collections::BTreeMap;

use super::history::Change;
use super::{Document, Edit, EditError};
use crate::board::{Board, Element, ElementId, Kind, check_text};
use crate::scene::TextMeasure;

/// The text an editor opens with: a free text's content, a box's or arrow's label ("" when it
/// has none); None for a line or freehand stroke, which hold no text.
pub fn editable_text(e: &Element) -> Option<&str> {
    match &e.kind {
        Kind::Text(t) => Some(&t.content),
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => {
            Some(b.label.as_deref().unwrap_or(""))
        }
        Kind::Arrow(a) => Some(a.label.as_deref().unwrap_or("")),
        Kind::Line(_) | Kind::Freedraw(_) => None,
    }
}

/// Whether normalised `text` counts as empty: blank by `char::is_whitespace`, so a
/// no-break space is blank and a zero-width space is not.
fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// The topmost rectangle, ellipse or diamond whose shape contains `at`, filled or not, edges
/// included; a box with a zero side contains nothing.
pub(crate) fn box_under(board: &Board, (x, y): (f64, f64)) -> Option<&ElementId> {
    let order: Vec<&Element> = board.paint_order().collect();
    order.into_iter().rev().find_map(|e| {
        let (b, inside): (_, fn(f64, f64) -> bool) = match &e.kind {
            Kind::Rect(b) => (b, |u, v| u.abs() <= 1.0 && v.abs() <= 1.0),
            Kind::Ellipse(b) => (b, |u, v| u * u + v * v <= 1.0),
            Kind::Diamond(b) => (b, |u, v| u.abs() + v.abs() <= 1.0),
            Kind::Text(_) | Kind::Arrow(_) | Kind::Line(_) | Kind::Freedraw(_) => return None,
        };
        // Work in the unit square around the centre, so a negative side needs no normalising.
        let (rx, ry) = (f64::from(b.size.w) / 2.0, f64::from(b.size.h) / 2.0);
        if rx == 0.0 || ry == 0.0 {
            return None;
        }
        let (cx, cy) = (f64::from(b.at.x) + rx, f64::from(b.at.y) + ry);
        inside((x - cx) / rx, (y - cy) / ry).then_some(&e.id)
    })
}

/// What an editor session edits.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum TextTarget {
    /// A free text not yet on the board: a draft with its id, seed, paint key, position and
    /// font, and empty content.
    New(Box<Element>),
    /// A text, box or arrow on the board.
    Element(ElementId),
}

impl TextTarget {
    /// The edit a session ending with `text` commits. A new text: None when `text` is blank,
    /// a cap refusal as `EditError::Limit`, else one `Insert` of the draft with the normalised
    /// text as content. An element: `SetText` with `text` as typed, which `apply` checks.
    pub fn commit(&self, text: &str) -> Result<Option<Edit>, EditError> {
        let draft = match self {
            Self::New(draft) => draft,
            Self::Element(id) => {
                let (id, text) = (id.clone(), text.to_owned());
                return Ok(Some(Edit::SetText { id, text }));
            }
        };
        // `Insert` does not check the caps, so a new text is checked here, after normalising.
        let text = crate::text::normalise_newlines(text);
        if is_blank(&text) {
            return Ok(None);
        }
        check_text(&text)?;
        let mut e = (**draft).clone();
        // A draft that is not a text is a caller bug; it commits nothing rather than panic.
        let Kind::Text(t) = &mut e.kind else {
            return Ok(None);
        };
        t.content = text.into_owned();
        Ok(Some(Edit::Insert { elements: vec![e] }))
    }
}

impl Document {
    /// The change `SetText { id, text }` makes, or none; checked before anything is written.
    pub(super) fn texted(
        &self,
        id: &ElementId,
        text: &str,
        m: &dyn TextMeasure,
    ) -> Result<BTreeMap<ElementId, Change>, EditError> {
        let mut changes = BTreeMap::new();
        let Some(e) = self.board.get(id) else {
            return Ok(changes);
        };
        let Some(old) = editable_text(e) else {
            return Ok(changes);
        };
        // Compare after normalising both sides, so text loaded with a lone '\r' or already past
        // the caps commits back as a no-op instead of being rewritten or refused.
        let text = crate::text::normalise_newlines(text);
        // Blank text removes rather than stores: a free text goes as a delete would, and a
        // label line goes even when it reads `label ""`, which `old` cannot tell from no label.
        if is_blank(&text) {
            let mut after = e.clone();
            let label = match &mut after.kind {
                Kind::Text(_) => return Ok(self.deleted(std::slice::from_ref(id), m)),
                Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => &mut b.label,
                Kind::Arrow(a) => &mut a.label,
                Kind::Line(_) | Kind::Freedraw(_) => return Ok(changes),
            };
            if label.take().is_some() {
                let change = Change {
                    before: Some(e.clone()),
                    after: Some(after),
                };
                changes.insert(id.clone(), change);
            }
            return Ok(changes);
        }
        if crate::text::normalise_newlines(old) == text {
            return Ok(changes);
        }
        check_text(&text)?;
        let mut after = e.clone();
        match &mut after.kind {
            Kind::Text(t) => t.content = text.into_owned(),
            Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => {
                b.label = Some(text.into_owned());
            }
            Kind::Arrow(a) => a.label = Some(text.into_owned()),
            Kind::Line(_) | Kind::Freedraw(_) => return Ok(changes),
        }
        let change = Change {
            before: Some(e.clone()),
            after: Some(after),
        };
        changes.insert(id.clone(), change);
        Ok(changes)
    }
}
