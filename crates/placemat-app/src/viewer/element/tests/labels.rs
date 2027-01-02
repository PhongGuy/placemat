//! The CPU time of frames full of text, through the platform's own text system.

use std::cell::Cell;
use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, HeadlessAppContext, IntoElement, Render,
};
use placemat_core::board::{Boxed, Kind, Point as At, Seed, Size, Text as FreeText, ZKey};
use placemat_core::font::BundledMeasure;

use super::replay::with;
use super::stage::{Alone, STAGE, Text};
use super::*;
use crate::viewer::open::open_board;

/// A window that holds one canvas and nothing else.
struct Bare {
    editor: Entity<BoardEditor>,
    took: Rc<Cell<Duration>>,
    text: Rc<Cell<Text>>,
}

impl Render for Bare {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kept = Rc::clone(self.editor.read(cx).kept());
        self.took.set(Duration::ZERO);
        Alone {
            canvas: BoardElement::new(self.editor.clone(), kept),
            paints: true,
            took: Rc::clone(&self.took),
            text: Rc::clone(&self.text),
        }
    }
}

/// The most elements a board holds, all within 1,000 by 600 units: `boxes` outlined boxes of
/// `side` with `label` on the topmost `labelled` of them, and free texts of `label` over them.
fn crowded(boxes: i32, side: (i32, i32), labelled: i32, label: &str) -> Board {
    let items = (0..10_000).map(|i| {
        let at = At::new(i % 100 * 10, i / 100 * 6);
        let kind = if i < boxes {
            let mut body = Boxed::new(at, Size::new(side.0, side.1));
            body.label = (i >= boxes - labelled).then(|| label.to_owned());
            Kind::Rect(body)
        } else {
            Kind::Text(FreeText::new(at, label.to_owned()))
        };
        let id = placemat_core::board::ElementId::new(&format!("b{i:05}")).unwrap();
        let (seed, z) = (Seed::new(1).unwrap(), ZKey::new("a1").unwrap());
        BoardItem::new(id, seed, z, kind)
    });
    with(Board::new(), items)
}

/// `count` lines of a letter and ten spaces repeated to the most a line holds.
fn spaced(count: usize) -> String {
    let line: String = "a          ".chars().cycle().take(256).collect();
    vec![line; count].join("\n")
}

/// Labels whose row count takes about ten passes to settle: 16 lines of falling length, each in
/// a tall ellipse, over plain boxes.
fn settling() -> Board {
    let words = "the quick brown fox jumps over the lazy dog ";
    let line = |i: usize| -> String { words.chars().cycle().take(256 - 4 * i).collect() };
    let lines: Vec<String> = (0..16).map(|i| line(i).trim_end().to_owned()).collect();
    let label = lines.join("\n");
    let items = (0..10_000).map(|i| {
        let at = At::new(i % 100 * 10, i / 100 * 6);
        let kind = if i < 9_720 {
            Kind::Rect(Boxed::new(at, Size::new(300, 60)))
        } else {
            let mut body = Boxed::new(at, Size::new(370, 5_600));
            body.label = Some(label.clone());
            Kind::Ellipse(body)
        };
        let id = placemat_core::board::ElementId::new(&format!("b{i:05}")).unwrap();
        let (seed, z) = (Seed::new(1).unwrap(), ZKey::new("a1").unwrap());
        BoardItem::new(id, seed, z, kind)
    });
    with(Board::new(), items)
}

/// A board open in a window of its own.
struct Shown {
    window: AnyWindowHandle,
    bare: Entity<Bare>,
}

impl Shown {
    /// Draws one frame, seen from `camera` when given, and returns the canvas's time in ms.
    fn draw(&self, cx: &mut HeadlessAppContext, camera: Option<Camera>) -> f64 {
        let draw = |_, window: &mut Window, cx: &mut App| {
            if let Some(camera) = camera {
                let editor = self.bare.read(cx).editor.clone();
                editor.update(cx, |e, cx| e.set_camera(camera, cx));
            }
            window.draw(cx).clear(cx);
            self.bare.read(cx).took.get().as_secs_f64() * 1e3
        };
        cx.update_window(self.window, draw).unwrap()
    }
}

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v
}

fn p95(v: Vec<f64>) -> f64 {
    let v = sorted(v);
    v[(v.len() * 95).div_ceil(100) - 1]
}

