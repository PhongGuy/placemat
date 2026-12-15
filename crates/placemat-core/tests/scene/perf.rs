//! The perf fixtures, pinned to their generator, and printed timings of the 10,000-element
//! scan and of the lookalike-script scan over as many labels.

use std::path::{Path, PathBuf};
use std::time::Instant;

use placemat_core::board::{
    Arrow, ArrowEnd, Board, Boxed, Colour, Element, Fill, FillStyle, Kind, Path as Stroke, Point,
    Seed, Size, load, write,
};
use placemat_core::scene::{Rect, Scene};

use crate::util::{STUB, bless_or_compare, everything, id, z};

pub fn grid(n: usize) -> Board {
    let cols = (1..=n).find(|c| c * c >= n).unwrap_or(1);
    let mut b = Board::new();
    for i in 0..n {
        let x = i32::try_from(i % cols).unwrap() * 120;
        let y = i32::try_from(i / cols).unwrap() * 120;
        let mut body = Boxed::new(Point::new(x + 10, y + 20), Size::new(100, 80));
        if i % 3 == 0 {
            body.fill = Fill::Colour {
                colour: Colour::rgb(0xa5, 0xd8, 0xff),
                style: FillStyle::Hachure,
            };
        }
        let kind = match i % 5 {
            0 => Kind::Rect(body),
            1 => Kind::Ellipse(body),
            2 => {
                let mut walk = fastrand::Rng::with_seed(i as u64);
                let (mut points, mut dy) = (Vec::new(), 0);
                for k in 0..32 {
                    dy += walk.i32(-40..=40);
                    points.push(Point::new(k * 30, dy));
                }
                Kind::Freedraw(Stroke::new(Point::new(x + 10, y + 60), points))
            }
            3 => Kind::Arrow(Arrow::new(
                ArrowEnd::Free(Point::new(x + 10, y + 60)),
                ArrowEnd::Free(Point::new(x + 110, y + 60)),
            )),
            _ => {
                body.label = Some(format!("Label {i}"));
                Kind::Rect(body)
            }
        };
        let seed = Seed::new(u32::try_from(i).unwrap()).unwrap();
        b.insert(Element::new(id(&format!("g{i:05}")), seed, z("a1"), kind))
            .unwrap();
    }
    b
}

fn perf_path(n: usize) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/boards/perf/grid-{n}.board"))
}

#[test]
fn the_perf_fixtures_match_their_generator() {
    for n in [1000, 10_000] {
        let (path, text) = (perf_path(n), write(&grid(n)).unwrap());
        let committed = bless_or_compare(&path, &text, "drifted from its generator");
        assert_eq!(load(committed.as_bytes()).unwrap().board.len(), n);
    }
}

#[test]
#[ignore = "release timing: heavy make core-perf"]
fn scan_benchmark() {
    let board = load(
        std::fs::read_to_string(perf_path(10_000))
            .unwrap()
            .as_bytes(),
    )
    .unwrap()
    .board;
    let scene = Scene::build(&board, &STUB);
    let all = scene.bounds().unwrap();
    let view = Rect::new(
        all.x0,
        all.y0,
        (all.x0 + all.x1) / 2.0,
        (all.y0 + all.y1) / 2.0,
    );
    let expected = scene
        .visible(everything())
        .filter(|v| v.bounds.intersects(&view))
        .count();
    assert!(
        expected > 0 && expected < 10_000,
        "{expected} in the quarter view"
    );
    let mut times = Vec::new();
    for _ in 0..101 {
        let start = Instant::now();
        let n = scene.visible(view).count();
        times.push(start.elapsed());
        assert_eq!(n, expected);
    }
    times.sort();
    println!(
        "scan of 10,000 elements, {expected} visible: median {:?}",
        times[50]
    );
}

/// The median time of 101 lookalike scans over every label in `labels`, checking each scan
/// finds `expected` flagged words.
fn time_lookalike_scan(labels: &[String], expected: usize) -> std::time::Duration {
    let mut times = Vec::new();
    for _ in 0..101 {
        let start = Instant::now();
        let n: usize = labels
            .iter()
            .map(|l| placemat_core::text::lookalike_words(l).count())
            .sum();
        times.push(start.elapsed());
        assert_eq!(n, expected, "flagged words in one scan");
    }
    times.sort();
    times[50]
}

#[test]
#[ignore = "release timing: heavy make core-perf"]
fn lookalike_scan_benchmark() {
    // The grid's own labels are ASCII; a second set of 10,000 makes every label walk its words.
    let ascii: Vec<String> = (0..10_000).map(|i| format!("Label {i}")).collect();
    let mixed: Vec<String> = (0..10_000)
        .map(|i| format!("Caf\u{e9} {i} \u{41f}\u{440}\u{438}\u{432}\u{435}\u{442} p\u{430}ypal \u{6771}\u{4eac}"))
        .collect();
    println!(
        "lookalike scan of 10,000 labels: ascii median {:?}, non-ascii median {:?}",
        time_lookalike_scan(&ascii, 0),
        time_lookalike_scan(&mixed, 10_000)
    );
}

/// A Lissajous scribble of `n` points in tenths, `amp` tenths across each way from its origin:
/// it loops and crosses itself as a long drawn stroke does.
pub fn lissajous(n: usize, amp: f64) -> Vec<Point> {
    (0..n)
        .map(|k| {
            let t = std::f64::consts::TAU * k as f64 / n as f64;
            Point::new(
                (amp * (3.0 * t).sin()).round() as i32,
                (amp * (4.0 * t).sin()).round() as i32,
            )
        })
        .collect()
}

#[test]
#[ignore = "release timing: heavy cargo test --release -p placemat-core --test scene ink_draft_benchmark -- --ignored --nocapture"]
fn ink_draft_benchmark() {
    let stroke = Stroke::new(Point::new(1920, 1920), lissajous(10_000, 18_000.0));
    let e = Element::new(
        id("inkDraft"),
        Seed::new(1).unwrap(),
        z("a2"),
        Kind::Freedraw(stroke),
    );
    let board = Board::new();
    let mut ms: Vec<f64> = (0..21)
        .map(|_| {
            let start = Instant::now();
            let d = Scene::draft(&e, &board, &STUB);
            let took = start.elapsed().as_secs_f64() * 1e3;
            assert!(!d.geometry.fallback, "the draft fell back");
            took
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    println!(
        "PERF ink-draft 10000 points: median {:.3} ms, max {:.3} ms",
        ms[10], ms[20]
    );
    println!(
        "PERF size_of Op {} B",
        std::mem::size_of::<placemat_core::scene::Op>()
    );
}
