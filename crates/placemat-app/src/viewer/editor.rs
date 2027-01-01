//! The board editor: the view that owns an opened board, its camera and the canvas focus.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::base::input::{
    Escape, InputAccessibility, InputEditorStyle, Textarea, TextareaState, WrappingIndent,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Entity,
    EntityInputHandler as _, FocusHandle, Focusable as _, HitboxBehavior, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, Pixels, Render, ScrollEvent, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _, TextRun,
    WeakEntity, Window, canvas, div, font, px,
};
use placemat_core::board::{
    ArrowEnd, Board, Element, ElementId, Expect, FontFamily, Kind, Limit, LimitReached, Point, Rng,
    SaveError, Saved, TEXT_LINE_CHARS_MAX, TEXT_LINES_MAX, save, save_expecting,
};
use placemat_core::edit::clip::{PasteError, copy, duplicate, parse};
use placemat_core::edit::{
    Button, Document, Edit, EditError, Effect, Handle, Pointer, Selection, StylePatch, TextTarget,
    ToolKind, Tools,
};
use placemat_core::scene::{
    Camera, Draft, Framing, SETTLE, Scene, Settle, TextMeasure, WrappedLabel, wrapped_label,
};

use crate::viewer::clipboard::{
    Pastes, READ_ONLY, copy_notice, duplicate_step, paste_notice, paste_offset,
};
use crate::viewer::cuts::CutStore;
use crate::viewer::element::{BoardElement, appearance};
use crate::viewer::fills::FillStore;
use crate::viewer::findings::{Findings, reveal_camera};
use crate::viewer::input::{Wheel, move_pointer, no_bind, tool_button, wheel, window_px, world_at};
use crate::viewer::measure::Faces;
use crate::viewer::open::OpenedBoard;
use crate::viewer::outline_cache::OutlineCache;
use crate::viewer::paint;
use crate::viewer::palette::card_rows;
use crate::viewer::prices::PriceCache;
use crate::viewer::style_card::style_card;
use crate::viewer::text_edit::{
    Ending, Start, ending, kit_row_width, kit_rows, land, overlay_rect, past_rows, session_start,
    wrapped_rect,
};
use crate::viewer::toolbar::toolbar;
use crate::viewer::{
    Cancel, CopySelection, CutSelection, DeleteSelection, DuplicateSelection, EDITOR_CONTEXT,
    EditSelection, Paste, PickArrow, PickDiamond, PickEllipse, PickLine, PickPen, PickRect,
    PickSelect, PickText, Redo, Undo,
};

/// The edit error for an insert refused for any other reason.
pub(crate) const NOT_ADDED: &str = "Could not add the shape";
/// The edit error when the element being edited left the board before its session ended.
const GONE: &str = "The shape being edited is gone, so its text was not kept";

/// The banner text for a refused shape: the limits a drawing can reach get their own words,
/// and any other falls back to the plain refusal.
pub(crate) fn refusal(r: &LimitReached) -> &'static str {
    match r.limit {
        Limit::Elements => "This board holds as many shapes as it can",
        Limit::Order => "There is no room to stack another shape on top",
        Limit::Range => "That shape reaches too far from the middle of the board",
        Limit::PointsTotal
        | Limit::PointsPerElement
        | Limit::StringBytesTotal
        | Limit::StringBytesEach
        | Limit::UnknownBytesTotal
        | _ => NOT_ADDED,
    }
}

/// Which edits raise the edit-error banner when refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Says {
    Insert,
    Resize,
    Style,
    Silent,
}

/// The banner kind of an edit, taken before applying it consumes the edit.
fn says(e: &Edit) -> Says {
    match e {
        Edit::Insert { .. } => Says::Insert,
        Edit::Resize { .. } => Says::Resize,
        Edit::Style { .. } => Says::Style,
        Edit::Translate { .. } | Edit::Delete { .. } | _ => Says::Silent,
    }
}

/// The banner text for an edit of kind `says` refused with `err`, or None to stay silent:
/// an insert, a resize or a restyle refused by a limit names it, any other refused insert says
/// it could not add the shape, and everything else is silent.
fn banner(says: Says, err: &EditError) -> Option<&'static str> {
    match (says, err) {
        (Says::Insert | Says::Resize | Says::Style, EditError::Limit(r)) => Some(refusal(r)),
        (Says::Insert, _) => Some(NOT_ADDED),
        (Says::Resize | Says::Style | Says::Silent, _) => None,
    }
}

/// The restyle of the selection, or None when nothing is selected.
fn style_edit(doc: &Document, patch: StylePatch) -> Option<Edit> {
    if doc.selection().is_empty() {
        return None;
    }
    let ids = doc.selection().iter().cloned().collect();
    Some(Edit::Style { ids, patch })
}

/// Whether a pick may act now: no gesture runs and the board is writable.
fn may_restyle(tools: &Tools, doc: &Document) -> bool {
    tools.is_idle() && !doc.is_read_only()
}

/// The view state the editor shares with the canvas element, which fits the camera to the
/// canvas bounds until the user pans or zooms.
#[derive(Default)]
pub(crate) struct ViewState {
    /// Who owns the camera: the fit, which follows the canvas size, or the user.
    pub(crate) framing: Cell<Framing>,
    /// When the user last moved the camera, which picks the label raster size.
    pub(crate) settle: Cell<Settle>,
    /// The canvas bounds from the last frame, None before the first.
    pub(crate) canvas: Cell<Option<Bounds<Pixels>>>,
    /// Whether the last frame's budget cut any detail or label.
    pub(crate) budget_hit: Cell<bool>,
    /// Each priced set's walk at the current zoom, borrowed by the canvas while it plans.
    pub(crate) prices: RefCell<PriceCache>,
    /// The fill lines the scene leaves out, borrowed by the canvas while it plans.
    pub(crate) fills: RefCell<FillStore>,
    /// The last frame's cut fills, borrowed by the canvas from its plan until all is built.
    pub(crate) cuts: RefCell<CutStore>,
    /// Each set painted last frame as an outline under the same key, borrowed while it paints.
    pub(crate) outlines: RefCell<OutlineCache>,
}

/// The face the canvas and the editor set `family` in.
fn face(family: FontFamily, cx: &App) -> &'static str {
    let faces = cx.try_global::<Faces>().copied().unwrap_or_default();
    faces.face(family)
}

