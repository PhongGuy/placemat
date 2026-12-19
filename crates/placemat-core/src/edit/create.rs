//! Drawing a new shape. A press draws the shape's id, seed and paint key at once, a drag
//! reshapes the draft, and the release commits that same draft as one insert.

use super::tool::past_threshold;
use super::{Document, Edit, Effect, ToolKind, bind_target, snapped};
use crate::board::{
    Anchor, Arrow, ArrowEnd, Boxed, Element, ElementId, Fill, Heads, Kind, Path, Point, Rng, Size,
    Stroke,
};
use crate::scene::TextMeasure;

/// What a newly drawn shape looks like.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Style {
    /// The outline.
    pub stroke: Stroke,
    /// The interior of a box.
    pub fill: Fill,
    /// The marks at an arrow's ends.
    pub heads: Heads,
}

/// The side of the box a click draws, and of a box built without a size or a label.
pub const DEFAULT_BOX_SIDE: i32 = 100;

/// The shape an arrow end binds to, and where on its outline.
type Binding = (ElementId, Anchor);

/// What finding a bind target needs: the board, the zoom and the text measure.
#[derive(Clone, Copy)]
pub(crate) struct Reach<'a> {
    pub doc: &'a Document,
    pub zoom: f64,
    pub measure: &'a dyn TextMeasure,
}

impl Reach<'_> {
    /// The binding for an end at `at`, skipping `from`'s target; none while `no_bind` is held.
    fn target(&self, at: (f64, f64), no_bind: bool, from: Option<&Binding>) -> Option<Binding> {
        if no_bind {
            return None;
        }
        let skip: Vec<ElementId> = from.map(|(id, _)| id.clone()).into_iter().collect();
        bind_target(self.doc, at, self.zoom, &skip, self.measure)
    }
}

/// Where a drawing stands. Both live states hold the shape being drawn and the binding the
/// press gave an arrow's start.
#[derive(Debug, Default)]
enum State {
    #[default]
    Idle,
    /// Pressed; the pointer has not yet travelled the drag threshold.
    Pointing {
        start: (f64, f64),
        draft: Element,
        from: Option<Binding>,
    },
    /// Dragging; the draft spans the press and the pointer, constrained while `shift` was
    /// held on the last move, and its end left free while that move's `no_bind` was held.
    Drawing {
        start: (f64, f64),
        draft: Element,
        shift: bool,
        from: Option<Binding>,
        no_bind: bool,
    },
}

/// The gesture state of the tool that draws shapes, and the shape an arrow end would bind to.
#[derive(Debug, Default)]
pub(crate) struct CreateTool {
    state: State,
    hint: Option<ElementId>,
}

impl CreateTool {
    /// Starts a `kind` shape at `at`, an arrow binding its start unless `no_bind`. A read-only
    /// board, a kind this tool cannot draw, or a gesture already live starts nothing; a board
    /// with no paint key left is refused.
    pub(crate) fn down(
        &mut self,
        r: Reach<'_>,
        at: (f64, f64),
        no_bind: bool,
        kind: ToolKind,
        rng: &mut Rng,
        style: &Style,
    ) -> Effect {
        let doc = r.doc;
        if !self.is_idle() || doc.is_read_only() {
            return Effect::None;
        }
        let Some(body) = shape(kind, at, style) else {
            return Effect::None;
        };
        let board = doc.board();
        // The key is checked first so a refused press leaves the rng where it was.
        let z = match board.next_z() {
            Ok(z) => z,
            Err(limit) => return Effect::Refused(limit),
        };
        let (id, seed) = (rng.element_id(board), rng.seed());
        let mut draft = Element::new(id, seed, z, body);
        draft.stroke = style.stroke;
        let from = if kind == ToolKind::Arrow {
            r.target(at, no_bind, None)
        } else {
            None
        };
        self.hint = from.as_ref().map(|(id, _)| id.clone());
        self.state = State::Pointing {
            start: at,
            draft,
            from,
        };
        Effect::None
    }

    /// Reshapes the draft once the pointer has travelled the drag threshold, Shift squaring a
    /// box or snapping a line's angle, and rebinds an arrow's end unless `no_bind`. A move with
    /// nothing held means the release was lost, so the drawing is dropped.
    pub(crate) fn moved(
        &mut self,
        r: Reach<'_>,
        at: (f64, f64),
        held: bool,
        shift: bool,
        no_bind: bool,
    ) -> Effect {
        if !held {
            return self.cancel();
        }
        match std::mem::take(&mut self.state) {
            State::Idle => Effect::None,
            State::Pointing { start, draft, from } if !past_threshold(start, at, r.zoom) => {
                self.state = State::Pointing { start, draft, from };
                Effect::None
            }
            State::Pointing {
                start,
                mut draft,
                from,
            }
            | State::Drawing {
                start,
                mut draft,
                from,
                ..
            } => {
                let to = end_binding(r, &draft, start, at, shift, no_bind, from.as_ref());
                self.hint = to.as_ref().map(|(id, _)| id.clone());
                reshape(&mut draft, start, at, shift, from.as_ref(), to.as_ref());
                self.state = State::Drawing {
                    start,
                    draft,
                    shift,
                    from,
                    no_bind,
                };
                Effect::Redraw
            }
        }
    }

