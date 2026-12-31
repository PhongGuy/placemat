//! The CPU time of one whole pan frame, for comparing two builds of the viewer.

use std::time::{Duration, Instant};

use super::frames::view_of;
use super::hatch_cut::{CANVAS, centred, fresh_plan, panned};
use super::replay::with;
use super::share::{PLACES, WINDOWS, boards, is_shared, placed};
use super::slot::boxed;
use super::slot_price::without_sharing;
use super::*;
use crate::viewer::input::NOTCH_ZOOM;

/// What a view keeps between frames.
#[derive(Default)]
struct Kept {
    prices: PriceCache,
    fills: FillStore,
    outlines: OutlineCache,
    cuts: CutStore,
}

/// Plans, strokes and bins one frame as the canvas does, labels left out. Returns how many items
/// paint Full, and the time planning (cuts included), path building and binning took.
fn frame(scene: &Scene, board: &Board, view: View, kept: &mut Kept) -> (usize, [Duration; 3]) {
    let start = Instant::now();
    let (hidden, corner) = (BTreeSet::new(), (0.0, 0.0));
    let planned = super::super::plan(
        scene,
        board,
        view,
        None,
        &hidden,
        &mut Previews::default(),
        &mut kept.prices,
        &mut kept.fills,
        &mut kept.cuts,
    );
    let mut times = [start.elapsed(), Duration::ZERO, Duration::ZERO];
    let culls = kept.prices.culls();
    kept.outlines
        .begin(Key::new(scene.generation(), view.camera.zoom, view.scale));
    for p in planned.iter().filter(|p| p.grant.detail != Detail::Dot) {
        let e = board.get(p.item.id).unwrap();
        for (i, set) in p.sets().enumerate() {
            let (held, cuts) = (&mut kept.outlines, &mut kept.cuts);
            let start = Instant::now();
            let path = set_path(held, cuts, p, culls, i, set, e, view, corner);
            times[1] += start.elapsed();
            if let Some(path) = path {
                let start = Instant::now();
                std::hint::black_box(binned(path, view));
                times[2] += start.elapsed();
            }
        }
    }
    let full = planned.iter().filter(|p| p.grant.detail == Detail::Full);
    (full.count(), times)
}

#[test]
#[ignore = "a timing table, not a check; run in release"]
fn bench_pan_frames() {
    let (small, one) = (stacked_hachure_boxes(1000), cross_hatched_boxes(1, 4000));
    let under = under_a_small_box(one.clone());
    for (name, board, scale, notch) in [
        ("small stacked, zoom 30", &small, 1.0, None),
        ("small stacked, zoom 30", &small, 2.0, None),
        ("one 4000 box, notch 5", &one, 2.0, Some(5)),
        ("one 4000 box, notch 11", &one, 2.0, Some(11)),
        ("the box under a small one, notch 5", &under, 2.0, Some(5)),
    ] {
        let scene = Scene::outline(board, &MEASURE);
        let canvas = (1280.0, 766.0);
        let fit = Framing::default().camera_for(scene.bounds(), canvas).zoom;
        let zoom = notch.map_or(Camera::MAX_ZOOM, |n| fit * NOTCH_ZOOM.powi(n));
        let origin = (-canvas.0 / 2.0 / zoom, -canvas.1 / 2.0 / zoom);
        let mut view = View {
            camera: Camera::new(origin, zoom),
            viewport: canvas,
            ..fitted(&scene)
        };
        view.scale = scale;
        pan_row(name, &scene, board, view);
    }
}

/// Prints the times of 60 pan frames of `board` from `view`, and returns how many items each frame
/// painted Full.
fn pan_row(name: &str, scene: &Scene, board: &Board, mut view: View) -> Vec<usize> {
    let mut kept = Kept::default();
    // The first two frames of a zoom build fills and fill the caches; a pan is what follows.
    for _ in 0..2 {
        view.camera.pan(1.0, 0.0);
        frame(scene, board, view, &mut kept);
    }
    let (mut totals, mut parts, mut full) = (Vec::new(), [const { Vec::new() }; 3], Vec::new());
    for _ in 0..60 {
        view.camera.pan(1.0, 1.0);
        let start = Instant::now();
        let (hatched, took) = frame(scene, board, view, &mut kept);
        totals.push(start.elapsed().as_secs_f64() * 1e3);
        full.push(hatched);
        for (part, took) in parts.iter_mut().zip(took) {
            part.push(took.as_secs_f64() * 1e3);
        }
    }
    let (median, max) = spread(totals);
    let [plan, build, bin] = parts.map(|part| spread(part).0);
    let last = full[full.len() - 1];
    println!(
        "PAN {name} x{} | {last} hatched | median {median:.2} ms, max {max:.2} ms | \
         plan {plan:.2}, build {build:.2}, bin {bin:.2}",
        view.scale
    );
    full
}