/// How wide the platform paints `line` in `face` at `font_px`.
fn painted_width(line: &str, face: &'static str, font_px: f32, window: &Window) -> f32 {
    let run = TextRun {
        len: line.len(),
        font: font(face),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = SharedString::from(line.to_owned());
    let shaped = window
        .text_system()
        .shape_line(line, px(font_px), &[run], None);
    shaped.width.into()
}

/// An open text editor: the text it edits, what it opened with, and the kit input it types in.
struct TextSession {
    target: TextTarget,
    start: Start,
    input: Entity<TextareaState>,
    /// What the input held as it opened, so that leaving it alone edits nothing.
    opened: SharedString,
    /// The banner of this session's last refusal, which goes once the text is put back.
    refused: Option<SharedString>,
    /// Whether the input wraps now: only while core breaks the label into rows.
    wraps: bool,
    /// The fit the session pinned, handed back at the end while the camera is untouched.
    unpin: Option<Framing>,
    /// Commits the session when the input loses the focus; dropped with the session.
    _blur: Subscription,
}

/// A board opened in the window, viewed through a pan-and-zoom camera.
pub struct BoardEditor {
    view: Rc<ViewState>,
    focus: FocusHandle,
    /// The board as edited, its scene and its selection.
    doc: Document,
    /// The picked tool and the gesture in progress: left selects, moves or draws, middle pans.
    tools: Tools,
    /// Lays out label text when an edit rebuilds part of the scene.
    measure: Arc<dyn TextMeasure>,
    /// Why the last shape could not be added, until a later edit lands or it is dismissed.
    edit_error: Option<SharedString>,
    /// The handle under the pointer as of its last idle move; a gesture leaves it latched.
    hover: Option<Handle>,
    /// The pending repaint once the camera rests; replacing it cancels the previous wait.
    settle_task: Option<Task<()>>,
    /// The text editor open over the canvas, if any.
    text: Option<TextSession>,
    /// Draws the fresh ids of pasted and duplicated shapes.
    rng: Rng,
    /// Counts repeated pastes of the same text, so each lands one step further on.
    pastes: Pastes,
    /// The hidden-character banner's step and dismissal, for this board as opened.
    findings: Findings,
}

impl BoardEditor {
    /// An editor over `opened` with no camera yet: the first frame fits the board. `measure`
    /// is the one the board was opened with, so edited labels lay out alike.
    pub fn new(opened: OpenedBoard, measure: Arc<dyn TextMeasure>, cx: &mut Context<Self>) -> Self {
        let view = ViewState {
            fills: RefCell::new(opened.fills),
            ..ViewState::default()
        };
        Self {
            view: Rc::new(view),
            focus: cx.focus_handle(),
            doc: Document::new(opened.loaded, opened.scene),
            tools: Tools::new(Rng::from_entropy()),
            measure,
            edit_error: None,
            hover: None,
            settle_task: None,
            text: None,
            rng: Rng::from_entropy(),
            pastes: Pastes::default(),
            findings: Findings::default(),
        }
    }

    /// The board being viewed, as edited so far.
    pub fn board(&self) -> &Board {
        self.doc.board()
    }

    /// The edit document: the board, its scene, the selection and the undo history.
    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// Why the last shape could not be added, while the window should say so.
    pub fn edit_error(&self) -> Option<&SharedString> {
        self.edit_error.as_ref()
    }

    /// Hides the edit error until another shape is refused.
    pub fn dismiss_edit_error(&mut self, cx: &mut Context<Self>) {
        self.edit_error = None;
        cx.notify();
    }

    /// The findings banner's state.
    pub(crate) fn findings(&self) -> &Findings {
        &self.findings
    }

    /// How many labels hold hidden characters, and how many mix lookalike scripts, now.
    pub(crate) fn finding_counts(&self) -> (usize, usize) {
        let scene = self.doc.scene();
        (
            scene.hidden_labels().count(),
            scene.lookalike_labels().count(),
        )
    }

    /// How many labels the banner steps through: those of either kind, each once.
    pub(crate) fn finding_count(&self) -> usize {
        self.doc.scene().findings().count()
    }

    /// Hides the findings banner until more labels are findings than now.
    pub(crate) fn dismiss_findings(&mut self, cx: &mut Context<Self>) {
        self.findings.dismiss(self.finding_count());
        cx.notify();
    }

    /// Selects the next label holding hidden characters or mixing lookalike scripts, in paint
    /// order and wrapping, and brings it into view. Selecting is no undo step.
    pub(crate) fn show_next_finding(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.findings.advance(self.finding_count()) else {
            return;
        };
        let Some(id) = self.doc.scene().findings().nth(at).cloned() else {
            return;
        };
        self.doc.select(Selection::from_iter([id.clone()]));
        self.reveal(&id, cx);
        cx.notify();
    }

    /// Centres the element `id` in the canvas at the current zoom, zooming out (never past 1)
    /// when it does not fit. Does nothing before the first frame has measured the canvas.
    pub fn reveal(&mut self, id: &ElementId, cx: &mut Context<Self>) {
        let (Some(bounds), Some(canvas)) = (self.doc.scene().bounds_of(id), self.view.canvas.get())
        else {
            return;
        };
        let viewport = (
            f64::from(f32::from(canvas.size.width)),
            f64::from(f32::from(canvas.size.height)),
        );
        if let Some(camera) = reveal_camera(self.view.framing.get(), viewport, bounds) {
            self.set_camera(camera, cx);
        }
    }

    /// The text measure the board is laid out with.
    pub(crate) fn measure(&self) -> &dyn TextMeasure {
        &*self.measure
    }

    /// The tools, for painting the drag preview, the marquee and the shape being drawn.
    pub(crate) fn tools(&self) -> &Tools {
        &self.tools
    }

    /// The tool picked.
    pub fn tool(&self) -> ToolKind {
        self.tools.active()
    }

    /// Gives the board the window's focus, so its tool keys work before any click.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    /// Ends an open text session, then switches to `kind` when the tools allow it, applies the
    /// effect and refocuses the board. A refused session keeps the tool, selection and focus.
    pub(crate) fn pick(&mut self, kind: ToolKind, window: &mut Window, cx: &mut Context<Self>) {
        if !self.end_text(window, cx) {
            return;
        }
        let effect = self.tools.set(kind, &self.doc);
        self.effect(effect, cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Applies a style pick: restyles the selection as one undo step and makes it the next
    /// shape's style; does nothing mid-gesture or on a read-only board. Refocuses the board,
    /// since the clicked toggle took the focus.
    pub(crate) fn restyle(
        &mut self,
        patch: StylePatch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        if !may_restyle(&self.tools, &self.doc) {
            return;
        }
        if let Some(edit) = style_edit(&self.doc, patch) {
            self.effect(Effect::Commit(edit), cx);
        }
        self.tools.restyle(&patch);
        cx.notify();
    }

    /// What the canvas keeps from frame to frame.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> &Rc<ViewState> {
        &self.view
    }

    /// The stored camera, or the default camera before the first frame fits one.
    pub fn camera(&self) -> Camera {
        self.view.framing.get().camera().unwrap_or_default()
    }

    /// Places `camera` as the user's own and repaints.
    pub fn set_camera(&mut self, camera: Camera, cx: &mut Context<Self>) {
        let mut framing = self.view.framing.get();
        framing.place(camera);
        self.view.framing.set(framing);
        self.camera_moved(cx);
        cx.notify();
    }

    /// Hands the camera back to the fit, which follows the canvas size until the next pan or
    /// zoom.
    pub fn fit(&mut self, cx: &mut Context<Self>) {
        self.view.framing.set(Framing::Unfitted);
        self.camera_moved(cx);
        cx.notify();
    }

    /// Records a camera change and schedules the repaint that settles the canvas. Replacing
    /// the task cancels the previous wait; a wait that wakes early waits out the remainder.
    fn camera_moved(&mut self, cx: &mut Context<Self>) {
        let mut settle = self.view.settle.get();
        settle.camera_changed(Instant::now());
        self.view.settle.set(settle);
        self.settle_task = Some(cx.spawn(async move |this, cx| {
            let mut wait = SETTLE;
            loop {
                cx.background_executor().timer(wait).await;
                let due = this.update(cx, |editor, cx| {
                    let due = editor.view.settle.get().due(Instant::now());
                    if due.is_none() {
                        cx.notify();
                    }
                    due
                });
                match due {
                    Ok(Some(rest)) => wait = rest,
                    Ok(None) | Err(_) => break,
                }
            }
        }));
    }

    /// Applies `change` to the camera as the user's own; while no fit is drawn, input does nothing.
    fn change_camera(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Camera)) {
        if let Some(mut camera) = self.view.framing.get().camera() {
            change(&mut camera);
            self.set_camera(camera, cx);
        }
    }

    /// The handle the pointer was last over while idle, which picks the canvas cursor.
    pub(crate) fn hover(&self) -> Option<Handle> {
        self.hover
    }

    /// Recomputes the hovered handle at an idle pointer move. The cursor comes from the last
    /// painted frame, so only a change asks for a repaint.
    fn track_hover(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((origin, camera)) = self.placed() else {
            return;
        };
        let at = world_at(window_px(event.position), origin, camera);
        let now = hovered(&self.tools, &self.doc, at, camera.zoom, &*self.measure);
        if now != self.hover {
            self.hover = now;
            cx.notify();
        }
    }

    /// The canvas origin in window px and the camera, or None before the first frame fits
    /// one; until then pointer input does nothing.
    fn placed(&self) -> Option<((f64, f64), Camera)> {
        let canvas = self.view.canvas.get()?;
        Some((window_px(canvas.origin), self.view.framing.get().camera()?))
    }

    /// A press focuses the board, so its keys reach it, and starts the button's gesture. With
    /// the editor open it only ends the session; a refusal keeps the focus in the input.
    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.text.is_some() {
            if !self.end_text(window, cx) {
                window.prevent_default();
            }
            return;
        }
        window.focus(&self.focus, cx);
        let (Some(button), Some((origin, camera))) = (tool_button(event.button), self.placed())
        else {
            return;
        };
        let at = world_at(window_px(event.position), origin, camera);
        if button == Button::Left && event.click_count >= 2 {
            let effect = self.tools.double_click(&self.doc, at, camera.zoom);
            if effect != Effect::None {
                self.act(effect, window, cx);
                self.keep_focus(window);
                return;
            }
        }
        let shift = event.modifiers.shift;
        let readied = before_press(&mut self.tools, &self.doc, button);
        self.effect(readied, cx);
        let down = Pointer::Down {
            at,
            button,
            shift,
            no_bind: no_bind(event.modifiers),
        };
        let effect = self.pointer(down);
        self.act(effect, window, cx);
        self.keep_focus(window);
    }

    /// After a press opened the editor, stops gpui's later focus-on-press from handing the
    /// focus back to the board.
    fn keep_focus(&self, window: &mut Window) {
        if self.text.is_some() {
            window.prevent_default();
        }
    }

    /// Every pointer move reaches the tool here, built by `move_pointer`, never clamped to
    /// the canvas.
    pub(crate) fn pointer_moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some((origin, camera)) = self.placed() {
            let effect = self.pointer(move_pointer(event, origin, camera));
            self.effect(effect, cx);
        }
    }

    /// A release ends the button's gesture: a click, a commit, a marquee pick or a pan.
    pub(crate) fn release(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let (Some(button), Some((origin, camera))) = (tool_button(event.button), self.placed())
        else {
            return;
        };
        let at = world_at(window_px(event.position), origin, camera);
        let ended = !self.tools.is_idle();
        let effect = self.pointer(Pointer::Up { at, button });
        self.effect(effect, cx);
        // An ended gesture drops its preview, which needs a frame even when its edit was refused.
        if ended {
            cx.notify();
        }
    }

    /// Feeds one pointer event to the tool at the current zoom and returns its effect.
    fn pointer(&mut self, ev: Pointer) -> Effect {
        let zoom = self.camera().zoom;
        self.tools.pointer(&self.doc, ev, zoom, &*self.measure)
    }

    /// Enter on the board: opens the editor on the one selected text, box or arrow.
    fn enter_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let effect = self.tools.enter(&self.doc);
        self.act(effect, window, cx);
    }

    /// Carries out an effect where the window is at hand: opening the editor needs it, so
    /// this is the one place a session opens; every other effect goes through `effect`.
    fn act(&mut self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) {
        if let Effect::EditText(target) = effect {
            self.edit_text(target, window, cx);
        } else {
            self.effect(effect, cx);
        }
    }

    /// Opens an editor session on `target` from `session_start`: a kit textarea holding the
    /// text, all of it selected, inked like the canvas text and focused. Nothing when the
    /// target has no text to edit. An open session ends first; if it refuses, nothing opens.
    pub fn edit_text(&mut self, target: TextTarget, window: &mut Window, cx: &mut Context<Self>) {
        if !self.end_text(window, cx) {
            return;
        }
        let Some(start) = session_start(self.doc.board(), &target, &*self.measure) else {
            return;
        };
        let ink = Hsla::from(paint::rgba(
            start.stroke.colour.shown(appearance(cx.theme().mode)),
        ));
        let style = InputEditorStyle {
            foreground: ink,
            caret: ink,
            selection: cx.theme().selection,
            ..InputEditorStyle::default()
        };
        // A box's label can wrap inside its shape, and then show a row per character of each line.
        let can_wrap = matches!(&target, TextTarget::Element(id) if self.doc.board().get(id)
            .is_some_and(|e| matches!(e.kind, Kind::Rect(_) | Kind::Ellipse(_) | Kind::Diamond(_))));
        let rows = if can_wrap {
            TEXT_LINES_MAX * TEXT_LINE_CHARS_MAX
        } else {
            TEXT_LINES_MAX
        };
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, rows));
        input.update(cx, |state, cx| {
            // Each frame turns the wrap on or off as core breaks the label.
            state.set_soft_wrap(false, window, cx);
            state.set_wrapping_indent(WrappingIndent::None, window, cx);
            state.set_value(start.text.clone(), window, cx);
            state.set_selected_range(0..start.text.len(), cx);
            state.set_editor_style(style);
            state.set_accessibility(
                InputAccessibility::new(None).with_label(Some(start.name.into())),
            );
            state.focus(window, cx);
        });
        let opened = input.read(cx).value();
        // The overlay sits on world coordinates, so a resize must not refit under it.
        let unpin = self.pin_view();
        // Losing the focus commits; a refusal leaves the overlay showing, unfocused. Leaving the
        // window blurs too, and a commit then hands the board the focus it returns to.
        let blur = cx.on_blur(&input.focus_handle(cx), window, |this, window, cx| {
            if this.end_text(window, cx) && !window.is_window_active() {
                window.focus(&this.focus, cx);
            }
        });
        self.text = Some(TextSession {
            target,
            start,
            input,
            opened,
            refused: None,
            wraps: false,
            unpin,
            _blur: blur,
        });
        cx.notify();
    }

    /// Whether a text editor session is open.
    pub fn is_editing_text(&self) -> bool {
        self.text.is_some()
    }

    /// The open session's text as typed so far, marked text included.
    pub fn text_value(&self, cx: &App) -> Option<SharedString> {
        self.text.as_ref().map(|s| s.input.read(cx).value())
    }

    /// The open session's kit input.
    pub fn text_input(&self) -> Option<Entity<TextareaState>> {
        self.text.as_ref().map(|s| s.input.clone())
    }

    /// Commits the session; true when none remains. A refusal keeps it with the banner set. The
    /// board takes the focus if the closed input had it.
    pub fn end_text(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.text.as_ref() else {
            return true;
        };
        // The value already holds any marked text, so unmarking only settles the input.
        let input = session.input.clone();
        let value = input.read(cx).value();
        input.update(cx, |state, cx| state.unmark_text(window, cx));
        // The banner after the end: a landed edit clears it, nothing done clears only this
        // session's own refusal, and a gone target says the text was dropped; a refusal keeps
        // the session open with its reason.
        let after = match ending(&self.doc, &session.target, &session.opened, &value) {
            Ending::Refused(why) => Err(why),
            Ending::Apply(edit) => {
                land(&mut self.doc, edit, &*self.measure).map(|changed| (None, changed))
            }
            Ending::Nothing => {
                let older = self.edit_error.take();
                Ok((older.filter(|e| Some(e) != session.refused.as_ref()), false))
            }
            Ending::Gone => Ok((Some(GONE.into()), false)),
        };
        cx.notify();
        let changed = match after {
            Err(why) => {
                if let Some(session) = &mut self.text {
                    session.refused = Some(why.clone());
                }
                self.edit_error = Some(why);
                return false;
            }
            Ok((banner, changed)) => {
                self.edit_error = banner;
                changed
            }
        };
        // A landed edit keeps the view pinned for good; only an ending that changed nothing
        // hands the camera back to the fit.
        if let Some(session) = self.text.take() {
            if changed {
                self.pin_view();
            } else {
                self.release_pin(session.unpin);
            }
            // The focus would go with the input, out of reach of the board's keys. Focus that has
            // already moved elsewhere stays there.
            if input.focus_handle(cx).is_focused(window) {
                window.focus(&self.focus, cx);
            }
        }
        let effect = self.tools.text_ended();
        self.effect(effect, cx);
        true
    }

    /// Stops the fit following the canvas size, so the view stays put once a change has
    /// landed on the board; returns the fit it replaced, if any.
    fn pin_view(&self) -> Option<Framing> {
        let mut framing = self.view.framing.get();
        let fitted = framing.pin();
        self.view.framing.set(framing);
        fitted
    }

    /// Hands the camera back to the fit `unpin` saved, unless the user moved it since the pin.
    fn release_pin(&self, unpin: Option<Framing>) {
        if let Some(fitted @ Framing::Fitted { camera, .. }) = unpin
            && self.view.framing.get() == Framing::Placed(camera)
        {
            self.view.framing.set(fitted);
        }
    }

    /// Escape on the overlay: while composing, the input ends the composition itself;
    /// otherwise the session commits, and the board takes the focus back once it closes.
    fn escape_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .text
            .as_ref()
            .is_some_and(|s| s.input.read(cx).is_composing())
        {
            return;
        }
        if self.end_text(window, cx) {
            window.focus(&self.focus, cx);
        }
        cx.stop_propagation();
    }

    /// The rows core breaks the open label into as it reads now; None when it is drawn as typed.
    /// The input's wrap follows the answer: a label that fits is never wrapped by the kit.
    fn wrapped(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<WrappedLabel> {
        let session = self.text.as_mut()?;
        let label =
            match &session.target {
                TextTarget::Element(id) => self.doc.board().get(id).and_then(|e| {
                    wrapped_label(e, &session.input.read(cx).value(), &*self.measure)
                }),
                TextTarget::New(_) | _ => None,
            };
        if session.wraps != label.is_some() {
            session.wraps = label.is_some();
            session.input.update(cx, |state, cx| {
                state.set_soft_wrap(label.is_some(), window, cx);
            });
        }
        label
    }

    /// A press in a wrapped label's box, seen before the input sees it: past the rows it ends
    /// the session as a press on the board does, and anywhere else it is left to the input.
    fn press_in_box(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ends = matches!(event.button, MouseButton::Left | MouseButton::Middle)
            && self.is_beside_rows(event.position.x, window, cx);
        if ends {
            cx.stop_propagation();
            self.press(event, window, cx);
        }
    }

    /// Whether window x `at` lies past the widest row the open input shows, trailing blanks
    /// included.
    fn is_beside_rows(&self, at: Pixels, window: &Window, cx: &App) -> bool {
        let (Some(session), Some(camera)) = (&self.text, self.view.framing.get().camera()) else {
            return false;
        };
        let input = session.input.read(cx);
        let Some(bounds) = input.text_bounds() else {
            return false;
        };
        let p = session.start.placement;
        let (face, font_px) = (face(p.family, cx), p.font_px(camera));
        let width = |text: &str| painted_width(text, face, font_px, window);
        let (at, left) = (at.into(), bounds.left().into());
        // The first row that reaches the press settles it, and the rest are never shaped.
        kit_rows(input)
            .iter()
            .all(|row| past_rows(at, left, kit_row_width(row, width)))
    }

    /// The open session's overlay: the input placed on the canvas text under the current
    /// camera, set in the text's face, size and ink, and boxed by core's rows when it is
    /// `wrapped`; None with no session or no camera yet.
    fn overlay(
        &self,
        wrapped: Option<WrappedLabel>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let session = self.text.as_ref()?;
        let camera = self.view.framing.get().camera()?;
        let p = session.start.placement;
        let font_px = p.font_px(camera);
        let face = face(p.family, cx);
        let ink = paint::rgba(
            session
                .start
                .stroke
                .colour
                .shown(appearance(cx.theme().mode)),
        );
        // The platform can shape a line wider or narrower than the measure (a fallback font, a
        // composed accent), so the box is placed by the painted text. Only a box that does not
        // wrap may grow with it: a wrapped one keeps the width that breaks the rows as core does.
        let width = |line: &str| painted_width(line, face, font_px, window);
        let wraps = wrapped.is_some();
        let r = match wrapped {
            Some(label) => {
                let painted = label.rows.iter().map(|row| width(&row.text));
                let painted = painted.fold(0.0_f32, f32::max);
                wrapped_rect(&label, painted, p, camera, &*self.measure)
            }
            None => {
                let value = session.input.read(cx).value();
                let scale = f64::from(window.scale_factor());
                let painted = value.split('\n').map(width).fold(0.0_f32, f32::max);
                overlay_rect(&value, p, camera, scale, &*self.measure)
                    .painted(painted, p, camera, scale)
            }
        };
        Some(
            div()
                .id("text-editor")
                .aria_label(session.start.name)
                .test_support()
                .absolute()
                .left(px(r.left))
                .top(px(r.top))
                .w(px(r.width))
                .font_family(face)
                .text_size(px(r.font_px))
                .line_height(px(r.line_height))
                .text_color(ink)
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    this.escape_text(window, cx);
                }))
                // A press inside the overlay belongs to the input, never to the board under it,
                // which listens for both the left and the middle button.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                // A wrapped box reaches past its rows, and there it looks like bare board.
                .when(wraps, |d| {
                    d.capture_any_mouse_down(cx.listener(|this, event, window, cx| {
                        this.press_in_box(event, window, cx);
                    }))
                })
                .child(wheel_catcher(cx.entity().downgrade()))
                .child(Textarea::new(&session.input))
                .into_any_element(),
        )
    }

    /// Carries out one effect of the tool. A refused shape, or a resize past a limit, sets the
    /// edit error the window shows, and a landed edit clears it; a refused move or delete stays
    /// silent, since the read-only banner or the unmoved shape already says why.
    fn effect(&mut self, effect: Effect, cx: &mut Context<Self>) {
        let hovered = self.hover;
        self.hover = hover_after(&self.tools, &effect, self.hover);
        match effect {
            Effect::None => {}
            Effect::Select(s) => {
                self.doc.select(s);
                cx.notify();
            }
            Effect::Commit(e) => {
                let kind = says(&e);
                let said = self.edit_error.clone();
                let changed = match self.doc.apply(e, &*self.measure) {
                    Ok(changed) => {
                        self.edit_error = None;
                        settle_pen(&self.tools, &mut self.doc);
                        if changed {
                            self.pin_view();
                        }
                        changed
                    }
                    Err(err) => {
                        if let Some(text) = banner(kind, &err) {
                            self.edit_error = Some(text.into());
                        }
                        false
                    }
                };
                // A refused or empty edit shows nothing new unless the banner or hover moved.
                if changed || self.edit_error != said || self.hover != hovered {
                    cx.notify();
                }
            }
            Effect::Refused(r) => {
                self.edit_error = Some(refusal(&r).into());
                cx.notify();
            }
            Effect::Pan {
                screen_dx,
                screen_dy,
            } => self.change_camera(cx, |c| c.pan(screen_dx, screen_dy)),
            // Opening the editor needs the window, so only `act` opens one.
            Effect::EditText(_) => {}
            Effect::Redraw | _ => cx.notify(),
        }
    }

    /// Deletes the selection as one undo step. Like undo and redo, it waits for the gesture in
    /// progress to end, so a key never edits under a drag, and for an open text session.
    fn delete_selection(&mut self, cx: &mut Context<Self>) {
        if self.text.is_some() || !self.tools.is_idle() || self.doc.selection().is_empty() {
            return;
        }
        let ids = self.doc.selection().iter().cloned().collect();
        self.effect(Effect::Commit(Edit::Delete { ids }), cx);
    }

    /// Whether a clipboard key must stand down: a text session or gesture holds it off
    /// silently, and a read-only board refuses it with the banner.
    fn clip_held(&mut self, cx: &mut Context<Self>) -> bool {
        if self.text.is_some() || !self.tools.is_idle() {
            return true;
        }
        if self.doc.is_read_only() {
            self.refuse(READ_ONLY, cx);
            return true;
        }
        false
    }

    /// Shows `why` in the edit banner.
    fn refuse(&mut self, why: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.edit_error = Some(why.into());
        cx.notify();
    }

    /// Writes the selection to the clipboard as board text; true only when it was written.
    fn copy_out(&mut self, cx: &mut Context<Self>) -> bool {
        match copy(&self.doc, self.doc.selection(), &*self.measure) {
            Ok(Some(text)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                true
            }
            Ok(None) => false,
            Err(e) => {
                self.refuse(copy_notice(&e), cx);
                false
            }
        }
    }

    /// Copies the selected shapes to the clipboard; nothing selected does nothing.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if !self.clip_held(cx) {
            self.copy_out(cx);
        }
    }

    /// Copies the selected shapes, then deletes them as one undo step; a refused copy deletes
    /// nothing.
    pub fn cut_selection(&mut self, cx: &mut Context<Self>) {
        if self.clip_held(cx) || !self.copy_out(cx) {
            return;
        }
        let ids = self.doc.selection().iter().cloned().collect();
        self.effect(Effect::Commit(Edit::Delete { ids }), cx);
    }

    /// Adds the clipboard's shapes as one undo step, each repeat one step further on, or
    /// centred in view when that would land off screen. Text that is not shapes this board
    /// can take changes nothing and says why; an empty clipboard does nothing.
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if self.clip_held(cx) {
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else {
            return;
        };
        let n = self.pastes.next(&text);
        let m = &*self.measure;
        let landed = parse(&text, self.doc.board(), &mut self.rng, m).and_then(|clip| {
            let (dx, dy) = paste_offset(clip.bounds(m), n, self.view_now());
            clip.into_insert(dx, dy).map_err(PasteError::Edit)
        });
        match landed {
            Ok(edit) => self.effect(Effect::Commit(edit), cx),
            Err(e) => self.refuse(paste_notice(&e), cx),
        }
    }

    /// Adds a copy of the selection one step down and right as one undo step, leaving the
    /// clipboard alone.
    pub fn duplicate_selection(&mut self, cx: &mut Context<Self>) {
        if self.clip_held(cx) {
            return;
        }
        let s = duplicate_step(self.view_now());
        let m = &*self.measure;
        match duplicate(&self.doc, self.doc.selection(), m, &mut self.rng, s, s) {
            Ok(Some(edit)) => self.effect(Effect::Commit(edit), cx),
            Ok(None) => {}
            Err(e) => self.refuse(paste_notice(&e), cx),
        }
    }

    /// The camera and the canvas size in logical pixels, or None before the first frame.
    fn view_now(&self) -> Option<(Camera, (f64, f64))> {
        let canvas = self.view.canvas.get()?;
        let camera = self.view.framing.get().camera()?;
        let (w, h) = window_px(gpui_kit::Point::new(canvas.size.width, canvas.size.height));
        Some((camera, (w, h)))
    }

    /// Takes back the newest edit, or reapplies the newest undone one, while no gesture runs.
    /// A step that changes the board clears the refusal banner, which no longer applies. An
    /// open text session holds it off, so the edited text cannot change under the overlay.
    fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.text.is_some() || !self.tools.is_idle() {
            return;
        }
        let m = &*self.measure;
        let changed = if redo {
            self.doc.redo(m)
        } else {
            self.doc.undo(m)
        };
        if changed {
            self.pin_view();
            self.edit_error = None;
            self.hover = None;
            cx.notify();
        }
    }

    /// Drops the gesture in progress without touching the selection; idle, it does nothing.
    pub fn abandon_gesture(&mut self, cx: &mut Context<Self>) {
        let effect = self.tools.abandon(&self.doc);
        self.effect(effect, cx);
    }

    /// Cancels the gesture in progress, or clears the selection when idle; nothing while a
    /// text session waits.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.text.is_some() {
            return;
        }
        let effect = self.tools.escape(&self.doc);
        self.effect(effect, cx);
    }

    /// Writes the committed board to `path`, only if the file is as `expect` or whatever is there
    /// for None; a drag's preview is never saved. Success marks the board saved; a refusal or a
    /// failure leaves it dirty and is returned for the window to act on.
    pub fn save_to(
        &mut self,
        path: &Path,
        expect: Option<Expect<'_>>,
        cx: &mut Context<Self>,
    ) -> Result<Saved, SaveError> {
        let board = self.doc.board();
        let saved = match expect {
            Some(expect) => save_expecting(path, board, expect)?,
            None => save(path, board)?,
        };
        self.doc.mark_saved();
        cx.notify();
        Ok(saved)
    }

    /// Whether no gesture is in progress, so the board may be replaced or reloaded.
    pub fn is_idle(&self) -> bool {
        self.tools.is_idle()
    }

    /// Marks the board as differing from its file, which changed or went away underneath it.
    pub fn mark_diverged(&mut self, cx: &mut Context<Self>) {
        self.doc.mark_diverged();
        cx.notify();
    }

    /// The wheel zooms about the cursor, or pans with Shift.
    fn scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(canvas) = self.view.canvas.get() else {
            return;
        };
        let at = event.position - canvas.origin;
        let cursor = (f64::from(f32::from(at.x)), f64::from(f32::from(at.y)));
        match wheel(event.delta, event.modifiers.shift) {
            Wheel::Zoom(f) => self.change_camera(cx, |c| c.zoom_about(cursor, f)),
            Wheel::Pan(dx, dy) => self.change_camera(cx, |c| c.pan(dx, dy)),
        }
    }
}