    /// Points the hint at the shape an idle `kind` tool's end would bind to at `at`; only the
    /// Arrow tool on a writable board hints. `Redraw` when the hint changed.
    pub(crate) fn hover(
        &mut self,
        r: Reach<'_>,
        at: (f64, f64),
        no_bind: bool,
        kind: ToolKind,
    ) -> Effect {
        let hint = if kind == ToolKind::Arrow && !r.doc.is_read_only() {
            r.target(at, no_bind, None).map(|(id, _)| id)
        } else {
            None
        };
        if hint == self.hint {
            return Effect::None;
        }
        self.hint = hint;
        Effect::Redraw
    }

    /// The shape an arrow end would bind to now; `None` otherwise.
    pub(crate) fn hint(&self) -> Option<&ElementId> {
        self.hint.as_ref()
    }

    /// Forgets the hint; whether there was one to repaint away.
    pub(crate) fn clear_hint(&mut self) -> bool {
        self.hint.take().is_some()
    }

    /// Ends the drawing on the left button's release, keeping the last move's Shift. A drag
    /// commits the draft; a click commits a default box but no line; a drag that rounds to
    /// nothing only drops the draft.
    pub(crate) fn up(&mut self, r: Reach<'_>, at: (f64, f64), left: bool) -> Effect {
        if !left || self.is_idle() {
            return Effect::None;
        }
        self.hint = None;
        let draft = match std::mem::take(&mut self.state) {
            State::Idle => return Effect::None,
            State::Pointing {
                start, mut draft, ..
            } => {
                if !click_box(&mut draft, start) {
                    return Effect::Redraw;
                }
                draft
            }
            State::Drawing {
                start,
                mut draft,
                shift,
                from,
                no_bind,
            } => {
                if snapped(start) == snapped(end(&draft, start, at, shift)) {
                    return Effect::Redraw;
                }
                let to = end_binding(r, &draft, start, at, shift, no_bind, from.as_ref());
                reshape(&mut draft, start, at, shift, from.as_ref(), to.as_ref());
                draft
            }
        };
        Effect::Commit(Edit::Insert {
            elements: vec![draft],
        })
    }

    /// Drops the drawing in progress, committing nothing.
    pub(crate) fn cancel(&mut self) -> Effect {
        self.hint = None;
        match std::mem::take(&mut self.state) {
            State::Idle => Effect::None,
            State::Pointing { .. } | State::Drawing { .. } => Effect::Redraw,
        }
    }

