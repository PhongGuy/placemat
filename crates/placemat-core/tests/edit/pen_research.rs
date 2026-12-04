//! Research, not a gate: points per pen stroke after simplification for hand-like drawings, and
//! the bytes of a board of 200 such strokes against the 1 MiB team limit.

use std::f64::consts::TAU;

use placemat_core::board::{Kind, LIMITS, write};
use placemat_core::edit::{Document, Edit, Effect, Tools};

use crate::create::{empty, feed, left, mv, tools, up};
use crate::pen::pen;

/// A fixed LCG for hand jitter, so every run sees the same traces.
struct Jitter(u64);

impl Jitter {
    /// A value in [-0.5, 0.5).
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64 - 0.5
    }
}

/// `curve` over t in [0, 1] as a mouse reports it: a sample every `step` px of arc, each nudged
/// by up to 0.3 px.
fn sampled(curve: &dyn Fn(f64) -> (f64, f64), step: f64, j: &mut Jitter) -> Vec<(f64, f64)> {
    let mut out = vec![curve(0.0)];
    let (mut last, mut arc) = (curve(0.0), 0.0);
    let n = 20_000;
    for i in 1..=n {
        let p = curve(f64::from(i) / f64::from(n));
        arc += (p.0 - last.0).hypot(p.1 - last.1);
        last = p;
        if arc >= step || i == n {
            out.push((p.0 + 0.6 * j.next(), p.1 + 0.6 * j.next()));
            arc = 0.0;
        }
    }
    out
}

/// The polyline through `pts`, one segment per equal share of t.
fn polyline(pts: Vec<(f64, f64)>) -> impl Fn(f64) -> (f64, f64) {
    move |t| {
        let segs = (pts.len() - 1) as f64;
        let x = (t * segs).min(segs - 1e-9);
        let i = x.floor() as usize;
        let f = x - i as f64;
        let (a, b) = (pts[i], pts[i + 1]);
        (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
    }
}

/// A stroke's path over t in [0, 1].
type Curve = Box<dyn Fn(f64) -> (f64, f64)>;

/// Six hand-like strokes, each about 150 to 600 px long.
fn families() -> Vec<(&'static str, Curve)> {
    let star: Vec<(f64, f64)> = (0..=10)
        .map(|k| {
            let r = if k % 2 == 0 { 60.0 } else { 24.0 };
            let a = TAU * f64::from(k) / 10.0;
            (r * a.sin(), -r * a.cos())
        })
        .collect();
    let shading: Vec<(f64, f64)> = (0..=20)
        .map(|k| (if k % 2 == 0 { 0.0 } else { 80.0 }, f64::from(k) * 4.0))
        .collect();
    vec![
        (
            "handwriting",
            Box::new(|t: f64| {
                (
                    600.0 * t - 30.0 * (8.0 * TAU * t).sin(),
                    30.0 * (8.0 * TAU * t).cos(),
                )
            }),
        ),
        (
            "circle",
            Box::new(|t: f64| (60.0 * (1.05 * TAU * t).cos(), 60.0 * (1.05 * TAU * t).sin())),
        ),
        (
            "underline",
            Box::new(|t: f64| (300.0 * t, 3.0 * (3.0 * TAU * t).sin())),
        ),
        (
            "arrow",
            Box::new(polyline(vec![
                (0.0, 0.0),
                (200.0, 0.0),
                (180.0, -15.0),
                (200.0, 0.0),
                (180.0, 15.0),
            ])),
        ),
        ("shading", Box::new(polyline(shading))),
        ("star", Box::new(polyline(star))),
    ]
}

/// Draws `pts` shifted by `by` at `zoom`; the captured and the committed point counts.
fn drawn(
    t: &mut Tools,
    d: &mut Document,
    pts: &[(f64, f64)],
    by: (f64, f64),
    zoom: f64,
) -> (usize, usize) {
    let at = |p: (f64, f64)| (p.0 + by.0, p.1 + by.1);
    let first = at(pts[0]);
    feed(t, d, left(first.0, first.1), zoom);
    for p in &pts[1..] {
        let q = at(*p);
        feed(t, d, mv(q.0, q.1, false), zoom);
    }
    let raw = t.ink().map_or(0, |(e, _)| {
        if let Kind::Freedraw(p) = &e.kind {
            p.points.len()
        } else {
            0
        }
    });
    let last = at(pts[pts.len() - 1]);
    let done = feed(t, d, up(last.0, last.1), zoom);
    let Effect::Commit(Edit::Insert { elements }) = &done else {
        panic!("no commit: {done:?}");
    };
    let kept = elements.first().map_or(0, |e| {
        if let Kind::Freedraw(p) = &e.kind {
            p.points.len()
        } else {
            0
        }
    });
    (raw, kept)
}

#[test]
#[ignore = "research: heavy cargo test -p placemat-core --test edit pen_research -- --ignored --nocapture"]
fn pen_points_and_board_bytes() {
    let mut j = Jitter(0x9e37_79b9_7f4a_7c15);
    for step in [4.0, 10.0] {
        for zoom in [0.5, 1.0, 2.0] {
            for (name, curve) in families() {
                let (mut t, mut d) = (tools(), empty());
                pen(&mut t, &mut d);
                let pts = sampled(curve.as_ref(), step, &mut j);
                let (raw, kept) = drawn(&mut t, &mut d, &pts, (0.0, 0.0), zoom);
                println!(
                    "RESEARCH stroke family={name} step={step} zoom={zoom} events={} captured={raw} kept={kept}",
                    pts.len()
                );
            }
        }
    }
    // 200 strokes at zoom 1, the six families in turn, each in its own 700 x 300 cell.
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    let all = families();
    let mut points = 0;
    for i in 0..200 {
        let (_, curve) = &all[i % all.len()];
        let pts = sampled(curve.as_ref(), 4.0, &mut j);
        let by = (
            f64::from((i % 20) as u32) * 700.0,
            f64::from((i / 20) as u32) * 300.0,
        );
        points += drawn(&mut t, &mut d, &pts, by, 1.0).1;
    }
    assert_eq!(d.board().len(), 200, "every stroke committed");
    let bytes = write(d.board()).unwrap().len();
    println!(
        "RESEARCH board strokes=200 points={points} bytes={bytes} bytes_per_point={:.1} team_bytes={} share={:.1}%",
        bytes as f64 / points as f64,
        LIMITS.team_bytes,
        100.0 * bytes as f64 / LIMITS.team_bytes as f64
    );
    assert!(bytes <= LIMITS.hard_bytes, "the board stays loadable");
}