/// A layer over the whole overlay that takes every wheel event over it in the capture phase
/// and hands it to the board's `scroll`, so the kit input, which claims the wheel once its
/// text overflows, never scrolls itself.
fn wheel_catcher(editor: WeakEntity<BoardEditor>) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase.capture() && hitbox.should_handle_scroll(window) {
                    // A dropped editor has no board left to move; the wheel just stops here.
                    let _ = editor.update(cx, |editor, cx| editor.scroll(event, cx));
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .size_full()
}

/// The handle under world point `at` that a left press there would grab, measuring text
/// targets of bound arrow ends with `m`.
pub(crate) fn hovered(
    tools: &Tools,
    doc: &Document,
    at: (f64, f64),
    zoom: f64,
    m: &dyn TextMeasure,
) -> Option<Handle> {
    tools.press_handle(doc, at, zoom, m)
}

/// The hovered handle once `effect` has run: a gesture keeps it latched, and any effect that
/// leaves the tool idle drops it, since the handle target may have moved or gone.
pub(crate) fn hover_after(tools: &Tools, effect: &Effect, hover: Option<Handle>) -> Option<Handle> {
    let settled = tools.is_idle() && !matches!(effect, Effect::None);
    if settled { None } else { hover }
}

/// The element painted as a draft over the board: the shape being drawn, else the element
/// being resized, whose original the canvas leaves out.
pub(crate) fn painted_draft(tools: &Tools) -> Option<&Element> {
    tools.draft().or_else(|| tools.resizing())
}

