//! The board editor: the view that owns an opened board, its camera and the canvas focus.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Point, Render, ScrollEvent,
    Styled as _, TestSupportExt as _, Window, div,
};
use placemat_core::board::Board;
use placemat_core::edit::Document;
use placemat_core::scene::{Camera, Framing};

use crate::viewer::element::BoardElement;
use crate::viewer::input::{Wheel, wheel};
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
    /// The pointer position at the last step of a left-button drag, None when no drag is live.
    drag: Option<Point<Pixels>>,
    /// The board as edited, its scene and its selection.
    doc: Document,
}

impl BoardEditor {
    /// An editor over `opened` with no camera yet: the first frame fits the board.
    pub fn new(opened: OpenedBoard, cx: &mut Context<Self>) -> Self {
        Self {
            view: Rc::new(ViewState::default()),
            focus: cx.focus_handle(),
            drag: None,
            doc: Document::new(opened.loaded, opened.scene),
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

    /// A left press focuses the board, so its keys reach it, and starts a drag.
    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.drag = Some(event.position);
    }

    /// Pans by the pointer's step while the left button stays down; a move without it ends
    /// the drag, which covers a release the board never saw.
    fn drag_to(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(last) = self.drag.filter(|_| event.dragging()) else {
            self.drag = None;
            return;
        };
        self.drag = Some(event.position);
        let step = event.position - last;
        self.change_camera(cx, |c| {
            c.pan(f64::from(f32::from(step.x)), f64::from(f32::from(step.y)));
        });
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
            .on_mouse_move(cx.listener(|this, e, _, cx| this.drag_to(e, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag = None),
            )
            .on_scroll(cx.listener(|this, e, _, cx| this.scroll(e, cx)))
            .child(BoardElement::new(cx.entity(), Rc::clone(&self.view)))
    }
}
