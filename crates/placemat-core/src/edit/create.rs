//! Drawing a new shape. A press draws the shape's id, seed and paint key at once, a drag
//! resizes the draft, and the release commits that same draft as one insert.

use super::tool::past_threshold;
use super::{Document, Edit, Effect, ToolKind, snapped};
use crate::board::{Boxed, Element, Fill, Heads, Kind, Point, Rng, Size, Stroke};

/// What a newly drawn shape looks like.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    /// The outline.
    pub stroke: Stroke,
    /// The interior of a box.
    pub fill: Fill,
    /// The marks at an arrow's ends.
    pub heads: Heads,
}

/// Where a drawing stands. Both live states hold the draft the release would commit.
#[derive(Debug, Default)]
enum State {
    #[default]
    Idle,
    /// Pressed; the pointer has not yet travelled the drag threshold.
    Pointing { start: (f64, f64), draft: Element },
    /// Dragging; the draft spans the press and the pointer.
    Drawing { start: (f64, f64), draft: Element },
}

/// The gesture state of the tool that draws shapes.
#[derive(Debug, Default)]
pub(crate) struct CreateTool {
    state: State,
}

impl CreateTool {
    /// Starts a `kind` shape at `at`. A read-only board, a kind this tool cannot draw, or a
    /// gesture already live starts nothing; a board with no paint key left is refused.
    pub(crate) fn down(
        &mut self,
        doc: &Document,
        at: (f64, f64),
        kind: ToolKind,
        rng: &mut Rng,
        style: &Style,
    ) -> Effect {
        if !self.is_idle() || doc.is_read_only() {
            return Effect::None;
        }
        let Some(body) = shape(kind, at, style) else {
            return Effect::None;
        };
        let board = doc.board();
        let (id, seed) = (rng.element_id(board), rng.seed());
        let z = match board.next_z() {
            Ok(z) => z,
            Err(limit) => return Effect::Refused(limit),
        };
        let mut draft = Element::new(id, seed, z, body);
        draft.stroke = style.stroke;
        self.state = State::Pointing { start: at, draft };
        Effect::None
    }

    /// Resizes the draft once the pointer has travelled the drag threshold at `zoom`. A move
    /// with nothing held means the release was lost, so the drawing is dropped.
    pub(crate) fn moved(&mut self, at: (f64, f64), held: bool, zoom: f64) -> Effect {
        if !held {
            return self.cancel();
        }
        match std::mem::take(&mut self.state) {
            State::Idle => Effect::None,
            State::Pointing { start, draft } if !past_threshold(start, at, zoom) => {
                self.state = State::Pointing { start, draft };
                Effect::None
            }
            State::Pointing { start, mut draft } | State::Drawing { start, mut draft } => {
                resize(&mut draft, start, at);
                self.state = State::Drawing { start, draft };
                Effect::Redraw
            }
        }
    }

    /// Ends the drawing on the left button's release: a drag commits the draft, while a click
    /// or a drag that rounds to nothing only drops it.
    pub(crate) fn up(&mut self, at: (f64, f64), left: bool) -> Effect {
        if !left || self.is_idle() {
            return Effect::None;
        }
        match std::mem::take(&mut self.state) {
            State::Drawing { start, mut draft } if snapped(start) != snapped(at) => {
                resize(&mut draft, start, at);
                Effect::Commit(Edit::Insert {
                    elements: vec![draft],
                })
            }
            State::Idle | State::Pointing { .. } | State::Drawing { .. } => Effect::Redraw,
        }
    }

    /// Drops the drawing in progress, committing nothing.
    pub(crate) fn cancel(&mut self) -> Effect {
        match std::mem::take(&mut self.state) {
            State::Idle => Effect::None,
            State::Pointing { .. } | State::Drawing { .. } => Effect::Redraw,
        }
    }

    /// Whether no drawing is in progress.
    pub(crate) fn is_idle(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    /// The shape being drawn, as the release would commit it.
    pub(crate) fn draft(&self) -> Option<&Element> {
        match &self.state {
            State::Idle => None,
            State::Pointing { draft, .. } | State::Drawing { draft, .. } => Some(draft),
        }
    }
}

/// The body of a `kind` shape pressed at `at`, before any drag; `None` for a kind this tool
/// does not draw.
fn shape(kind: ToolKind, at: (f64, f64), style: &Style) -> Option<Kind> {
    let mut b = Boxed::new(snapped(at), Size::new(1, 1));
    b.fill = style.fill;
    match kind {
        ToolKind::Rect => Some(Kind::Rect(b)),
        ToolKind::Ellipse => Some(Kind::Ellipse(b)),
        ToolKind::Diamond => Some(Kind::Diamond(b)),
        ToolKind::Select | ToolKind::Arrow | ToolKind::Line => None,
    }
}

/// Spans the draft between the press and `at`: a box normalises to its top-left corner and a
/// positive size, each side at least one unit.
fn resize(draft: &mut Element, start: (f64, f64), at: (f64, f64)) {
    let (a, b) = (snapped(start), snapped(at));
    match &mut draft.kind {
        Kind::Rect(body) | Kind::Ellipse(body) | Kind::Diamond(body) => {
            body.at = Point::new(a.x.min(b.x), a.y.min(b.y));
            body.size = Size::new((b.x - a.x).abs().max(1), (b.y - a.y).abs().max(1));
        }
        Kind::Line(_) | Kind::Arrow(_) | Kind::Text(_) | Kind::Freedraw(_) => {}
    }
}
