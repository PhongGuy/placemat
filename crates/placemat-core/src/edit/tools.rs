//! The tools dispatcher: the active tool, and which tool owns the gesture in progress.

use super::create::{CreateTool, Style};
use super::{Button, Document, Effect, Handle, Pointer, SelectTool, Selection, handle_at, resize};
use crate::board::{Element, Rng};
use crate::scene::Rect;

/// A tool the user can pick.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolKind {
    /// Selects, moves and marquees.
    #[default]
    Select,
    /// Draws rectangles.
    Rect,
    /// Draws diamonds.
    Diamond,
    /// Draws ellipses.
    Ellipse,
    /// Draws arrows.
    Arrow,
    /// Draws lines.
    Line,
}

/// Routes pointer events to the active tool. At most one gesture runs at a time: its press
/// picks the owner, which then gets every move and the release.
#[derive(Debug)]
pub struct Tools {
    active: ToolKind,
    select: SelectTool,
    create: CreateTool,
    rng: Rng,
    style: Style,
}

impl Tools {
    /// The select tool, drawing new shapes' ids and seeds from `rng` in the default style.
    pub fn new(rng: Rng) -> Self {
        Self {
            active: ToolKind::Select,
            select: SelectTool::default(),
            create: CreateTool::default(),
            rng,
            style: Style::default(),
        }
    }

    /// The tool picked.
    pub fn active(&self) -> ToolKind {
        self.active
    }

    /// Picks `k`. Picking is refused mid-gesture, and a read-only board refuses every
    /// creation tool. A creation tool clears the selection; Select only repaints.
    pub fn set(&mut self, k: ToolKind, doc: &Document) -> Effect {
        if !self.is_idle() || k == self.active {
            return Effect::None;
        }
        if k == ToolKind::Select {
            self.active = k;
            return Effect::Redraw;
        }
        if doc.is_read_only() {
            return Effect::None;
        }
        self.active = k;
        Effect::Select(Selection::default())
    }

    /// Advances the gesture by one event at `zoom` (screen pixels per world unit). A middle
    /// press always pans through the select tool; a committed shape returns to Select.
    pub fn pointer(&mut self, doc: &Document, ev: Pointer, zoom: f64) -> Effect {
        // Moves and releases follow the live gesture; a hover goes to the active tool.
        let to_select = match ev {
            Pointer::Down { .. } if !self.is_idle() => return Effect::None,
            Pointer::Down { button, .. } => match button {
                Button::Left => self.active == ToolKind::Select,
                Button::Middle => true,
            },
            Pointer::Move { .. } | Pointer::Up { .. } => {
                !self.select.is_idle() || (self.create.is_idle() && self.active == ToolKind::Select)
            }
        };
        if to_select {
            return self.select.pointer(doc, ev, zoom);
        }
        let effect = match ev {
            Pointer::Down { at, .. } => {
                self.create
                    .down(doc, at, self.active, &mut self.rng, &self.style)
            }
            Pointer::Move { at, held, shift } => self.create.moved(at, held, shift, zoom),
            Pointer::Up { at, button } => {
                let left = match button {
                    Button::Left => true,
                    Button::Middle => false,
                };
                self.create.up(at, left)
            }
        };
        if matches!(effect, Effect::Commit(_)) {
            self.active = ToolKind::Select;
        }
        effect
    }

    /// Cancels a drawing in progress and keeps its tool; an idle creation tool returns to
    /// Select; otherwise the select tool's escape.
    pub fn escape(&mut self, doc: &Document) -> Effect {
        if !self.create.is_idle() {
            return self.create.cancel();
        }
        if self.active != ToolKind::Select && self.select.is_idle() {
            self.active = ToolKind::Select;
            return Effect::Redraw;
        }
        self.select.escape(doc)
    }

    /// Drops a gesture in progress without committing it, as when the window loses focus.
    /// The active tool and the selection stay; returns `Redraw` when a preview, marquee or
    /// draft was showing. When idle it changes nothing and returns `Effect::None`.
    pub fn abandon(&mut self, _doc: &Document) -> Effect {
        if !self.create.is_idle() {
            return self.create.cancel();
        }
        self.select.escape_gesture()
    }

    /// Whether no gesture is in progress.
    pub fn is_idle(&self) -> bool {
        self.select.is_idle() && self.create.is_idle()
    }

    /// The whole-unit offset to paint the selection at while it is dragged.
    pub fn preview(&self) -> Option<(i32, i32)> {
        self.select.preview()
    }

    /// The marquee in world units, while one is drawn.
    pub fn marquee(&self) -> Option<Rect> {
        self.select.marquee()
    }

    /// The draft while resizing, else the single selected element on a writable board, else
    /// None: the element whose handles show.
    pub fn handle_target<'a>(&'a self, doc: &'a Document) -> Option<&'a Element> {
        self.resizing().or_else(|| resize::target(doc))
    }

    /// The handle a left press at `at` would grab at `zoom`: only the idle select tool grabs
    /// one, so the pointer can promise a resize exactly where a press starts it.
    pub fn press_handle(&self, doc: &Document, at: (f64, f64), zoom: f64) -> Option<Handle> {
        if !self.is_idle() || self.active != ToolKind::Select {
            return None;
        }
        handle_at(resize::target(doc)?, at, zoom)
    }

    /// The draft being resized, once the drag has passed the threshold.
    pub fn resizing(&self) -> Option<&Element> {
        self.select.resizing()
    }

    /// The shape being drawn, once the drag has passed the threshold; `None` otherwise.
    pub fn draft(&self) -> Option<&Element> {
        self.create.draft()
    }
}
