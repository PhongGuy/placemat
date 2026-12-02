//! The tools dispatcher: the active tool, and which tool owns the gesture in progress.

use super::create::{self, CreateTool, Reach, Style};
use super::style::{self, FillSet, Mixed, StylePatch, StyleSummary};
use super::{Button, Document, Effect, Handle, Pointer, SelectTool, Selection, handle_at, resize};
use crate::board::{Element, ElementId, Fill, FillStyle, Rng};
use crate::scene::{Rect, TextMeasure};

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
    /// The fill style the next colour pick gives an unfilled default.
    fill_style: FillStyle,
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
            fill_style: FillStyle::Hachure,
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
        self.create.clear_hint();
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

    /// Advances the gesture by one event at `zoom` (screen pixels per world unit), measuring
    /// text targets with `m`. A middle press always pans through the select tool; a committed
    /// shape returns to Select.
    pub fn pointer(
        &mut self,
        doc: &Document,
        ev: Pointer,
        zoom: f64,
        m: &dyn TextMeasure,
    ) -> Effect {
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
            return self.select.pointer(doc, ev, zoom, m);
        }
        let r = Reach {
            doc,
            zoom,
            measure: m,
        };
        let effect = match ev {
            Pointer::Down { at, no_bind, .. } => {
                self.create
                    .down(r, at, no_bind, self.active, &mut self.rng, &self.style)
            }
            // A move with nothing held and no drawing is a hover, which only hints.
            Pointer::Move {
                at,
                held: false,
                no_bind,
                ..
            } if self.create.is_idle() => self.create.hover(r, at, no_bind, self.active),
            Pointer::Move {
                at,
                held,
                shift,
                no_bind,
            } => self.create.moved(r, at, held, shift, no_bind),
            Pointer::Up { at, button } => {
                let left = match button {
                    Button::Left => true,
                    Button::Middle => false,
                };
                self.create.up(r, at, left)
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
            self.create.clear_hint();
            return Effect::Redraw;
        }
        self.select.escape(doc)
    }

    /// Drops a gesture in progress without committing it, as when the window loses focus.
    /// The active tool and the selection stay; returns `Redraw` when a preview, marquee, draft
    /// or bind hint was showing. Otherwise it changes nothing and returns `Effect::None`.
    pub fn abandon(&mut self, _doc: &Document) -> Effect {
        if !self.create.is_idle() {
            return self.create.cancel();
        }
        let hinted = self.create.clear_hint();
        let effect = self.select.escape_gesture();
        if hinted && effect == Effect::None {
            return Effect::Redraw;
        }
        effect
    }

    /// Makes `patch` the style of the next shape drawn. A fill style is remembered for the next
    /// fill even while the default is unfilled. Undo does not revert it.
    pub fn restyle(&mut self, patch: &StylePatch) {
        let s = &mut self.style;
        if let Some(c) = patch.stroke_colour {
            s.stroke.colour = c;
        }
        if let Some(w) = patch.width {
            s.stroke.width = w;
        }
        if let Some(r) = patch.roughness {
            s.stroke.roughness = r;
        }
        if let Some(d) = patch.dash {
            s.stroke.dash = d;
        }
        if let Some(h) = patch.start_head {
            s.heads.start = h;
        }
        if let Some(h) = patch.end_head {
            s.heads.end = h;
        }
        if let Some(set) = patch.fill {
            s.fill = style::filled(s.fill, set);
            if let FillSet::Style(f) = set {
                self.fill_style = f;
            }
        }
    }

    /// The remembered fill style, which the app passes as `style_if_unfilled`.
    pub fn fill_style(&self) -> FillStyle {
        self.fill_style
    }

    /// What the style card shows with nothing selected: the active tool's rows, from the same
    /// table as the selection; every row `Absent` for Select.
    pub fn style_defaults(&self) -> StyleSummary {
        // Build the shape the tool would draw and read its rows through `takes`, so tools and
        // selections share one applicability table.
        let Some(kind) = create::shape(self.active, (0.0, 0.0), &self.style) else {
            return StyleSummary::default();
        };
        let t = style::takes(&kind);
        let (stroke, heads) = (&self.style.stroke, &self.style.heads);
        let fill = match self.style.fill {
            Fill::Colour { colour, .. } => Some(colour),
            Fill::None => None,
        };
        StyleSummary {
            stroke_colour: row(t.stroke_colour, stroke.colour),
            width: row(t.stroke, stroke.width),
            roughness: row(t.stroke, stroke.roughness),
            dash: row(t.stroke, stroke.dash),
            fill_colour: row(t.fill, fill),
            fill_style: row(t.fill, self.fill_style),
            start_head: row(t.heads, heads.start),
            end_head: row(t.heads, heads.end),
        }
    }

    /// The shape an arrow end would bind to now, while the Arrow tool hovers or draws or a
    /// dragged arrow end is bound; None otherwise.
    pub fn bind_hint(&self) -> Option<ElementId> {
        self.create
            .hint()
            .or_else(|| self.select.bind_hint())
            .cloned()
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
    /// one, so the pointer can promise a resize exactly where a press starts it. Text targets
    /// of bound arrow ends are measured with `m`.
    pub fn press_handle(
        &self,
        doc: &Document,
        at: (f64, f64),
        zoom: f64,
        m: &dyn TextMeasure,
    ) -> Option<Handle> {
        if !self.is_idle() || self.active != ToolKind::Select {
            return None;
        }
        handle_at(resize::target(doc)?, doc.board(), m, at, zoom)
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

/// `v` as a card row: shown when the kind takes it, hidden otherwise.
fn row<T>(on: bool, v: T) -> Mixed<T> {
    if on { Mixed::Uniform(v) } else { Mixed::Absent }
}
