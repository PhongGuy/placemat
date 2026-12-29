//! The CPU time of one whole pan frame, for comparing two builds of the viewer.

use std::time::{Duration, Instant};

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
        let mut kept = Kept::default();
        // The first two frames of a zoom build fills and fill the caches; a pan is what follows.
        for _ in 0..2 {
            view.camera.pan(1.0, 0.0);
            frame(&scene, board, view, &mut kept);
        }
        let (mut totals, mut parts, mut full) = (Vec::new(), [const { Vec::new() }; 3], 0);
        for _ in 0..60 {
            view.camera.pan(1.0, 1.0);
            let start = Instant::now();
            let (hatched, took) = frame(&scene, board, view, &mut kept);
            totals.push(start.elapsed().as_secs_f64() * 1e3);
            full = hatched;
            for (part, took) in parts.iter_mut().zip(took) {
                part.push(took.as_secs_f64() * 1e3);
            }
        }
        let (median, max) = spread(totals);
        let [plan, build, bin] = parts.map(|part| spread(part).0);
        println!(
            "PAN {name} x{scale} | {full} hatched | median {median:.2} ms, max {max:.2} ms | \
             plan {plan:.2}, build {build:.2}, bin {bin:.2}"
        );
    }
}