/// `zoom` at scale 2 with the top left corner of a 4000 box in the middle of the canvas.
fn at_the_corner(zoom: f64) -> View {
    centred(CANVAS, 2.0, zoom, (-2000.0, -2000.0))
}

/// `board` under an outlined square 60 px wide in the middle of `view`.
fn under_60px(board: Board, view: View) -> Board {
    let side = (60.0 / view.camera.zoom).round().max(1.0) as i32;
    let at = -2000 - side / 2;
    with(board, [boxed("top", (at, at), (side, side), None, 10)])
}

/// Where each rim row is timed: from the first zoom at which a small shape on top spent the box's
/// hatching to the largest.
const RIM_ZOOMS: [f64; 3] = [3.0, 8.0, 30.0];

/// Whether the build under test looks once more for the free slot. `RIM_BUILD` names it, so a row
/// whose frames did not do what that build should do fails instead of printing a time.
fn looks_once_more() -> bool {
    let build = std::env::var("RIM_BUILD").unwrap_or_default();
    assert!(
        ["base", "branch"].contains(&build.as_str()),
        "set RIM_BUILD to base or branch"
    );
    build == "branch"
}

#[test]
#[ignore = "a timing table, not a check; run in release"]
fn bench_rim_frames() {
    let raised = usize::from(looks_once_more());
    for zoom in RIM_ZOOMS {
        let (view, one) = (at_the_corner(zoom), cross_hatched_boxes(1, 4000));
        let under = under_60px(one.clone(), view);
        // The small shape is Full in every frame; the box beneath it only once it is looked at.
        for (name, board, want) in [("lone", one, 1), ("under 60 px", under, 1 + raised)] {
            let scene = Scene::outline(&board, &MEASURE);
            let full = pan_row(&format!("rim {name}, zoom {zoom}"), &scene, &board, view);
            assert_eq!(full, [want; 60], "{name}, zoom {zoom}: items at Full");
        }
    }
}

/// Plans of stacks with their corner on the canvas: one fresh, and the worst of eight 60 px pan
/// steps, medians of five rounds. The pan goes left, which brings in more of the boxes' top edge:
/// their outlines stay past the pool, so every step looks once more.
#[test]
#[ignore = "a timing table, not a check; run in release"]
fn bench_rim_stacks() {
    let raised = usize::from(looks_once_more());
    for count in [1_000, 10_000] {
        for zoom in RIM_ZOOMS {
            let start = at_the_corner(zoom);
            // A board holds at most 10,000 elements, and the small shape is one of them.
            let under = under_60px(cross_hatched_boxes(count - 1, 4000), start);
            let bare = cross_hatched_boxes(count, 4000);
            // Fills looked at and items at Full, the same in every frame. A bare stack's top box
            // has the slot already.
            for (name, board, want) in [
                ("bare", bare, (1, 1)),
                ("under 60 px", under, (raised, 1 + raised)),
            ] {
                let scene = Scene::build(&board, &MEASURE);
                let (mut fresh, mut worst, mut did) = (Vec::new(), Vec::new(), Vec::new());
                for _ in 0..5 {
                    let (mut view, mut prices) = (start, PriceCache::default());
                    did.clear();
                    let mut step = || {
                        let from = Instant::now();
                        let planned =
                            plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
                        let took = from.elapsed().as_secs_f64() * 1e3;
                        let full = planned.iter().filter(|p| p.grant.detail == Detail::Full);
                        did.push((looked(&planned).len(), full.count()));
                        view.camera.pan(-60.0, 0.0);
                        took
                    };
                    fresh.push(step());
                    worst.push((0..8).map(|_| step()).fold(0.0, f64::max));
                    assert_eq!(did, [want; 9], "{count} {name}, zoom {zoom}: (fills, Full)");
                }
                let fills: Vec<usize> = did.iter().map(|(fills, _)| *fills).collect();
                println!(
                    "RIM {count} {name}, zoom {zoom} | fills {fills:?} | fresh {:.2} ms, worst \
                     60 px pan step {:.2} ms",
                    spread(fresh).0,
                    spread(worst).0
                );
            }
        }
    }
}

