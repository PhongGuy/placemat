//! A board open in a test window, with the canvas's own gestures and its element drawn alone.

use std::cell::Cell;
use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, AppContext as _, AvailableSpace, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, TestAppContext, VisualTestContext, WindowOptions,
};
use placemat_core::edit::{Handle, handles};
use placemat_core::scene::TextMeasure;

use super::*;
use crate::viewer::editor::{drafted, following};
use crate::viewer::open::open_board;

/// The canvas element, timed, which hands its frame back instead of painting it unless `paints`.
pub(super) struct Alone {
    pub(super) canvas: BoardElement,
    pub(super) paints: bool,
    pub(super) took: Rc<Cell<Duration>>,
    pub(super) text: Rc<Cell<Text>>,
}

/// The label lines a frame draws and their glyphs, in all and on the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Text {
    pub(super) lines: usize,
    pub(super) glyphs: usize,
    pub(super) seen: usize,
}

impl Text {
    fn of(frame: &Frame, canvas: Bounds<Pixels>) -> Self {
        let mut text = Self::default();
        for draw in &frame.draws {
            if let Draw::Text(line) = draw {
                text.lines += 1;
                for glyph in line.layout.runs.iter().flat_map(|run| &run.glyphs) {
                    text.glyphs += 1;
                    let at = line.origin + glyph.position;
                    text.seen += usize::from(canvas.contains(&at));
                }
            }
        }
        text
    }
}

impl Element for Alone {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        self.canvas.id()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.canvas.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Frame {
        let start = Instant::now();
        let frame = self
            .canvas
            .prepaint(id, inspector, bounds, layout, window, cx);
        self.took.set(self.took.get() + start.elapsed());
        self.text.set(Text::of(&frame, bounds));
        frame
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut (),
        frame: &mut Frame,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.paints {
            let start = Instant::now();
            self.canvas
                .paint(id, inspector, bounds, layout, frame, window, cx);
            self.took.set(self.took.get() + start.elapsed());
        }
    }
}

/// The logical size the canvas is drawn at.
pub(super) const STAGE: (f64, f64) = (1280.0, 766.0);

/// A board open in a window at one camera.
pub(super) struct Stage {
    cx: VisualTestContext,
    editor: Entity<BoardEditor>,
}

impl Stage {
    /// Opens `board` with `centre` in the middle of the canvas at `zoom`.
    pub(super) fn open(
        cx: &mut TestAppContext,
        board: &Board,
        scale: f64,
        zoom: f64,
        centre: (f64, f64),
    ) -> Self {
        cx.update(|cx| {
            crate::theme::init_kit(cx);
            crate::theme::install(cx);
            crate::viewer::init(cx);
        });
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("t.board");
        std::fs::write(&path, placemat_core::board::write(board).unwrap()).unwrap();
        let measure: Arc<dyn TextMeasure> = Arc::new(MEASURE);
        let opened = open_board(path, Arc::clone(&measure)).unwrap();
        let editor = cx.new(|cx| BoardEditor::new(opened, measure, cx));
        let before = cx.windows();
        let shown = editor.clone();
        let opening =
            cx.update(|cx| gpui_kit::open_window(WindowOptions::default(), cx, |_, _| shown));
        cx.run_until_parked();
        drop(opening);
        // A bench opens several, one after the other.
        let new = |w: &AnyWindowHandle| !before.contains(w);
        let win = cx.windows().into_iter().find(new).unwrap();
        let mut stage = Self {
            cx: VisualTestContext::from_window(win, cx),
            editor,
        };
        stage.cx.update(|w, _| w.set_scale_factor(scale as f32));
        let origin = (
            centre.0 - STAGE.0 / 2.0 / zoom,
            centre.1 - STAGE.1 / 2.0 / zoom,
        );
        stage.editor.update(&mut stage.cx, |e, cx| {
            e.set_camera(Camera::new(origin, zoom), cx);
        });
        // The element is drawn at the stage's own place, so the pointer below reads that canvas.
        stage.frame();
        stage
    }

    /// Runs `with` on the editor.
    pub(super) fn read<R>(&mut self, with: impl FnOnce(&BoardEditor) -> R) -> R {
        self.editor.read_with(&self.cx, |e, _| with(e))
    }

    /// `drawn`, or what the gesture under way draws, as this frame shows it: the frame, and how
    /// long it took from the drafts to the last path, painting included when `paints`. Building the
    /// draft of `drawn` counts too, though a pen builds its ink as points come in.
    fn shown(&mut self, drawn: Option<&BoardItem>, paints: bool) -> (Frame, Duration) {
        let took = Rc::new(Cell::new(Duration::ZERO));
        let (editor, timer) = (self.editor.clone(), Rc::clone(&took));
        let space = size(
            AvailableSpace::Definite(px(STAGE.0 as f32)),
            AvailableSpace::Definite(px(STAGE.1 as f32)),
        );
        let drawn = drawn.cloned();
        let ((), frame) = self.cx.draw(point(px(0.0), px(0.0)), space, move |_, cx| {
            let start = Instant::now();
            let e = editor.read(cx);
            let (tools, doc) = (e.tools(), e.document());
            let draft = match drawn {
                Some(e) => {
                    let draft = Arc::new(Scene::draft(&e, doc.board(), &MEASURE));
                    Some((e, draft))
                }
                None => drafted(tools, doc, &MEASURE),
            };
            let followers = following(tools, doc, &MEASURE);
            let canvas = BoardElement::new(editor.clone(), Rc::clone(e.kept()))
                .with_draft(draft)
                .with_followers(followers);
            timer.set(start.elapsed());
            Alone {
                canvas,
                paints,
                took: timer,
                text: Rc::default(),
            }
        });
        (frame, took.get())
    }

    /// The frame as it stands, with nothing painted from it yet.
    pub(super) fn frame(&mut self) -> Frame {
        self.shown(None, false).0
    }

    /// How long the frame takes, painted.
    pub(super) fn timed(&mut self) -> Duration {
        self.shown(None, true).1
    }

    /// How long the frame takes, painted, with `e` drawn over the board.
    pub(super) fn timed_with(&mut self, e: &BoardItem) -> Duration {
        self.shown(Some(e), true).1
    }

    /// Clicks at `at`, in world units, which selects the shape there.
    pub(super) fn click(&mut self, at: (f64, f64)) {
        self.press(at);
        self.release(at);
        self.frame();
    }

    /// Where the south-east corner handle of box `id` sits, in world units.
    pub(super) fn corner_of(&mut self, id: &str) -> (f64, f64) {
        let id = placemat_core::board::ElementId::new(id).unwrap();
        self.read(|e| {
            let element = e.board().get(&id).unwrap();
            let all = handles(element, e.board(), &MEASURE, e.camera().zoom);
            all.into_iter().find(|(h, _)| *h == Handle::Se).unwrap().1
        })
    }

    fn place(&mut self, at: (f64, f64)) -> Point<Pixels> {
        let (x, y) = self.read(|e| e.camera().to_screen(at));
        point(px(x as f32), px(y as f32))
    }

    /// Presses the left button at `at`, in world units.
    pub(super) fn press(&mut self, at: (f64, f64)) {
        let position = self.place(at);
        self.cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        });
        self.frame();
    }

    /// Drags the held pointer to `at`, in world units.
    pub(super) fn drag(&mut self, at: (f64, f64)) {
        let position = self.place(at);
        self.cx.simulate_event(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        });
    }

    /// Lets the button go at `at`, in world units.
    pub(super) fn release(&mut self, at: (f64, f64)) {
        let position = self.place(at);
        self.cx.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        });
    }
}
