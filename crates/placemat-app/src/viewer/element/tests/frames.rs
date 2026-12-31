//! The frames the GPU burst times take the route they are timed for, all through its pan.

use super::hatch_cut::{DRAG, centred, fresh_plan, on_every_core, panned};
use super::share::is_shared;
use super::slot_price::on_the_closer_price;
use super::*;
use crate::viewer::input::NOTCH_ZOOM;

/// Where the burst's own steps leave the canvas: fit, notches in at the middle or at the box's
/// corner, a drag; or a zoom and a drag of its own.
pub(super) fn view_of(f: &board_util::TimedFrame, scene: &Scene) -> View {
    let canvas = (f64::from(f.width), f64::from(f.canvas));
    let mut camera = Framing::default().camera_for(scene.bounds(), canvas);
    let middle = (canvas.0 / 2.0, canvas.1 / 2.0);
    let at = if f.rim {
        camera.to_screen((-2000.0, -2000.0))
    } else {
        middle
    };
    let times = NOTCH_ZOOM.powi(f.notches);
    camera.zoom_about(at, f.view.map_or(times, |(zoom, _)| zoom / camera.zoom));
    if let Some((_, (x, y))) = f.view {
        camera.pan(-x * canvas.0, -y * canvas.1);
    }
    if f.rim {
        camera.pan(middle.0 - at.0, middle.1 - at.1);
    }
    if f.far {
        camera.pan(DRAG.0, DRAG.1);
    }
    View {
        camera,
        ..centred(canvas, 2.0, camera.zoom, (0.0, 0.0))
    }
}

/// What a frame paints: how the box goes, how many shapes there are, the MiB of their paths, and
/// the percentage of the pool that all but the box and the slot's payer spend.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Took {
    route: Option<Route>,
    shapes: usize,
    mib: u64,
    share: u64,
}

fn took(f: &board_util::TimedFrame, scene: &Scene, view: View) -> Took {
    let (planned, ..) = fresh_plan(scene, &f.board, view);
    for p in &planned {
        let id = p.item.id;
        assert_eq!(p.grant.detail, p.item.detail, "{} {id}", f.name);
    }
    let is_box = |p: &&Planned<'_>| p.item.id.as_str() == "c00000";
    let others = planned.iter().filter(|p| !is_box(p) && !p.by_slot);
    let others = others.map(granted_shade);
    Took {
        route: planned.iter().find(is_box).map(|p| p.route),
        shapes: planned.len(),
        mib: planned.iter().map(granted_bytes).sum::<u64>() >> 20,
        share: others.sum::<u64>() * 100 / SHADE_MAX,
    }
}

#[test]
fn every_timed_frame_keeps_its_route_and_share_of_the_pool_through_its_pan() {
    let frames = board_util::timed_frames();
    let got = on_every_core(&frames, |f| {
        let scene = Scene::build(&f.board, &MEASURE);
        let start = view_of(f, &scene);
        let steps = (0..=30).step_by(5).map(|step| {
            let step = f64::from(step);
            let (x, y) = if f.far { (step, 0.0) } else { (0.0, step) };
            took(f, &scene, panned(start, x, y))
        });
        let steps: Vec<Took> = steps.collect();
        let mib = steps.iter().map(|t| t.mib).max().unwrap();
        // The steps may differ by a rounded MiB, and in nothing else.
        for t in &steps {
            assert_eq!(Took { mib, ..*t }, Took { mib, ..steps[0] }, "{}", f.name);
        }
        (f.name, Took { mib, ..steps[0] })
    });
    let (cut, whole) = (Some(Route::Cut), Some(Route::Whole));
    let want = [
        ("lone-4", cut, 1, 46, 0),
        ("lone-5", cut, 1, 45, 0),
        ("lone-8", cut, 1, 36, 0),
        ("lone-far", whole, 1, 52, 0),
        ("lone-tall-7", cut, 1, 30, 0),
        ("lone-tall-12", cut, 1, 15, 0),
        ("top-4", cut, 2, 47, 0),
        ("top-5", cut, 2, 45, 0),
        ("top-8", cut, 2, 36, 0),
        ("top-far", whole, 2, 52, 0),
        ("top-tall-7", cut, 2, 30, 0),
        ("pool-5", cut, 25, 63, 77),
        ("pool-far", whole, 7, 63, 50),
        ("pool-tall-7", cut, 541, 58, 96),
        ("squares-tall-7", None, 540, 28, 96),
        ("lone-rim-30", cut, 1, 2, 0),
        ("lone-rim-40", cut, 1, 1, 0),
        ("top-rim-30", cut, 2, 2, 0),
        ("top-rim-40", cut, 2, 1, 0),
        ("pool-rim-30", cut, 261, 52, 94),
        ("pool-rim-40", cut, 103, 47, 87),
        ("back-4000", cut, 1, 56, 0),
        ("back-8000", cut, 1, 40, 0),
        ("back-8000w", cut, 1, 48, 0),
        ("share-8000", cut, 2, 41, 0),
        ("share-4000", cut, 2, 46, 0),
        ("share-8000w", cut, 2, 47, 0),
        ("master-4000", whole, 1, 60, 0),
        ("master-8000", cut, 1, 37, 0),
    ];
    let want = want.map(|(name, route, shapes, mib, share)| {
        let took = Took {
            route,
            shapes,
            mib,
            share,
        };
        (name, took)
    });
    let mut got = got;
    got.sort_by_key(|(name, _)| frames.iter().position(|f| f.name == *name));
    assert_eq!(got, want);
}