/// The draft the canvas paints: the pen's cached ink, else the shape being drawn or resized,
/// built for this frame.
pub(crate) fn drafted(
    tools: &Tools,
    doc: &Document,
    m: &dyn TextMeasure,
) -> Option<(Element, Arc<Draft>)> {
    if let Some((e, d)) = tools.ink() {
        return Some((e.clone(), Arc::clone(d)));
    }
    painted_draft(tools).map(|e| (e.clone(), Arc::new(Scene::draft(e, doc.board(), m))))
}

/// Leaves a stroke the pen just committed unselected, so the pen draws on; other tools' commits
/// keep their selection.
pub(crate) fn settle_pen(tools: &Tools, doc: &mut Document) {
    if tools.active() == ToolKind::Pen {
        doc.select(Selection::default());
    }
}

/// Readies the tools for a press of `button`: an idle middle press drops the arrow tool's
/// hover hint, which the pan would otherwise leave painted. Returns abandon's effect for
/// that case, else `Effect::None`.
pub(crate) fn before_press(tools: &mut Tools, doc: &Document, button: Button) -> Effect {
    if button == Button::Middle && tools.is_idle() {
        return tools.abandon(doc);
    }
    Effect::None
}

/// The arrows that follow the gesture in progress, drafted where they land: those bound to
/// the resize draft, or to the `move_overrides` of the move preview. Empty when idle.
pub(crate) fn following(
    tools: &Tools,
    doc: &Document,
    m: &dyn TextMeasure,
) -> Vec<(ElementId, Draft)> {
    // The tool never starts a gesture on a read-only board; the guard keeps that true here.
    if doc.is_read_only() {
        return Vec::new();
    }
    if let Some(e) = tools.resizing() {
        return doc
            .scene()
            .dependents(doc.board(), std::slice::from_ref(e), m);
    }
    tools.preview().map_or_else(Vec::new, |(dx, dy)| {
        let overrides = move_overrides(doc, dx, dy);
        doc.scene().dependents(doc.board(), &overrides, m)
    })
}

