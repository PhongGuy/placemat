//! The tools dispatcher: the active tool, and which tool owns the gesture in progress.

use std::sync::Arc;

use super::create::{self, CreateTool, Reach, Style};
use super::pen::PenTool;
use super::style::{self, FillSet, Mixed, StylePatch, StyleSummary};
use super::text::box_under;
use super::{
    Button, Document, Effect, HIT_MARGIN_PX, Handle, Pointer, SelectTool, Selection, TextTarget,
    editable_text, handle_at, resize, snapped,
};
use crate::board::{Element, ElementId, Fill, FillStyle, Kind, Path, Point, Rng, Text};
use crate::scene::{Draft, Rect, TextMeasure};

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
    /// Places free text.
    Text,
    /// Draws freehand ink.
    Pen,
}

/// Routes pointer events to the active tool. At most one gesture runs at a time: its press
/// picks the owner, which then gets every move and the release.
#[derive(Debug)]
pub struct Tools {
    active: ToolKind,
    select: SelectTool,
    create: CreateTool,
    pen: PenTool,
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
            pen: PenTool::default(),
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
    /// shape returns to Select. A left press with the Text tool opens a new text at the snapped
    /// press point; other events with it do nothing. The pen draws over shapes and stays after
    /// a stroke.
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
                !self.select.is_idle()
                    || (self.create.is_idle()
                        && self.pen.is_idle()
                        && self.active == ToolKind::Select)
            }
        };
        if to_select {
            return self.select.pointer(doc, ev, zoom, m);
        }
        // The pen owns its stroke and keeps the tool, so its commit skips the return to Select.
        if !self.pen.is_idle() || self.active == ToolKind::Pen {
            return self.pen_pointer(doc, ev, zoom, m);
        }
        // The Text tool holds no gesture: its press opens the editor and the tool waits there.
        if self.active == ToolKind::Text {
            return match ev {
                Pointer::Down { at, .. } => self.new_text(doc, at),
                Pointer::Move { .. } | Pointer::Up { .. } => Effect::None,
            };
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

    /// Routes one event to the pen: a press starts a stroke, a move feeds it, a release ends it.
    fn pen_pointer(
        &mut self,
        doc: &Document,
        ev: Pointer,
        zoom: f64,
        m: &dyn TextMeasure,
    ) -> Effect {
        match ev {
            Pointer::Down { at, .. } => self.pen.down(doc, at, zoom, &mut self.rng, &self.style, m),
            Pointer::Move { at, held, .. } => self.pen.moved(doc, at, held, zoom, m),
            Pointer::Up { at, button } => {
                let left = match button {
                    Button::Left => true,
                    Button::Middle => false,
                };
                self.pen.up(at, left, zoom)
            }
        }
    }

    /// Opens the editor for a double-click at `at`: on a text, box or arrow the select tool's
    /// hit rule finds at `zoom`, for that element; else inside the shape of a rectangle,
    /// ellipse or diamond (topmost first, filled or not), for its label; else for a new text
    /// there. None on a read-only board, mid-gesture, with the pen, or on a line or freehand hit.
    pub fn double_click(&mut self, doc: &Document, at: (f64, f64), zoom: f64) -> Effect {
        if !self.is_idle() || doc.is_read_only() || self.active == ToolKind::Pen {
            return Effect::None;
        }
        let board = doc.board();
        if let Some(id) = doc.scene().hit(board, at, HIT_MARGIN_PX / zoom) {
            return opened(doc, id);
        }
        // An unfilled box is hit only on its outline, so a click inside it labels it.
        if let Some(id) = box_under(board, at) {
            return Effect::EditText(TextTarget::Element(id.clone()));
        }
        self.new_text(doc, at)
    }

    /// Opens the editor for the one selected text, box or arrow; None otherwise, mid-gesture,
    /// or on a read-only board.
    pub fn enter(&self, doc: &Document) -> Effect {
        let selection = doc.selection();
        if !self.is_idle() || doc.is_read_only() || selection.len() != 1 {
            return Effect::None;
        }
        match selection.iter().next() {
            Some(id) => opened(doc, id),
            None => Effect::None,
        }
    }

    /// The editor closed: the Text tool returns to Select (`Redraw`); any other tool stays (`None`).
    pub fn text_ended(&mut self) -> Effect {
        if self.active != ToolKind::Text {
            return Effect::None;
        }
        self.active = ToolKind::Select;
        Effect::Redraw
    }

    /// A new empty text at the snapped `at` in the tool's stroke, its id, seed and paint key
    /// drawn now; refused when no paint key is left, before the rng moves.
    fn new_text(&mut self, doc: &Document, at: (f64, f64)) -> Effect {
        if doc.is_read_only() {
            return Effect::None;
        }
        let board = doc.board();
        let z = match board.next_z() {
            Ok(z) => z,
            Err(limit) => return Effect::Refused(limit),
        };
        let (id, seed) = (self.rng.element_id(board), self.rng.seed());
        let body = Kind::Text(Text::new(snapped(at), String::new()));
        let mut draft = Element::new(id, seed, z, body);
        draft.stroke = self.style.stroke;
        Effect::EditText(TextTarget::New(Box::new(draft)))
    }

    /// Cancels a drawing or stroke in progress and keeps its tool; an idle creation tool
    /// returns to Select; otherwise the select tool's escape.
    pub fn escape(&mut self, doc: &Document) -> Effect {
        if !self.pen.is_idle() {
            return self.pen.cancel();
        }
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

    /// Ends a gesture in progress, as when the window loses focus: a pen stroke commits what
    /// was drawn; every other gesture drops without committing. The active tool and the
    /// selection stay; returns `Redraw` when a preview, marquee, draft or bind hint was
    /// showing. Otherwise it changes nothing and returns `Effect::None`.
    pub fn abandon(&mut self, _doc: &Document) -> Effect {
        if !self.pen.is_idle() {
            return self.pen.commit();
        }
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
        // selections share one applicability table. The pen draws no shape, so it reads an empty
        // freedraw's rows.
        let kind = if self.active == ToolKind::Pen {
            Kind::Freedraw(Path::new(Point::new(0, 0), Vec::new()))
        } else if let Some(kind) = create::shape(self.active, (0.0, 0.0), &self.style) {
            kind
        } else {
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
            roughness: row(t.shape_stroke, stroke.roughness),
            dash: row(t.shape_stroke, stroke.dash),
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
        self.select.is_idle() && self.create.is_idle() && self.pen.is_idle()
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

    /// The pen's stroke in progress and its draft geometry, identical to `Scene::draft` of that
    /// element; the geometry is rebuilt only when the captured point count changes. None when
    /// the pen is not drawing.
    pub fn ink(&self) -> Option<(&Element, &Arc<Draft>)> {
        self.pen.ink()
    }

    /// The shape being drawn, once the drag has passed the threshold; `None` otherwise.
    pub fn draft(&self) -> Option<&Element> {
        self.create.draft()
    }
}

/// The editor on `id` when it holds text; None for a line, a freehand stroke or a missing id.
fn opened(doc: &Document, id: &ElementId) -> Effect {
    match doc.board().get(id).and_then(editable_text) {
        Some(_) => Effect::EditText(TextTarget::Element(id.clone())),
        None => Effect::None,
    }
}

/// `v` as a card row: shown when the kind takes it, hidden otherwise.
fn row<T>(on: bool, v: T) -> Mixed<T> {
    if on { Mixed::Uniform(v) } else { Mixed::Absent }
}
