//! How long the frames of a drag take, whole: drafts, plan, builds and GPUI's binning. The rows
//! time any build that has the stage, so one patch times both sides of a change.

use std::time::Duration;

use gpui_kit::TestAppContext;
use placemat_core::board::{
    Anchor, Arrow, ArrowEnd, Kind, Path as Line, Point as At, Size as Side,
};

use super::replay::with;
use super::slot::{CROSS, boxed};
use super::stage::{STAGE, Stage};
use super::*;

/// Drag steps timed per row, after `WARM` untimed ones.
const STEPS: usize = 30;
const WARM: usize = 3;

fn row(name: &str, times: Vec<f64>) {
    let mut sorted = times;
    sorted.sort_by(f64::total_cmp);
    let (median, p95) = (sorted[sorted.len() / 2], sorted[sorted.len() * 95 / 100]);
    println!("DRAG {name} | median {median:.3} ms, p95 {p95:.3} ms");
}

fn ms(took: Duration) -> f64 {
    took.as_secs_f64() * 1e3
}

/// Times a drag of the south-east handle of box "c", 3 screen pixels further in each step.
fn resize_row(cx: &mut TestAppContext, name: &str, board: &Board, zoom: f64, centre: (f64, f64)) {
    let mut stage = Stage::open(cx, board, 2.0, zoom, centre);
    let from = stage.corner_of("c");
    stage.click((from.0 - 25.0 / zoom, from.1 - 20.0 / zoom));
    stage.press(from);
    let mut times = Vec::new();
    for n in 0..WARM + STEPS {
        let by = -3.0 * (n + 1) as f64 / zoom;
        stage.drag((from.0 + by, from.1 + by));
        let took = stage.timed();
        assert!(stage.read(|e| e.tools().resizing().is_some()), "{name}");
        if n >= WARM {
            times.push(ms(took));
        }
    }
    row(name, times);
}

/// The zoom and the middle of `board` fitted to the stage.
fn fitted_to(board: &Board) -> (f64, (f64, f64)) {
    let bounds = Scene::outline(board, &MEASURE).bounds();
    let b = bounds.unwrap();
    let zoom = Framing::default().camera_for(bounds, STAGE).zoom;
    (zoom, ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0))
}

fn square(side: i32) -> Board {
    with(Board::new(), [boxed("c", (0, 0), (side, side), CROSS, 10)])
}

#[gpui_kit::test]
#[ignore = "a timing table, not a check; run in release"]
fn bench_drag_frames(cx: &mut TestAppContext) {
    let far_in = square(4000);
    for zoom in [8.0, 30.0] {
        let middle = 4000.0 - 100.0 / zoom;
        let name = format!("4000 box, zoom {zoom}");
        resize_row(cx, &name, &far_in, zoom, (middle, middle));
    }
    for side in [1000, 4000, 8000] {
        let board = square(side);
        let (zoom, centre) = fitted_to(&board);
        resize_row(cx, &format!("{side} box, fit"), &board, zoom, centre);
    }
    // The grid is as large as a board gets, so one of its shapes makes room.
    let mut board = grid("grid-10000.board");
    let spare = board.paint_order().nth(5000).unwrap().id.clone();
    board.remove(&spare);
    let (zoom, centre) = fitted_to(&board);
    // Its handles are too close together at fit to be picked, so the box is drawn, not resized.
    let mut stage = Stage::open(cx, &board, 2.0, zoom, centre);
    let mut e = boxed("n", (0, 0), (120, 80), CROSS, 10);
    e.z = board.next_z().unwrap();
    let mut times = Vec::new();
    for n in 0..WARM + STEPS {
        if let Kind::Rect(b) = &mut e.kind {
            b.size = Side::new(120 + n as i32, 80);
        }
        let took = stage.timed_with(&e);
        if n >= WARM {
            times.push(ms(took));
        }
    }
    row("small box, 10000 grid, fit", times);
}

#[gpui_kit::test]
#[ignore = "a timing table, not a check; run in release"]
fn bench_followers(cx: &mut TestAppContext) {
    let arrows = (0..3500).map(|i| {
        let turn = f64::from(i) / 3500.0 * std::f64::consts::TAU;
        let to = At::new((turn.cos() * 2000.0) as i32, (turn.sin() * 2000.0) as i32);
        let mut e = boxed(&format!("b{i:05}"), (0, 0), (10, 10), None, 10);
        let hub = ArrowEnd::Bound {
            target: placemat_core::board::ElementId::new("c").unwrap(),
            anchor: Anchor::new(5000, 5000),
        };
        e.kind = Kind::Arrow(Arrow::new(hub, ArrowEnd::Free(to)));
        e
    });
    let hub = boxed("c", (-100, -100), (200, 200), CROSS, 10);
    let board = with(with(Board::new(), [hub]), arrows);
    for zoom in [0.18, 1.0] {
        resize_row(
            cx,
            &format!("3500 arrows, zoom {zoom}"),
            &board,
            zoom,
            (0.0, 0.0),
        );
    }
}

/// A pen stroke at its cap, over the board the pen's own gate uses, against the same stroke
/// committed, which is what that gate times.
#[gpui_kit::test]
#[ignore = "a timing table, not a check; run in release"]
fn bench_pen_stroke(cx: &mut TestAppContext) {
    let grid = grid("grid-1000.board");
    let mut ink = boxed("ink", (0, 0), (10, 10), None, 20);
    let points = (0..10_000).map(|k| {
        let t = std::f64::consts::TAU * f64::from(k) / 10_000.0;
        let at = |turns: f64| (18_000.0 * (turns * t).sin()).round() as i32;
        At::new(at(3.0), at(4.0))
    });
    ink.kind = Kind::Freedraw(Line::new(At::new(1920, 1920), points.collect()));
    ink.z = grid.next_z().unwrap();
    let mut outline = Vec::new();
    for _ in 0..STEPS {
        let start = Instant::now();
        std::hint::black_box(Scene::draft(&ink, &grid, &MEASURE));
        outline.push(ms(start.elapsed()));
    }
    row("pen outline", outline);
    let committed = with(grid.clone(), [ink.clone()]);
    let (fit, centre) = fitted_to(&committed);
    for zoom in [fit, 1.0] {
        for (name, board, drawn) in [
            ("committed", &committed, None),
            ("drawn", &grid, Some(&ink)),
        ] {
            let mut stage = Stage::open(cx, board, 2.0, zoom, centre);
            let mut times = Vec::new();
            for n in 0..WARM + STEPS {
                let took = match drawn {
                    Some(e) => stage.timed_with(e),
                    None => stage.timed(),
                };
                if n >= WARM {
                    times.push(ms(took));
                }
            }
            row(&format!("pen {name}, zoom {zoom:.3}"), times);
        }
    }
}
