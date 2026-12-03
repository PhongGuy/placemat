//! The select tool: world-space pointer events in, [`Effect`]s out. A drag never touches the
//! board while it runs; it holds a preview offset and commits one translate on release.

use super::bind::bind_target;
use super::handle::{Handle, LineEnd, handle_at};
use super::{Document, Edit, Selection, TextTarget, resize};
use crate::board::{ArrowEnd, Element, ElementId, Kind, LimitReached};
use crate::scene::{Rect, TextMeasure};

/// How far, in screen pixels, the pointer must travel from the press before a drag starts.
pub const DRAG_THRESHOLD_PX: f64 = 4.0;

/// How near, in screen pixels, a press must land to an outline to hit it.
pub const HIT_MARGIN_PX: f64 = 4.5;

/// A pointer button the tool reacts to.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// Selects, drags and marquees.
    Left,
    /// Pans.
    Middle,
}

/// A pointer event, with its position in world units.
#[non_exhaustive]
#[derive(Clone, Copy, Debug)]
pub enum Pointer {
    /// A button went down.
    Down {
        /// Where, in world units.
        at: (f64, f64),
        /// Which button.
        button: Button,
        /// Whether Shift was held.
        shift: bool,
        /// The platform no-bind key is held.
        no_bind: bool,
    },
    /// The pointer moved.
    Move {
        /// Where, in world units.
        at: (f64, f64),
        /// Whether the gesture's button is still held; false means its release was lost.
        held: bool,
        /// Whether Shift is held.
        shift: bool,
        /// The platform no-bind key is held.
        no_bind: bool,
    },
    /// A button came up.
    Up {
        /// Where, in world units.
        at: (f64, f64),
        /// Which button.
        button: Button,
    },
}

/// What the caller should do after an event.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Nothing changed.
    None,
    /// The preview or marquee changed; repaint.
    Redraw,
    /// Pan the camera by this many screen pixels so the grabbed point follows the pointer.
    Pan {
        /// Rightward pixels.
        screen_dx: f64,
        /// Downward pixels.
        screen_dy: f64,
    },
    /// Replace the document's selection before the next event.
    Select(Selection),
    /// Apply this edit through [`Document::apply`].
    Commit(Edit),
    /// The gesture could not start because the board is at a limit; tell the user.
    Refused(LimitReached),
    /// Open the text editor on this target; the edit comes from `TextTarget::commit` when it ends.
    EditText(TextTarget),
}

/// Where a gesture stands. Every non-idle state ends on its button's release.
#[derive(Debug, Default)]
enum State {
    #[default]
    Idle,
    /// Pressed on a shape the press just selected; a drag moves the selection.
    PointingShape { start: (f64, f64) },
    /// Pressed inside an already selected element; a click narrows the selection to `hit`.
    PointingSelection {
        start: (f64, f64),
        hit: Option<ElementId>,
        shift: bool,
    },
    /// Pressed on a handle of the one selected element; a drag resizes it.
    PointingHandle {
        id: ElementId,
        handle: Handle,
        start: (f64, f64),
    },
    /// Pressed on empty canvas; a drag draws a marquee, a click clears unless Shift.
    PointingCanvas { start: (f64, f64), shift: bool },
    /// A Shift press deselected a shape, or a drag began on a read-only board; the rest of
    /// the gesture does nothing.
    Ignoring,
    Translating {
        start: (f64, f64),
        offset: (i32, i32),
    },
    Brushing {
        start: (f64, f64),
        end: (f64, f64),
        shift: bool,
    },
    /// Dragging a handle; `draft` is `base` reshaped for the latest pointer, and the board
    /// keeps `base` until the release commits. `shift` and `no_bind` are the last move's.
    Resizing {
        id: ElementId,
        handle: Handle,
        start: (f64, f64),
        shift: bool,
        no_bind: bool,
        base: Box<Element>,
        draft: Box<Element>,
    },
    /// Middle drag; `grabbed` is the world point pressed, which the caller keeps under the
    /// pointer by panning.
    Panning { grabbed: (f64, f64) },
}

/// The select tool's gesture state between pointer events.
#[derive(Debug, Default)]
pub struct SelectTool {
    state: State,
}