/// The move preview's overrides: every selected arrow and every selected element some arrow
/// is bound to, each shifted by `(dx, dy)`; nothing else is cloned.
pub(crate) fn move_overrides(doc: &Document, dx: i32, dy: i32) -> Vec<Element> {
    // A selected arrow must be an override even when unbound, or the preview would move its
    // free ends and its draft would move them again.
    doc.selection()
        .iter()
        .filter_map(|id| doc.board().get(id))
        .filter(|e| {
            matches!(e.kind, Kind::Arrow(_)) || doc.scene().bound_to(&e.id).next().is_some()
        })
        .map(|e| shifted(e, dx, dy))
        .collect()
}

/// `e` moved by `(dx, dy)` whole units, saturating; bound arrow ends stay as they are.
fn shifted(e: &Element, dx: i32, dy: i32) -> Element {
    let shift = |p: &mut Point| *p = Point::new(p.x.saturating_add(dx), p.y.saturating_add(dy));
    let mut copy = e.clone();
    match &mut copy.kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => shift(&mut b.at),
        Kind::Line(p) | Kind::Freedraw(p) => shift(&mut p.at),
        Kind::Text(t) => shift(&mut t.at),
        Kind::Arrow(a) => {
            for end in [&mut a.from, &mut a.to] {
                if let ArrowEnd::Free(p) = end {
                    shift(p);
                }
            }
        }
        _ => {}
    }
    copy
}