/// The CPU part of the GPU burst's frames in large windows, over ten of its thirty-step pans, each
/// with fresh caches as after a launch: plan (cuts included), path building and GPUI's binning.
#[test]
#[ignore = "a timing table, not a check; run in release"]
fn bench_back_pans() {
    let frames = board_util::timed_frames();
    for f in frames.iter().filter(|f| f.view.is_some()) {
        let scene = Scene::outline(&f.board, &MEASURE);
        for run in 0..10 {
            let (mut view, mut kept) = (view_of(f, &scene), Kept::default());
            // The still frames a launch and the zoom leave behind.
            for _ in 0..2 {
                frame(&scene, &f.board, view, &mut kept);
            }
            let mut rows = [const { Vec::new() }; 4];
            for _ in 0..30 {
                view.camera.pan(0.0, 1.0);
                let (full, took) = frame(&scene, &f.board, view, &mut kept);
                assert_eq!(full, f.board.len(), "{}: hatched", f.name);
                let ms = took.map(|t| t.as_secs_f64() * 1e3);
                rows[0].push(ms.iter().sum::<f64>());
                (0..3).for_each(|i| rows[i + 1].push(ms[i]));
            }
            let [total, plan, build, bin] = rows.map(|row| spread(row).0);
            println!(
                "BACK {} run={run} zoom={:.4} | median {total:.2} ms | plan {plan:.2}, build \
                 {build:.2}, bin {bin:.2}",
                f.name, view.camera.zoom
            );
        }
    }
}

/// The time of one pan frame that ends at `view`, in ms: the frame before it is not timed.
fn into(scene: &Scene, board: &Board, view: View, kept: &mut Kept) -> f64 {
    frame(scene, board, panned(view, -1.0, -1.0), kept);
    let (_, took) = frame(scene, board, view, kept);
    took.iter().map(|t| t.as_secs_f64() * 1e3).sum()
}

/// The rows of each kind `bench_shared_frames` times in full.
const DEAREST: usize = 12;

/// The dearest pan frames there are at scale 2 over the boards of the counts, zooms 8% apart, with
/// nothing raised beside the slot's payer (`today`), and the dearest with a second hatching
/// (`shared`). Each view is timed once to find them; then every arm of each, off, on and off again,
/// takes its turn in fifteen rounds. `SHARED_EVERY` takes every so manieth view.
#[test]
#[ignore = "a timing table, not a check; run in release"]
fn bench_shared_frames() {
    let every = std::env::var("SHARED_EVERY").map_or(1, |n| n.parse().unwrap());
    let boards = boards();
    let scenes: Vec<Scene> = boards
        .iter()
        .map(|(_, board)| Scene::outline(board, &MEASURE))
        .collect();
    let full: Vec<Scene> = boards
        .iter()
        .map(|(_, board)| Scene::build(board, &MEASURE))
        .collect();
    let mut views = Vec::new();
    for at in 0..boards.len() {
        for window in WINDOWS.into_iter().filter(|(_, scale)| *scale == 2.0) {
            for step in 0..75 {
                let zoom = 0.1 * 1.08_f64.powi(step);
                views.extend(PLACES.map(|place| (at, placed(window, zoom, place), place)));
            }
        }
    }
    let views: Vec<_> = views.into_iter().step_by(every).collect();
    let (mut today, mut shared) = (Vec::new(), Vec::new());
    let mut kept: Vec<Kept> = boards.iter().map(|_| Kept::default()).collect();
    for (n, &(at, view, _)) in views.iter().enumerate() {
        let (scene, board, kept) = (&scenes[at], &boards[at].1, &mut kept[at]);
        today.push((without_sharing(|| into(scene, board, view, kept)), n));
        let ms = into(scene, board, view, kept);
        if fresh_plan(&full[at], board, view).0.iter().any(is_shared) {
            shared.push((ms, n));
        }
    }
    println!("SHARED {} views, {} share", views.len(), shared.len());
    // The stack is counted apart: a dearer frame of its own would only make the test easier.
    today.retain(|(_, n)| boards[views[*n].0].0 != "ten-4000");
    for (kind, mut rows) in [("today", today), ("shared", shared)] {
        rows.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, n) in rows.into_iter().take(DEAREST) {
            let (at, view, place) = views[n];
            let (scene, (name, board)) = (&scenes[at], &boards[at]);
            let mut kept: [Kept; 3] = Default::default();
            let mut times = [const { Vec::new() }; 3];
            for round in 0..15 {
                for i in 0..3 {
                    let arm = (i + round) % 3;
                    let mut run = || into(scene, board, view, &mut kept[arm]);
                    let ms = if arm == 1 {
                        run()
                    } else {
                        without_sharing(run)
                    };
                    times[arm].push(ms);
                }
            }
            println!(
                "SHARED {kind} {name} {:?} zoom {:.4} at {place:?} | {times:.3?}",
                view.viewport, view.camera.zoom
            );
        }
    }
}