    /// Whether no drawing is in progress.
    pub(crate) fn is_idle(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    /// The shape being drawn, once the drag has passed the threshold.
    pub(crate) fn draft(&self) -> Option<&Element> {
        match &self.state {
            State::Idle | State::Pointing { .. } => None,
            State::Drawing { draft, .. } => Some(draft),
        }
    }
}

/// The body of a `kind` shape pressed at `at`, before any drag; `None` for a kind this tool
/// does not draw.
pub(crate) fn shape(kind: ToolKind, at: (f64, f64), style: &Style) -> Option<Kind> {
    let p = snapped(at);
    let mut b = Boxed::new(p, Size::new(1, 1));
    b.fill = style.fill;
    match kind {
        ToolKind::Rect => Some(Kind::Rect(b)),
        ToolKind::Ellipse => Some(Kind::Ellipse(b)),
        ToolKind::Diamond => Some(Kind::Diamond(b)),
        ToolKind::Line => Some(Kind::Line(Path::new(p, vec![Point::new(0, 0); 2]))),
        ToolKind::Arrow => {
            let mut a = Arrow::new(ArrowEnd::Free(p), ArrowEnd::Free(p));
            a.heads = style.heads;
            Some(Kind::Arrow(a))
        }
        ToolKind::Select | ToolKind::Text | ToolKind::Pen => None,
    }
}

/// Makes a clicked box the default size centred on the press; `false` for a line or arrow,
/// which a click does not draw.
fn click_box(draft: &mut Element, start: (f64, f64)) -> bool {
    let c = snapped(start);
    match &mut draft.kind {
        Kind::Rect(body) | Kind::Ellipse(body) | Kind::Diamond(body) => {
            let half = DEFAULT_BOX_SIDE / 2;
            body.at = Point::new(c.x - half, c.y - half);
            body.size = Size::new(DEFAULT_BOX_SIDE, DEFAULT_BOX_SIDE);
            true
        }
        Kind::Line(_) | Kind::Arrow(_) | Kind::Text(_) | Kind::Freedraw(_) => false,
    }
}

/// Where the drawing ends for a pointer at `at`: with Shift, a box squares to its larger side
/// from the press corner, a line keeps its length at the nearest fifteen degrees, and a text
/// or freehand end stays at the pointer.
pub(crate) fn end(draft: &Element, start: (f64, f64), at: (f64, f64), shift: bool) -> (f64, f64) {
    let (dx, dy) = (at.0 - start.0, at.1 - start.1);
    if !shift {
        return at;
    }
    match draft.kind {
        Kind::Rect(_) | Kind::Ellipse(_) | Kind::Diamond(_) => {
            let side = dx.abs().max(dy.abs());
            let sign = |v: f64| if v < 0.0 { -1.0 } else { 1.0 };
            (start.0 + sign(dx) * side, start.1 + sign(dy) * side)
        }
        Kind::Text(_) | Kind::Freedraw(_) => at,
        Kind::Line(_) | Kind::Arrow(_) => {
            let step = std::f64::consts::PI / 12.0;
            let angle = (dy.atan2(dx) / step).round() * step;
            let length = dx.hypot(dy);
            (
                start.0 + length * angle.cos(),
                start.1 + length * angle.sin(),
            )
        }
    }
}

/// The binding of an arrow draft's end for a pointer at `at`, found at the end Shift
/// constrains it to; `None` for any other shape.
fn end_binding(
    r: Reach<'_>,
    draft: &Element,
    start: (f64, f64),
    at: (f64, f64),
    shift: bool,
    no_bind: bool,
    from: Option<&Binding>,
) -> Option<Binding> {
    let Kind::Arrow(_) = draft.kind else {
        return None;
    };
    r.target(end(draft, start, at, shift), no_bind, from)
}

/// Spans the draft between the press and the pointer at `at`, derived afresh from both so
/// Shift toggles without drift. A box normalises to its top-left corner and a positive size,
/// each side at least one unit; a line runs from the press in tenths of a unit; an arrow end
/// with a binding is bound rather than free.
fn reshape(
    draft: &mut Element,
    start: (f64, f64),
    at: (f64, f64),
    shift: bool,
    from: Option<&Binding>,
    to: Option<&Binding>,
) {
    let a = snapped(start);
    let b = if shift {
        // Rounding the constrained offset rather than the end keeps a box square and a line on
        // its angle whatever fraction the press has.
        let e = end(draft, start, at, true);
        let offset = snapped((e.0 - start.0, e.1 - start.1));
        snapped((
            f64::from(a.x) + f64::from(offset.x),
            f64::from(a.y) + f64::from(offset.y),
        ))
    } else {
        snapped(at)
    };
    match &mut draft.kind {
        Kind::Rect(body) | Kind::Ellipse(body) | Kind::Diamond(body) => {
            body.at = Point::new(a.x.min(b.x), a.y.min(b.y));
            body.size = Size::new((b.x - a.x).abs().max(1), (b.y - a.y).abs().max(1));
        }
        Kind::Line(path) => {
            path.at = a;
            path.points = vec![
                Point::new(0, 0),
                Point::new((b.x - a.x) * 10, (b.y - a.y) * 10),
            ];
        }
        Kind::Arrow(arrow) => {
            let bound = |b: Option<&Binding>, p: Point| match b {
                Some((target, anchor)) => ArrowEnd::Bound {
                    target: target.clone(),
                    anchor: *anchor,
                },
                None => ArrowEnd::Free(p),
            };
            arrow.from = bound(from, a);
            arrow.to = bound(to, b);
        }
        Kind::Text(_) | Kind::Freedraw(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::end;
    use crate::board::{Element, ElementId, Kind, Path, Point, Seed, Text, ZKey};

    fn element(kind: Kind) -> Element {
        Element::new(
            ElementId::new("t").unwrap(),
            Seed::new(1).unwrap(),
            ZKey::new("a1").unwrap(),
            kind,
        )
    }

    #[test]
    fn shift_leaves_a_text_or_freehand_end_at_the_pointer() {
        let origin = Point::new(0, 0);
        for kind in [
            Kind::Text(Text::new(origin, "note".to_owned())),
            Kind::Freedraw(Path::new(origin, vec![origin; 2])),
        ] {
            let draft = element(kind);
            assert_eq!(end(&draft, (0.0, 0.0), (100.0, 30.0), true), (100.0, 30.0));
        }
    }
}