impl Render for BoardEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wrapped = self.wrapped(window, cx);
        let overlay = self.overlay(wrapped, window, cx);
        div()
            .id("board")
            .test_support()
            .track_focus(&self.focus)
            .key_context(EDITOR_CONTEXT)
            .on_action(cx.listener(|this, _: &DeleteSelection, _, cx| this.delete_selection(cx)))
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.history(false, cx)))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.history(true, cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.cancel(cx)))
            .on_action(cx.listener(|this, _: &PickSelect, w, cx| {
                this.pick(ToolKind::Select, w, cx);
            }))
            .on_action(cx.listener(|this, _: &PickRect, w, cx| this.pick(ToolKind::Rect, w, cx)))
            .on_action(cx.listener(|this, _: &PickDiamond, w, cx| {
                this.pick(ToolKind::Diamond, w, cx);
            }))
            .on_action(cx.listener(|this, _: &PickEllipse, w, cx| {
                this.pick(ToolKind::Ellipse, w, cx);
            }))
            .on_action(cx.listener(|this, _: &PickArrow, w, cx| this.pick(ToolKind::Arrow, w, cx)))
            .on_action(cx.listener(|this, _: &PickLine, w, cx| this.pick(ToolKind::Line, w, cx)))
            .on_action(cx.listener(|this, _: &PickText, w, cx| this.pick(ToolKind::Text, w, cx)))
            .on_action(cx.listener(|this, _: &PickPen, w, cx| this.pick(ToolKind::Pen, w, cx)))
            .on_action(cx.listener(|this, _: &EditSelection, w, cx| this.enter_text(w, cx)))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &CutSelection, _, cx| this.cut_selection(cx)))
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &DuplicateSelection, _, cx| {
                this.duplicate_selection(cx);
            }))
            .relative()
            .size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::press))
            // Hover moves only: once a gesture runs, the canvas's window listeners carry its
            // moves and release wherever the pointer goes.
            .on_mouse_move(cx.listener(|this, e, _, cx| {
                if this.tools.is_idle() {
                    this.pointer_moved(e, cx);
                    this.track_hover(e, cx);
                }
            }))
            .on_scroll(cx.listener(|this, e, _, cx| this.scroll(e, cx)))
            .child(
                BoardElement::new(cx.entity(), Rc::clone(&self.view))
                    .with_draft(drafted(&self.tools, &self.doc, &*self.measure))
                    .with_followers(following(&self.tools, &self.doc, &*self.measure))
                    .with_editing(self.text.as_ref().and_then(|s| s.start.hidden.clone())),
            )
            .children(overlay)
            .child(toolbar(
                self.tools.active(),
                self.doc.is_read_only(),
                cx.entity().downgrade(),
            ))
            .children(card_rows(&self.doc, &self.tools).map(|rows| {
                style_card(
                    rows,
                    self.doc.is_read_only(),
                    self.tools.fill_style(),
                    cx.entity().downgrade(),
                )
            }))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use placemat_core::board::{
        Anchor, Arrow, ArrowEnd, Board, Boxed, Colour, Element, ElementId, Kind, LIMITS, Limit,
        Path, Point, Rng, Seed, Size, VERSION, ZKey, load, write,
    };
    use placemat_core::edit::{
        Button, Document, Edit, EditError, Effect, Geometry, Handle, Pointer, Selection,
        StylePatch, ToolKind, Tools,
    };
    use placemat_core::scene::{FixedAdvance, Scene};

    use super::{
        Says, banner, before_press, drafted, following, hover_after, hovered, may_restyle,
        move_overrides, painted_draft, refusal, says, settle_pen, style_edit,
    };

    const MEASURE: FixedAdvance = FixedAdvance::new(0.6, 1.25);

    fn boxed(id: &str, z: &str, w: i32) -> Element {
        Element::new(
            ElementId::new(id).unwrap(),
            Seed::new(1).unwrap(),
            ZKey::new(z).unwrap(),
            Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(w, 100))),
        )
    }

    #[test]
    fn each_named_limit_gets_its_own_words() {
        let mut top = Board::new();
        top.insert(boxed("top", &"z".repeat(64), 100)).unwrap();
        let order = top.next_z().unwrap_err();
        assert_eq!(
            refusal(&order),
            "There is no room to stack another shape on top"
        );

        let range = Board::new()
            .insert(boxed("wide", "a1", 1 << 25))
            .unwrap_err();
        assert_eq!(
            refusal(&range),
            "That shape reaches too far from the middle of the board"
        );

        let mut full = Board::new();
        for i in 0..LIMITS.elements {
            full.insert(boxed(&format!("e{i}"), "a1", 100)).unwrap();
        }
        let cap = full.insert(boxed("one-more", "a1", 100)).unwrap_err();
        assert_eq!(refusal(&cap), "This board holds as many shapes as it can");
    }

    #[test]
    fn any_other_limit_falls_back_to_the_plain_refusal() {
        let long = Element::new(
            ElementId::new("long").unwrap(),
            Seed::new(1).unwrap(),
            ZKey::new("a1").unwrap(),
            Kind::Line(Path::new(
                Point::new(0, 0),
                vec![Point::new(0, 0); LIMITS.points_per_element + 1],
            )),
        );
        let points = Board::new().insert(long).unwrap_err();
        assert_eq!(points.limit, Limit::PointsPerElement);
        assert_eq!(refusal(&points), "Could not add the shape");
    }

    const RANGE: &str = "That shape reaches too far from the middle of the board";

    #[test]
    fn a_resize_refused_for_range_says_why() {
        let mut doc = doc_with_a(false);
        let resize = Edit::Resize {
            id: ElementId::new("a").unwrap(),
            geometry: Geometry::Box {
                at: Point::new(0, 0),
                size: Size::new(1 << 25, 100),
            },
        };
        let kind = says(&resize);
        let err = doc.apply(resize, &MEASURE).unwrap_err();
        assert_eq!(banner(kind, &err), Some(RANGE));
    }

    #[test]
    fn an_insert_keeps_its_words_and_other_edits_stay_silent() {
        let range = Board::new()
            .insert(boxed("wide", "a1", 1 << 25))
            .unwrap_err();
        let limit = EditError::Limit(range);
        let insert = says(&Edit::Insert {
            elements: Vec::new(),
        });
        let resize = says(&Edit::Resize {
            id: ElementId::new("a").unwrap(),
            geometry: Geometry::Box {
                at: Point::new(0, 0),
                size: Size::new(1, 1),
            },
        });
        let shift = says(&Edit::Translate {
            ids: Vec::new(),
            dx: 1,
            dy: 0,
        });
        assert_eq!(banner(insert, &limit), Some(RANGE));
        assert_eq!(
            banner(insert, &EditError::ReadOnly),
            Some("Could not add the shape")
        );
        assert_eq!(banner(resize, &EditError::ReadOnly), None);
        assert_eq!(banner(shift, &limit), None);
    }

    /// A document over the 200 x 100 box `a` at the origin, selected; `read_only` writes the
    /// header one version past this build, so the board opens read-only.
    fn doc_with_a(read_only: bool) -> Document {
        let mut board = Board::new();
        board.insert(boxed("a", "a1", 200)).unwrap();
        let version = VERSION + u32::from(read_only);
        let text = write(&board).unwrap().replacen(
            &format!("version={VERSION}"),
            &format!("version={version}"),
            1,
        );
        let loaded = load(text.as_bytes()).unwrap();
        let scene = Scene::build(&loaded.board, &MEASURE);
        let mut doc = Document::new(loaded, scene);
        doc.select([ElementId::new("a").unwrap()].into_iter().collect());
        doc
    }

    #[test]
    fn a_resize_in_progress_is_the_painted_draft() {
        let doc = doc_with_a(false);
        let mut tools = Tools::new(Rng::seeded(7));
        assert!(painted_draft(&tools).is_none());
        // The south-east handle sits 4 px outside (200, 100) at zoom 1.
        let down = Pointer::Down {
            at: (204.0, 104.0),
            button: Button::Left,
            shift: false,
            no_bind: false,
        };
        tools.pointer(&doc, down, 1.0, &MEASURE);
        let drag = Pointer::Move {
            at: (234.0, 124.0),
            held: true,
            shift: false,
            no_bind: false,
        };
        tools.pointer(&doc, drag, 1.0, &MEASURE);
        let draft = painted_draft(&tools).expect("the resize draft");
        assert_eq!(draft.id.as_str(), "a");
        let Kind::Rect(b) = &draft.kind else {
            panic!("not a box: {draft:?}")
        };
        assert_eq!((b.size.w, b.size.h), (230, 120));
    }

    #[test]
    fn the_hovered_handle_follows_the_press_hit_rule() {
        let doc = doc_with_a(false);
        let tools = Tools::new(Rng::seeded(7));
        assert_eq!(
            hovered(&tools, &doc, (204.0, 104.0), 1.0, &MEASURE),
            Some(Handle::Se)
        );
        assert_eq!(
            hovered(&tools, &doc, (208.5, 104.0), 1.0, &MEASURE),
            Some(Handle::Se)
        );
        assert_eq!(hovered(&tools, &doc, (208.6, 104.0), 1.0, &MEASURE), None);
        assert_eq!(
            hovered(&tools, &doc, (100.0, 50.0), 1.0, &MEASURE),
            None,
            "the body is not a handle"
        );
        let read_only = doc_with_a(true);
        assert_eq!(
            hovered(&tools, &read_only, (204.0, 104.0), 1.0, &MEASURE),
            None
        );
    }

    #[test]
    fn the_hovered_handle_latches_through_a_gesture_and_drops_when_it_ends() {
        let doc = doc_with_a(false);
        let mut tools = Tools::new(Rng::seeded(7));
        let se = (204.0, 104.0);
        let mut hover = hovered(&tools, &doc, se, 1.0, &MEASURE);
        assert_eq!(hover, Some(Handle::Se));
        let feed = |tools: &mut Tools, ev, hover: Option<Handle>| {
            let effect = tools.pointer(&doc, ev, 1.0, &MEASURE);
            hover_after(tools, &effect, hover)
        };
        let down = Pointer::Down {
            at: se,
            button: Button::Left,
            shift: false,
            no_bind: false,
        };
        hover = feed(&mut tools, down, hover);
        let drag = Pointer::Move {
            at: (234.0, 124.0),
            held: true,
            shift: false,
            no_bind: false,
        };
        hover = feed(&mut tools, drag, hover);
        assert_eq!(hover, Some(Handle::Se), "latched while dragging");
        let up = Pointer::Up {
            at: (234.0, 124.0),
            button: Button::Left,
        };
        hover = feed(&mut tools, up, hover);
        assert_eq!(hover, None, "the commit drops it");

        hover = feed(&mut tools, down, Some(Handle::Se));
        hover = feed(&mut tools, drag, hover);
        let effect = tools.escape(&doc);
        assert_eq!(hover_after(&tools, &effect, hover), None, "Escape drops it");

        let ids = [ElementId::new("a").unwrap()].into_iter().collect();
        let delete = Effect::Commit(Edit::Delete { ids });
        let kept = hover_after(&tools, &delete, Some(Handle::Se));
        assert_eq!(kept, None, "a keyboard delete drops it");
    }

    #[test]
    fn a_creation_tool_shows_no_resize_cursor_over_a_selected_handle() {
        let doc = doc_with_a(false);
        let mut tools = Tools::new(Rng::seeded(7));
        tools.set(ToolKind::Rect, &doc);
        assert_eq!(doc.selection().len(), 1, "a stays selected");
        assert_eq!(hovered(&tools, &doc, (204.0, 104.0), 1.0, &MEASURE), None);
    }

    fn red_stroke() -> StylePatch {
        let mut p = StylePatch::default();
        p.stroke_colour = Some(Colour::rgb(0xe0, 0x31, 0x31));
        p
    }

    #[test]
    fn a_style_pick_restyles_the_selection_as_one_edit() {
        let mut doc = doc_with_a(false);
        let edit = style_edit(&doc, red_stroke()).expect("a selection gets an edit");
        assert_eq!(says(&edit), Says::Style);
        assert!(doc.apply(edit, &MEASURE).unwrap(), "the stroke changed");
        let a = doc.board().get(&ElementId::new("a").unwrap()).unwrap();
        assert_eq!(a.stroke.colour, Colour::rgb(0xe0, 0x31, 0x31));
        assert!(doc.undo(&MEASURE), "one undo step");
        let a = doc.board().get(&ElementId::new("a").unwrap()).unwrap();
        assert_eq!(
            a.stroke.colour,
            Colour::rgb(0x1e, 0x1e, 0x1e),
            "undo restores the old stroke"
        );
        doc.select(Selection::default());
        assert!(
            style_edit(&doc, red_stroke()).is_none(),
            "nothing selected, nothing to edit"
        );
    }

    #[test]
    fn a_restyle_waits_for_the_gesture_and_needs_a_writable_board() {
        let doc = doc_with_a(false);
        let mut tools = Tools::new(Rng::seeded(7));
        assert!(may_restyle(&tools, &doc));
        let down = Pointer::Down {
            at: (204.0, 104.0),
            button: Button::Left,
            shift: false,
            no_bind: false,
        };
        tools.pointer(&doc, down, 1.0, &MEASURE);
        let drag = Pointer::Move {
            at: (234.0, 124.0),
            held: true,
            shift: false,
            no_bind: false,
        };
        tools.pointer(&doc, drag, 1.0, &MEASURE);
        assert!(!may_restyle(&tools, &doc), "a resize is running");
        assert!(
            !may_restyle(&Tools::new(Rng::seeded(7)), &doc_with_a(true)),
            "read-only"
        );
    }

    #[test]
    fn a_style_refused_by_a_limit_says_why_and_read_only_stays_silent() {
        let mut doc = doc_with_a(false);
        let mut wide = StylePatch::default();
        wide.width = Some(1001);
        let edit = style_edit(&doc, wide).unwrap();
        let kind = says(&edit);
        let err = doc.apply(edit, &MEASURE).unwrap_err();
        assert_eq!(banner(kind, &err), Some(RANGE));
        assert_eq!(banner(Says::Style, &EditError::ReadOnly), None);
    }

    /// The box `id` at `at` with `size`.
    fn sized(id: &str, z: &str, at: (i32, i32), size: (i32, i32)) -> Element {
        Element::new(
            ElementId::new(id).unwrap(),
            Seed::new(1).unwrap(),
            ZKey::new(z).unwrap(),
            Kind::Rect(Boxed::new(
                Point::new(at.0, at.1),
                Size::new(size.0, size.1),
            )),
        )
    }

    /// `a` as given, box b at x 400, and arrow x from the middle of a's right side to the
    /// middle of b's left side.
    fn linked(a: Element) -> Board {
        let end = |t: &str, ax: u16| ArrowEnd::Bound {
            target: ElementId::new(t).unwrap(),
            anchor: Anchor::new(ax, 5_000),
        };
        let x = Element::new(
            ElementId::new("x").unwrap(),
            Seed::new(2).unwrap(),
            ZKey::new("a3").unwrap(),
            Kind::Arrow(Arrow::new(end("a", 10_000), end("b", 0))),
        );
        let mut board = Board::new();
        board.insert(a).unwrap();
        board
            .insert(sized("b", "a2", (400, 0), (200, 100)))
            .unwrap();
        board.insert(x).unwrap();
        board
    }

    /// A writable document over `linked` with a at the origin and `ids` selected.
    fn linked_doc(ids: &[&str]) -> Document {
        let board = linked(sized("a", "a1", (0, 0), (200, 100)));
        let loaded = load(write(&board).unwrap().as_bytes()).unwrap();
        let scene = Scene::build(&loaded.board, &MEASURE);
        let mut doc = Document::new(loaded, scene);
        doc.select(ids.iter().map(|i| ElementId::new(i).unwrap()).collect());
        doc
    }

    fn left_down(at: (f64, f64)) -> Pointer {
        Pointer::Down {
            at,
            button: Button::Left,
            shift: false,
            no_bind: false,
        }
    }

    fn held_move(at: (f64, f64)) -> Pointer {
        Pointer::Move {
            at,
            held: true,
            shift: false,
            no_bind: false,
        }
    }

    /// A left release at `at`.
    fn release(at: (f64, f64)) -> Pointer {
        Pointer::Up {
            at,
            button: Button::Left,
        }
    }

    /// `doc_with_a` with `kind` picked and its selection cleared.
    fn picked(kind: ToolKind) -> (Tools, Document) {
        let mut doc = doc_with_a(false);
        let mut tools = Tools::new(Rng::seeded(7));
        if let Effect::Select(s) = tools.set(kind, &doc) {
            doc.select(s);
        }
        (tools, doc)
    }

    #[test]
    fn the_pen_draft_is_its_cached_ink() {
        let (mut tools, doc) = picked(ToolKind::Pen);
        tools.pointer(&doc, left_down((300.0, 300.0)), 1.0, &MEASURE);
        tools.pointer(&doc, held_move((340.0, 320.0)), 1.0, &MEASURE);
        let (e, d) = drafted(&tools, &doc, &MEASURE).expect("the pen's draft");
        let (cached, outline) = tools.ink().expect("the pen's ink");
        assert_eq!(&e, cached);
        assert!(
            Arc::ptr_eq(&d, outline),
            "the canvas reuses the cached outline"
        );
    }

    #[test]
    fn a_shape_draft_is_built_for_the_frame() {
        let (mut tools, doc) = picked(ToolKind::Rect);
        tools.pointer(&doc, left_down((300.0, 300.0)), 1.0, &MEASURE);
        tools.pointer(&doc, held_move((400.0, 380.0)), 1.0, &MEASURE);
        let (e, d) = drafted(&tools, &doc, &MEASURE).expect("the rect draft");
        assert_eq!(*d, Scene::draft(&e, doc.board(), &MEASURE));
        assert!(drafted(&Tools::new(Rng::seeded(7)), &doc, &MEASURE).is_none());
    }

    #[test]
    fn a_pen_stroke_is_left_unselected_and_the_pen_stays() {
        let (mut tools, mut doc) = picked(ToolKind::Pen);
        tools.pointer(&doc, left_down((300.0, 300.0)), 1.0, &MEASURE);
        tools.pointer(&doc, held_move((340.0, 320.0)), 1.0, &MEASURE);
        let Effect::Commit(edit) = tools.pointer(&doc, release((340.0, 320.0)), 1.0, &MEASURE)
        else {
            panic!("the release commits");
        };
        doc.apply(edit, &MEASURE).unwrap();
        assert_eq!(doc.selection().len(), 1, "an insert selects what it added");
        settle_pen(&tools, &mut doc);
        assert!(doc.selection().is_empty());
        assert_eq!(tools.active(), ToolKind::Pen);
    }

    #[test]
    fn other_commits_keep_their_selection() {
        let (mut tools, mut doc) = picked(ToolKind::Rect);
        tools.pointer(&doc, left_down((300.0, 300.0)), 1.0, &MEASURE);
        tools.pointer(&doc, held_move((400.0, 380.0)), 1.0, &MEASURE);
        let Effect::Commit(edit) = tools.pointer(&doc, release((400.0, 380.0)), 1.0, &MEASURE)
        else {
            panic!("the release commits");
        };
        doc.apply(edit, &MEASURE).unwrap();
        settle_pen(&tools, &mut doc);
        assert_eq!(doc.selection().len(), 1, "a drawn rect stays selected");
    }

    /// Arrow x drafted on `board`, as the committed board would paint it.
    fn x_on(board: &Board) -> placemat_core::scene::Draft {
        let x = board.get(&ElementId::new("x").unwrap()).unwrap();
        Scene::draft(x, board, &MEASURE)
    }

    #[test]
    fn a_move_drafts_the_arrows_bound_to_the_selection_where_they_land() {
        let doc = linked_doc(&["a"]);
        let mut tools = Tools::new(Rng::seeded(7));
        assert!(following(&tools, &doc, &MEASURE).is_empty(), "idle");
        tools.pointer(&doc, left_down((100.0, 50.0)), 1.0, &MEASURE);
        tools.pointer(&doc, held_move((100.0, 150.0)), 1.0, &MEASURE);
        assert_eq!(tools.preview(), Some((0, 100)));
        let got = following(&tools, &doc, &MEASURE);
        let landed = linked(sized("a", "a1", (0, 100), (200, 100)));
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].0.as_str(), "x");
        assert_eq!(got[0].1, x_on(&landed));
        assert_ne!(got[0].1, x_on(doc.board()), "the draft moved with a");
    }

    #[test]
    fn a_selected_arrow_moves_with_the_preview_and_is_not_drafted_again() {
        let doc = linked_doc(&["a", "x"]);
        let mut tools = Tools::new(Rng::seeded(7));
        tools.pointer(&doc, left_down((100.0, 50.0)), 1.0, &MEASURE);
        tools.pointer(&doc, held_move((100.0, 150.0)), 1.0, &MEASURE);
        assert_eq!(tools.preview(), Some((0, 100)));
        assert!(following(&tools, &doc, &MEASURE).is_empty());
    }

    #[test]
    fn a_resize_drafts_the_arrows_bound_to_the_resized_box() {
        let doc = linked_doc(&["a"]);
        let mut tools = Tools::new(Rng::seeded(7));
        // The south-east handle sits 4 px outside (200, 100) at zoom 1.
        tools.pointer(&doc, left_down((204.0, 104.0)), 1.0, &MEASURE);
        tools.pointer(&doc, held_move((234.0, 124.0)), 1.0, &MEASURE);
        let draft = tools.resizing().expect("a resize runs").clone();
        let got = following(&tools, &doc, &MEASURE);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].0.as_str(), "x");
        assert_eq!(got[0].1, x_on(&linked(draft)));
        assert_ne!(got[0].1, x_on(doc.board()), "the draft follows the new box");
    }

    /// Ids of `v`, sorted.
    fn names(v: &[Element]) -> Vec<String> {
        let mut n: Vec<String> = v.iter().map(|e| e.id.as_str().to_owned()).collect();
        n.sort();
        n
    }

    #[test]
    fn a_select_all_move_overrides_only_the_bound_shapes_and_the_arrows() {
        // The linked pair beside 2,000 loose boxes that nothing is bound to.
        let mut board = linked(sized("a", "a1", (0, 0), (200, 100)));
        for i in 0..2_000 {
            let at = (1_000 + 40 * (i % 50), 200 + 40 * (i / 50));
            board
                .insert(sized(&format!("g{i:04}"), "a1", at, (20, 20)))
                .unwrap();
        }
        let loaded = load(write(&board).unwrap().as_bytes()).unwrap();
        let scene = Scene::build(&loaded.board, &MEASURE);
        let mut doc = Document::new(loaded, scene);
        let all: Selection = doc.board().elements().map(|e| e.id.clone()).collect();
        let boxes: Selection = all.iter().filter(|i| i.as_str() != "x").cloned().collect();

        doc.select(boxes);
        assert_eq!(names(&move_overrides(&doc, 0, 100)), ["a", "b"]);
        let mut tools = Tools::new(Rng::seeded(7));
        tools.pointer(&doc, left_down((100.0, 50.0)), 1.0, &MEASURE);
        tools.pointer(&doc, held_move((100.0, 150.0)), 1.0, &MEASURE);
        assert_eq!(tools.preview(), Some((0, 100)));
        let got = following(&tools, &doc, &MEASURE);
        let ids: Vec<&str> = got.iter().map(|(i, _)| i.as_str()).collect();
        assert_eq!(ids, ["x"], "only the bound arrow follows");

        doc.select(all);
        assert_eq!(names(&move_overrides(&doc, 0, 100)), ["a", "b", "x"]);
        assert!(
            following(&tools, &doc, &MEASURE).is_empty(),
            "a selected arrow moves with the preview"
        );
    }

    #[test]
    fn an_override_is_shifted_and_its_bound_ends_stay() {
        let doc = linked_doc(&["a", "x"]);
        let moved = move_overrides(&doc, 5, -7);
        let a = moved.iter().find(|e| e.id.as_str() == "a").unwrap();
        assert_eq!(*a, sized("a", "a1", (5, -7), (200, 100)));
        let x = moved.iter().find(|e| e.id.as_str() == "x").unwrap();
        assert_eq!(
            x,
            doc.board().get(&ElementId::new("x").unwrap()).unwrap(),
            "both ends bound"
        );
    }

    #[test]
    fn a_middle_press_drops_the_arrow_tools_hover_hint_and_a_left_press_keeps_it() {
        let doc = doc_with_a(false);
        let mut tools = Tools::new(Rng::seeded(7));
        tools.set(ToolKind::Arrow, &doc);
        let hover = Pointer::Move {
            at: (195.0, 50.0),
            held: false,
            shift: false,
            no_bind: false,
        };
        tools.pointer(&doc, hover, 1.0, &MEASURE);
        let a = ElementId::new("a").unwrap();
        assert_eq!(
            tools.bind_hint(),
            Some(a.clone()),
            "5 px inside a's right side"
        );
        assert_eq!(before_press(&mut tools, &doc, Button::Left), Effect::None);
        assert_eq!(tools.bind_hint(), Some(a));
        assert_eq!(
            before_press(&mut tools, &doc, Button::Middle),
            Effect::Redraw
        );
        assert_eq!(tools.bind_hint(), None);
    }

    /// The canvas plans with the store the open task filled, and builds what that lacks.
    #[gpui_kit::test]
    fn the_canvas_paints_the_fills_the_board_was_opened_with(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::AppContext as _;
        use gpui_kit::test::TestWindowExt as _;

        use super::{BoardEditor, FillStore, Rc, TextMeasure};
        cx.update(|cx| {
            crate::theme::init_kit(cx);
            crate::theme::install(cx);
            crate::viewer::init(cx);
        });
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../placemat-core/tests/fixtures/boards/perf/grid-1000.board");
        let measure: Arc<dyn TextMeasure> = Arc::new(MEASURE);
        let opened = crate::viewer::open::open_board(path, Arc::clone(&measure)).unwrap();
        let ready = opened.fills.built();
        assert_eq!(ready.0, 201, "every fill was built while opening");
        let editor = cx.new(|cx| BoardEditor::new(opened, measure, cx));
        let view = editor.read_with(cx, |e, _| Rc::clone(&e.view));
        assert_eq!(view.fills.borrow().built(), ready, "the store came along");
        let shown = editor.clone();
        let opening = cx.update(|cx| {
            gpui_kit::open_window(gpui_kit::WindowOptions::default(), cx, |_, _| shown)
        });
        cx.run_until_parked();
        drop(opening);
        let win = cx.windows()[0];
        let frame = |cx: &mut gpui_kit::TestAppContext| {
            cx.update_window(win, |_, w, cx| w.render_frame(cx))
                .unwrap();
            cx.run_until_parked();
        };
        frame(cx);
        assert!(view.canvas.get().is_some(), "a frame was drawn");
        assert_eq!(view.fills.borrow().built(), ready, "it built nothing more");
        view.fills.replace(FillStore::default());
        editor.update(cx, |_, cx| cx.notify());
        frame(cx);
        assert_eq!(
            view.fills.borrow().built(),
            ready,
            "an empty store fills again"
        );
    }
}