/// The frames named `back` are there for the closer price: every step of their pans is hatched on
/// it.
#[test]
fn the_back_frames_are_hatched_on_the_closer_price() {
    let frames = board_util::timed_frames();
    let back: Vec<_> = frames
        .iter()
        .filter(|f| f.name.starts_with("back"))
        .collect();
    assert_eq!(back.len(), 3);
    for f in back {
        let scene = Scene::build(&f.board, &MEASURE);
        for step in 0..=30 {
            let view = panned(view_of(f, &scene), 0.0, f64::from(step));
            let (planned, ..) = fresh_plan(&scene, &f.board, view);
            let e = f.board.get(planned[0].item.id).unwrap();
            assert!(
                on_the_closer_price(&planned[0], e, view),
                "{} {step}",
                f.name
            );
        }
    }
}

/// The frames named `share` are there for two hatchings at once: at every step of their pans one box
/// is raised beside the other, and the two draw nearly all the line they may.
#[test]
fn the_share_frames_hatch_two_cuts() {
    let frames = board_util::timed_frames();
    let share: Vec<_> = frames
        .iter()
        .filter(|f| f.name.starts_with("share"))
        .collect();
    assert_eq!(share.len(), 3);
    for f in share {
        let scene = Scene::build(&f.board, &MEASURE);
        for step in 0..=30 {
            let view = panned(view_of(f, &scene), 0.0, f64::from(step));
            let (planned, _, cuts) = fresh_plan(&scene, &f.board, view);
            let at = format!("{} {step}", f.name);
            assert_eq!(planned.len(), 2, "{at}");
            for p in &planned {
                let got = (p.grant.detail, p.route);
                assert_eq!(got, (Detail::Full, Route::Cut), "{at} {}", p.item.id);
            }
            assert_eq!(planned.iter().filter(|p| is_shared(p)).count(), 1, "{at}");
            let line: u64 = planned.iter().map(|p| cuts.line(p.v.rank).unwrap()).sum();
            assert!(line > 2_050_000_000, "{at}: only {line}");
        }
    }
}

/// Prints, for each step of the slow zoom over the two boxes, how many of them are hatched, to read
/// its screenshots by.
#[test]
#[ignore = "a table to read screenshots by, not a check"]
fn steps_of_the_slow_zoom_over_two_boxes() {
    let mut frames = board_util::timed_frames();
    frames.retain(|f| f.name == "share-8000");
    let scene = Scene::build(&frames[0].board, &MEASURE);
    let mut zoom = 0.3;
    while zoom < 3.0 {
        let view = centred((2560.0, 1406.0), 2.0, zoom, (0.0, 0.0));
        let (planned, ..) = fresh_plan(&scene, &frames[0].board, view);
        let full = planned.iter().filter(|p| p.grant.detail == Detail::Full);
        println!("LOOKS zoom-{zoom:.4} hatched {}", full.count());
        zoom *= NOTCH_ZOOM;
    }
}