/// Opening and drawing boards full of text; see the limits it prints. Run in release.
#[test]
#[ignore = "a timing table, not a check; run in release"]
fn bench_label_frames() {
    const PHASES: [&str; 4] = ["open", "still", "pan", "zoom"];
    let ordinary = "Validates the token";
    let letters = ["a"; 16].join("\n");
    // The boards at a quarter have nearly all their text on the canvas, at 5 px.
    let boards = [
        (
            "a spaced",
            crowded(10_000, (60, 400), 600, &spaced(5)),
            0.25,
        ),
        ("b letters", crowded(5_904, (60, 400), 0, &letters), 0.25),
        (
            "c wrapped",
            crowded(10_000, (100, 60), 10_000, ordinary),
            1.0,
        ),
        (
            "d fitting",
            crowded(10_000, (300, 60), 10_000, ordinary),
            1.0,
        ),
        (
            "e megabyte",
            crowded(10_000, (60, 400), 250, &spaced(16)),
            1.0,
        ),
        ("f settling", settling(), 1.0),
        (
            "g right to left",
            crowded(10_000, (100, 60), 10_000, "מסד הנתונים paypal שולח הודעה"),
            1.0,
        ),
    ];
    let platform = gpui_kit::platform::current_platform(true);
    let mut cx = HeadlessAppContext::new(platform.text_system());
    cx.update(|cx| {
        crate::theme::init_kit(cx);
        crate::theme::install(cx);
        crate::viewer::init(cx);
    });
    let dir = tempfile::TempDir::new().unwrap();
    let paths: Vec<_> = (0..boards.len())
        .map(|i| {
            let path = dir.path().join(format!("{i}.board"));
            std::fs::write(&path, placemat_core::board::write(&boards[i].1).unwrap()).unwrap();
            path
        })
        .collect();
    let mut rows = vec![[const { Vec::new() }; 4]; boards.len()];
    let mut text = vec![Text::default(); boards.len()];
    for round in 0..5 {
        let mut order: Vec<usize> = (0..boards.len()).collect();
        if round % 2 == 1 {
            order.reverse();
        }
        for i in order {
            let start = Instant::now();
            let opened = open_board(paths[i].clone(), Arc::new(BundledMeasure)).unwrap();
            rows[i][0].push(start.elapsed().as_secs_f64() * 1e3);
            let bare = cx.update(|cx| {
                let editor = cx.new(|cx| BoardEditor::new(opened, Arc::new(BundledMeasure), cx));
                cx.new(|_| Bare {
                    editor,
                    took: Rc::default(),
                    text: Rc::default(),
                })
            });
            let root = bare.clone();
            let canvas = size(px(STAGE.0 as f32), px(STAGE.1 as f32));
            let window = cx.open_window(canvas, |_, _| root).unwrap().into();
            let shown = Shown { window, bare };
            // The boxes' middle in the middle of the canvas.
            let zoom = boards[i].2;
            let origin = (525.0 - STAGE.0 / 2.0 / zoom, 500.0 - STAGE.1 / 2.0 / zoom);
            let mut camera = Camera::new(origin, zoom);
            shown.draw(&mut cx, Some(camera));
            // Past the wait after which a still canvas settles to its sharp glyph sizes.
            std::thread::sleep(Duration::from_millis(500));
            (0..2).for_each(|_| {
                shown.draw(&mut cx, None);
            });
            text[i] = cx.update(|cx| shown.bare.read(cx).text.get());
            let still = (0..60).map(|_| shown.draw(&mut cx, None));
            rows[i][1].push(p95(still.collect()));
            let pan = (0..60).map(|_| {
                camera.pan(1.0, 1.0);
                shown.draw(&mut cx, Some(camera))
            });
            rows[i][2].push(p95(pan.collect()));
            let zoom = (0..60).map(|_| {
                camera.zoom_about((STAGE.0 / 2.0, STAGE.1 / 2.0), 1.01);
                shown.draw(&mut cx, Some(camera))
            });
            rows[i][3].push(p95(zoom.collect()));
            cx.update_window(window, |_, window, _| window.remove_window())
                .unwrap();
            cx.run_until_parked();
        }
    }
    let rows: Vec<_> = rows.into_iter().map(|board| board.map(sorted)).collect();
    for (((name, ..), board), text) in boards.iter().zip(&rows).zip(&text) {
        println!("LABELS {name}: {text:?}");
        for (phase, v) in PHASES.iter().zip(board) {
            println!("LABELS {name} {phase} | {:.2} ms, rounds {v:.2?}", v[2]);
        }
    }
    // Frames that do not draw alike say nothing about each other.
    let (a, b) = (text[0].lines, text[1].lines);
    if a.abs_diff(b) * 10 > a.max(b) {
        println!("LABELS not judged: a draws {a} lines and b {b}");
        return;
    }
    for (i, phase) in PHASES.iter().enumerate().skip(1) {
        let (a, b) = (&rows[0][i], &rows[1][i]);
        let worse = a[2] > 1.25 * b[2] && a[0] > b[4];
        println!(
            "LABELS {phase}: a is {:.2} times b, clearly worse: {worse}",
            a[2] / b[2]
        );
    }
}
