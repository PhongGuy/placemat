//! The board editor: the view that owns an opened board, its camera and the canvas focus.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{
    Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Render, ScrollEvent,
    Styled as _, TestSupportExt as _, Window, div,
};
use placemat_core::board::Board;
use placemat_core::edit::{Document, Effect, Pointer, SelectTool};
use placemat_core::scene::{Camera, Framing, TextMeasure};

use crate::viewer::element::BoardElement;
use crate::viewer::input::{Wheel, move_pointer, tool_button, wheel, window_px, world_at};
use crate::viewer::open::OpenedBoard;

/// The view state the editor shares with the canvas element, which fits the camera to the
/// canvas bounds until the user pans or zooms.
#[derive(Default)]
pub(crate) struct ViewState {
    /// Who owns the camera: the fit, which follows the canvas size, or the user.
    pub(crate) framing: Cell<Framing>,
    /// The canvas bounds from the last frame, None before the first.
    pub(crate) canvas: Cell<Option<Bounds<Pixels>>>,
    /// Whether the last frame's budget cut any detail or label.
    pub(crate) budget_hit: Cell<bool>,
}

/// A board opened in the window, viewed through a pan-and-zoom camera.
pub struct BoardEditor {
    view: Rc<ViewState>,
    focus: FocusHandle,
    /// The board as edited, its scene and its selection.
    doc: Document,
    /// The gesture in progress: left selects and moves, middle pans.
    tool: SelectTool,
    /// Lays out label text when an edit rebuilds part of the scene.
    measure: Arc<dyn TextMeasure>,
}

impl BoardEditor {
    /// An editor over `opened` with no camera yet: the first frame fits the board. `measure`
    /// is the one the board was opened with, so edited labels lay out alike.
    pub fn new(opened: OpenedBoard, measure: Arc<dyn TextMeasure>, cx: &mut Context<Self>) -> Self {
        Self {
            view: Rc::new(ViewState::default()),
            focus: cx.focus_handle(),
            doc: Document::new(opened.loaded, opened.scene),
            tool: SelectTool::default(),
            measure,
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

    /// The select tool, for painting its drag preview and marquee.
    #[expect(
        dead_code,
        reason = "the canvas element does not paint the preview yet"
    )]
    pub(crate) fn tool(&self) -> &SelectTool {
        &self.tool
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
        cx.notify();
    }

    /// Hands the camera back to the fit, which follows the canvas size until the next pan or
    /// zoom.
    pub fn fit(&mut self, cx: &mut Context<Self>) {
        self.view.framing.set(Framing::Unfitted);
        cx.notify();
    }

    /// Applies `change` to the camera as the user's own; while no fit is drawn, input does nothing.
    fn change_camera(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Camera)) {
        if let Some(mut camera) = self.view.framing.get().camera() {
            change(&mut camera);
            self.set_camera(camera, cx);
        }
    }

    /// The canvas origin in window px and the camera, or None before the first frame fits
    /// one; until then pointer input does nothing.
    fn placed(&self) -> Option<((f64, f64), Camera)> {
        let canvas = self.view.canvas.get()?;
        Some((window_px(canvas.origin), self.view.framing.get().camera()?))
    }

    /// A press focuses the board, so its keys reach it, and starts the button's gesture.
    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let (Some(button), Some((origin, camera))) = (tool_button(event.button), self.placed())
        else {
            return;
        };
        let at = world_at(window_px(event.position), origin, camera);
        let shift = event.modifiers.shift;
        self.pointer(Pointer::Down { at, button, shift }, cx);
    }

    /// Every pointer move reaches the tool here, built by `move_pointer`.
    fn pointer_moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some((origin, camera)) = self.placed() {
            self.pointer(move_pointer(event, origin, camera), cx);
        }
    }

    /// A release ends the button's gesture: a click, a commit, a marquee pick or a pan.
    fn release(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let (Some(button), Some((origin, camera))) = (tool_button(event.button), self.placed())
        else {
            return;
        };
        let at = world_at(window_px(event.position), origin, camera);
        self.pointer(Pointer::Up { at, button }, cx);
    }

    /// Feeds one pointer event to the tool at the current zoom and carries out its effect. A
    /// refused edit is dropped: the read-only banner already says why.
    fn pointer(&mut self, ev: Pointer, cx: &mut Context<Self>) {
        match self.tool.pointer(&self.doc, ev, self.camera().zoom) {
            Effect::None => {}
            Effect::Select(s) => {
                self.doc.select(s);
                cx.notify();
            }
            Effect::Commit(e) => {
                let _ = self.doc.apply(e, &*self.measure);
                cx.notify();
            }
            Effect::Pan {
                screen_dx,
                screen_dy,
            } => self.change_camera(cx, |c| c.pan(screen_dx, screen_dy)),
            Effect::Redraw | _ => cx.notify(),
        }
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

impl Render for BoardEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("board")
            .test_support()
            .track_focus(&self.focus)
            .key_context("BoardEditor")
            .size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::press))
            .on_mouse_move(cx.listener(|this, e, _, cx| this.pointer_moved(e, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e, _, cx| this.release(e, cx)),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, e, _, cx| this.release(e, cx)),
            )
            .on_scroll(cx.listener(|this, e, _, cx| this.scroll(e, cx)))
            .child(BoardElement::new(cx.entity(), Rc::clone(&self.view)))
    }
}