impl SelectTool {
    /// Advances the gesture by one event at the given zoom (screen pixels per world unit),
    /// measuring text targets with `m`.
    pub fn pointer(
        &mut self,
        doc: &Document,
        ev: Pointer,
        zoom: f64,
        m: &dyn TextMeasure,
    ) -> Effect {
        match ev {
            Pointer::Down {
                at, button, shift, ..
            } => self.down(doc, at, button, shift, zoom, m),
            Pointer::Move {
                at,
                held,
                shift,
                no_bind,
            } => self.moved(doc, at, held, (shift, no_bind), zoom, m),
            Pointer::Up { at, button } => self.up(doc, at, button, zoom, m),
        }
    }

    /// Cancels the gesture in progress, committing nothing; when idle, clears the selection.
    pub fn escape(&mut self, doc: &Document) -> Effect {
        if self.is_idle() && !doc.selection().is_empty() {
            return Effect::Select(Selection::default());
        }
        self.escape_gesture()
    }

    /// Whether no gesture is in progress.
    pub fn is_idle(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    /// The whole-unit offset to paint the selection at while it is dragged.
    pub fn preview(&self) -> Option<(i32, i32)> {
        if let State::Translating { offset, .. } = self.state {
            Some(offset)
        } else {
            None
        }
    }

    /// The marquee in world units, corners ordered, while one is drawn.
    pub fn marquee(&self) -> Option<Rect> {
        if let State::Brushing { start, end, .. } = self.state {
            Some(spanned(start, end))
        } else {
            None
        }
    }

    /// The element as it will look after the resize in progress, once past the threshold.
    pub fn resizing(&self) -> Option<&Element> {
        if let State::Resizing { draft, .. } = &self.state {
            Some(draft.as_ref())
        } else {
            None
        }
    }

    /// The target of the dragged end while a resize draft holds it bound.
    pub(crate) fn bind_hint(&self) -> Option<&ElementId> {
        let State::Resizing { handle, draft, .. } = &self.state else {
            return None;
        };
        match own_end(draft, *handle)? {
            ArrowEnd::Bound { target, .. } => Some(target),
            ArrowEnd::Free(_) => None,
        }
    }

    fn down(
        &mut self,
        doc: &Document,
        at: (f64, f64),
        button: Button,
        shift: bool,
        zoom: f64,
        m: &dyn TextMeasure,
    ) -> Effect {
        if !self.is_idle() {
            return Effect::None;
        }
        match button {
            Button::Left => {}
            Button::Middle => {
                self.state = State::Panning { grabbed: at };
                return Effect::None;
            }
        }
        // A handle of the selected element wins over everything under it, Shift or not.
        if let Some(e) = resize::target(doc)
            && let Some(handle) = handle_at(e, doc.board(), m, at, zoom)
        {
            self.state = State::PointingHandle {
                id: e.id.clone(),
                handle,
                start: at,
            };
            return Effect::None;
        }
        // A shape under the pointer decides first; otherwise a press inside any selected
        // element's bounds grabs the selection, and anything else is canvas.
        let hit = doc
            .scene()
            .hit(doc.board(), at, HIT_MARGIN_PX / zoom)
            .cloned();
        let selected = doc.selection();
        match hit {
            Some(id) if selected.contains(&id) && shift => {
                self.state = State::Ignoring;
                Effect::Select(selected.iter().filter(|s| **s != id).cloned().collect())
            }
            Some(id) if selected.contains(&id) => {
                self.state = State::PointingSelection {
                    start: at,
                    hit: Some(id),
                    shift,
                };
                Effect::None
            }
            Some(id) => {
                self.state = State::PointingShape { start: at };
                let kept = selected.iter().filter(|_| shift).cloned();
                Effect::Select(kept.chain([id]).collect())
            }
            None if inside_selection(doc, at) => {
                self.state = State::PointingSelection {
                    start: at,
                    hit: None,
                    shift,
                };
                Effect::None
            }
            None => {
                self.state = State::PointingCanvas { start: at, shift };
                Effect::None
            }
        }
    }

    fn moved(
        &mut self,
        doc: &Document,
        at: (f64, f64),
        held: bool,
        (shift, no_bind): (bool, bool),
        zoom: f64,
        m: &dyn TextMeasure,
    ) -> Effect {
        // A move with nothing held means the release went elsewhere: cancel, never commit.
        if !held {
            return self.escape_gesture();
        }
        match &mut self.state {
            State::Idle | State::Ignoring => Effect::None,
            State::PointingShape { start } | State::PointingSelection { start, .. } => {
                let start = *start;
                if !past_threshold(start, at, zoom) {
                    return Effect::None;
                }
                // A read-only board can be selected but not moved, so no preview snaps back.
                if doc.is_read_only() {
                    self.state = State::Ignoring;
                    return Effect::None;
                }
                self.state = State::Translating {
                    start,
                    offset: offset(start, at),
                };
                Effect::Redraw
            }
            State::PointingCanvas { start, shift } => {
                let (start, shift) = (*start, *shift);
                if !past_threshold(start, at, zoom) {
                    return Effect::None;
                }
                self.state = State::Brushing {
                    start,
                    end: at,
                    shift,
                };
                Effect::Redraw
            }
            State::PointingHandle { id, handle, start } => {
                let (handle, start) = (*handle, *start);
                if !past_threshold(start, at, zoom) {
                    return Effect::None;
                }
                let base = doc.board().get(id).cloned();
                let Some((base, draft)) = base.and_then(|b| {
                    let mut d = resize::resized(&b, handle, start, at, shift, doc.board(), m)?;
                    if !no_bind {
                        bound_end(doc, &mut d, handle, at, zoom, m);
                    }
                    Some((b, d))
                }) else {
                    self.state = State::Ignoring;
                    return Effect::None;
                };
                self.state = State::Resizing {
                    id: id.clone(),
                    handle,
                    start,
                    shift,
                    no_bind,
                    base: Box::new(base),
                    draft: Box::new(draft),
                };
                Effect::Redraw
            }
            State::Resizing {
                handle,
                start,
                shift: held_shift,
                no_bind: held_no_bind,
                base,
                draft,
                ..
            } => {
                if let Some(mut d) =
                    resize::resized(base, *handle, *start, at, shift, doc.board(), m)
                {
                    if !no_bind {
                        bound_end(doc, &mut d, *handle, at, zoom, m);
                    }
                    **draft = d;
                }
                *held_shift = shift;
                *held_no_bind = no_bind;
                Effect::Redraw
            }
            State::Translating { start, offset: o } => {
                *o = offset(*start, at);
                Effect::Redraw
            }
            State::Brushing { end, .. } => {
                *end = at;
                Effect::Redraw
            }
            State::Panning { grabbed } => Effect::Pan {
                screen_dx: (at.0 - grabbed.0) * zoom,
                screen_dy: (at.1 - grabbed.1) * zoom,
            },
        }
    }

    fn up(
        &mut self,
        doc: &Document,
        at: (f64, f64),
        button: Button,
        zoom: f64,
        m: &dyn TextMeasure,
    ) -> Effect {
        let own = if matches!(self.state, State::Panning { .. }) {
            Button::Middle
        } else {
            Button::Left
        };
        if self.is_idle() || button != own {
            return Effect::None;
        }
        let selected = doc.selection();
        match std::mem::take(&mut self.state) {
            State::Idle
            | State::Ignoring
            | State::Panning { .. }
            | State::PointingShape { .. }
            | State::PointingHandle { .. } => Effect::None,
            // A click inside the selection narrows it to what is under the pointer.
            State::PointingSelection { hit, shift, .. } => {
                let only: Selection = hit.into_iter().collect();
                if shift || only == *selected {
                    Effect::None
                } else {
                    Effect::Select(only)
                }
            }
            State::PointingCanvas { shift, .. } => {
                if shift || selected.is_empty() {
                    Effect::None
                } else {
                    Effect::Select(Selection::default())
                }
            }
            State::Translating { start, .. } => match offset(start, at) {
                // Back where it started: just drop the preview.
                (0, 0) => Effect::Redraw,
                (dx, dy) => Effect::Commit(Edit::Translate {
                    ids: selected.iter().cloned().collect(),
                    dx,
                    dy,
                }),
            },
            // The release point decides the result, with the Shift and no-bind of the last move.
            State::Resizing {
                id,
                handle,
                start,
                shift,
                no_bind,
                base,
                draft,
            } => {
                let draft = match resize::resized(&base, handle, start, at, shift, doc.board(), m) {
                    Some(mut d) => {
                        if !no_bind {
                            bound_end(doc, &mut d, handle, at, zoom, m);
                        }
                        d
                    }
                    None => *draft,
                };
                match resize::geometry_of(&draft, handle) {
                    Some(geometry) if draft != *base => {
                        Effect::Commit(Edit::Resize { id, geometry })
                    }
                    Some(_) | None => Effect::Redraw,
                }
            }
            State::Brushing { start, shift, .. } => {
                let inside = doc.scene().contained(spanned(start, at)).cloned();
                let kept = selected.iter().filter(|_| shift).cloned();
                let picked: Selection = kept.chain(inside).collect();
                if picked == *selected {
                    Effect::Redraw
                } else {
                    Effect::Select(picked)
                }
            }
        }
    }

    /// Drops the gesture in progress; a visible preview, marquee or resize draft needs a repaint.
    pub(crate) fn escape_gesture(&mut self) -> Effect {
        let was = std::mem::take(&mut self.state);
        if matches!(
            was,
            State::Translating { .. } | State::Brushing { .. } | State::Resizing { .. }
        ) {
            Effect::Redraw
        } else {
            Effect::None
        }
    }
}

/// Binds `draft`'s end under `handle` to [`bind_target`] at `at`, skipping the arrow and its
/// other end's target; leaves it free when nothing is in reach. Arrows only.
fn bound_end(
    doc: &Document,
    draft: &mut Element,
    handle: Handle,
    at: (f64, f64),
    zoom: f64,
    m: &dyn TextMeasure,
) {
    let id = draft.id.clone();
    let Kind::Arrow(a) = &mut draft.kind else {
        return;
    };
    let (own, other) = match resize::line_end(handle) {
        Some(LineEnd::Start) => (&mut a.from, &a.to),
        Some(LineEnd::End) => (&mut a.to, &a.from),
        None => return,
    };
    let mut skip = vec![id];
    if let ArrowEnd::Bound { target, .. } = other {
        skip.push(target.clone());
    }
    if let Some((target, anchor)) = bind_target(doc, at, zoom, &skip, m) {
        *own = ArrowEnd::Bound { target, anchor };
    }
}

/// The arrow end `handle` grabs on `e`; None for anything but an arrow end.
fn own_end(e: &Element, handle: Handle) -> Option<&ArrowEnd> {
    let Kind::Arrow(a) = &e.kind else {
        return None;
    };
    match resize::line_end(handle)? {
        LineEnd::Start => Some(&a.from),
        LineEnd::End => Some(&a.to),
    }
}

/// Whether `at` lies within the scene bounds of any selected element.
fn inside_selection(doc: &Document, (x, y): (f64, f64)) -> bool {
    doc.selection().iter().any(|id| {
        doc.scene()
            .bounds_of(id)
            .is_some_and(|b| b.x0 <= x && x <= b.x1 && b.y0 <= y && y <= b.y1)
    })
}

/// Whether the pointer has travelled the drag threshold in screen pixels.
pub(crate) fn past_threshold(start: (f64, f64), at: (f64, f64), zoom: f64) -> bool {
    (at.0 - start.0).hypot(at.1 - start.1) * zoom >= DRAG_THRESHOLD_PX
}

/// The whole-unit offset from the gesture's start, never summed per move so it cannot drift.
pub(crate) fn offset(start: (f64, f64), at: (f64, f64)) -> (i32, i32) {
    (
        (at.0 - start.0).round() as i32,
        (at.1 - start.1).round() as i32,
    )
}

/// The rectangle two corners span, ordered as [`Rect::new`] expects.
fn spanned(a: (f64, f64), b: (f64, f64)) -> Rect {
    Rect::new(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
}
