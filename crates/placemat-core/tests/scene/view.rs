//! The camera transform and clamps, and the detail, label and dash rules at their thresholds.

use placemat_core::board::Dash;
use placemat_core::scene::{Camera, Detail, Rect, dash_array, detail, glyph_px, label_px};

fn close(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
}

#[test]
fn screen_and_world_round_trip() {
    let c = Camera::new((100.0, 50.0), 2.0);
    assert_eq!(c.to_screen((110.0, 60.0)), (20.0, 20.0));
    assert_eq!(c.to_world((20.0, 20.0)), (110.0, 60.0));
    assert_eq!(c.view((800.0, 600.0)), Rect::new(100.0, 50.0, 500.0, 350.0));
    assert_eq!(Camera::default(), Camera::new((0.0, 0.0), 1.0));
}

#[test]
fn new_clamps_the_zoom() {
    assert_eq!(Camera::new((0.0, 0.0), 100.0).zoom, Camera::MAX_ZOOM);
    assert_eq!(Camera::new((0.0, 0.0), 0.0).zoom, Camera::MIN_ZOOM);
    assert_eq!(Camera::new((0.0, 0.0), f64::NAN).zoom, 1.0);
}

#[test]
fn pan_moves_the_content_with_the_pointer() {
    let mut c = Camera::new((100.0, 50.0), 2.0);
    c.pan(10.0, -20.0);
    assert_eq!(c.origin, (95.0, 60.0));
    c.pan(f64::NAN, 1.0);
    assert_eq!(c.origin, (95.0, 60.0));
}

#[test]
fn zoom_about_keeps_the_point_under_the_cursor_and_clamps() {
    let mut c = Camera::default();
    c.zoom_about((200.0, 100.0), 2.0);
    assert_eq!((c.origin, c.zoom), ((100.0, 50.0), 2.0));
    let mut far = Camera::new((3.0, 4.0), 20.0);
    let under = far.to_world((640.0, 360.0));
    far.zoom_about((640.0, 360.0), 10.0);
    assert_eq!(far.zoom, Camera::MAX_ZOOM);
    assert!(close(far.to_world((640.0, 360.0)), under), "{far:?}");
    let before = far;
    for bad in [0.0, -2.0, f64::NAN, f64::INFINITY] {
        far.zoom_about((1.0, 1.0), bad);
        assert_eq!(far, before, "factor {bad}");
    }
}

#[test]
fn fit_centres_the_content_at_the_smaller_ratio() {
    let c = Camera::fit(Rect::new(0.0, 0.0, 1000.0, 500.0), (800.0, 600.0));
    assert!(
        (c.zoom - 0.736).abs() < 1e-12
            && close(c.origin, (500.0 - 400.0 / 0.736, 250.0 - 300.0 / 0.736)),
        "{c:?}"
    );
    let flat = Camera::fit(Rect::new(0.0, 0.0, 1000.0, 0.0), (800.0, 600.0));
    assert!(
        (flat.zoom - 0.736).abs() < 1e-12
            && close(flat.origin, (500.0 - 400.0 / 0.736, -300.0 / 0.736)),
        "{flat:?}"
    );
    let point = Camera::fit(Rect::new(5.0, 5.0, 5.0, 5.0), (800.0, 600.0));
    assert_eq!((point.zoom, point.origin), (1.0, (-395.0, -295.0)));
    let huge = Camera::fit(Rect::new(0.0, 0.0, 33_554_432.0, 10.0), (800.0, 600.0));
    assert_eq!(huge.zoom, Camera::MIN_ZOOM);
}

#[test]
fn fit_leaves_the_margin_on_the_limiting_axis() {
    assert_eq!(Camera::FIT_MARGIN, 32.0);
    let wide = Camera::fit(Rect::new(0.0, 0.0, 1000.0, 500.0), (800.0, 600.0));
    assert!((wide.zoom - 0.736).abs() < 1e-9, "{wide:?}");
    let (left, top) = wide.to_screen((0.0, 0.0));
    let (right, _) = wide.to_screen((1000.0, 500.0));
    assert!((left - 32.0).abs() < 1e-9, "{left}");
    assert!((right - 768.0).abs() < 1e-9, "{right}");
    assert!((top - 116.0).abs() < 1e-9, "{top}");

    let tall = Camera::fit(Rect::new(0.0, 0.0, 100.0, 1000.0), (800.0, 600.0));
    assert!((tall.zoom - 0.536).abs() < 1e-9, "{tall:?}");
    assert!(
        (tall.to_screen((0.0, 0.0)).1 - 32.0).abs() < 1e-9,
        "{tall:?}"
    );
    assert!(
        (tall.to_screen((0.0, 1000.0)).1 - 568.0).abs() < 1e-9,
        "{tall:?}"
    );
}

#[test]
fn fit_shrinks_the_margin_to_a_quarter_of_a_small_viewport() {
    let c = Camera::fit(Rect::new(0.0, 0.0, 100.0, 100.0), (40.0, 40.0));
    assert!((c.zoom - 0.2).abs() < 1e-9, "{c:?}");
    assert!((c.to_screen((0.0, 0.0)).0 - 10.0).abs() < 1e-9, "{c:?}");
}

#[test]
fn fit_in_a_degenerate_viewport_centres_the_content_at_zoom_1() {
    for viewport in [
        (0.0, 600.0),
        (-5.0, 600.0),
        (f64::NAN, 600.0),
        (800.0, f64::INFINITY),
    ] {
        let c = Camera::fit(Rect::new(0.0, 0.0, 1000.0, 500.0), viewport);
        assert_eq!((c.zoom, c.origin), (1.0, (500.0, 250.0)), "{viewport:?}");
    }
}

#[test]
fn fit_of_tiny_content_clamps_to_max_zoom_and_centres() {
    let c = Camera::fit(Rect::new(0.0, 0.0, 1.0, 1.0), (800.0, 600.0));
    assert_eq!(c.zoom, Camera::MAX_ZOOM);
    assert!(close(c.to_screen((0.5, 0.5)), (400.0, 300.0)), "{c:?}");
}

#[test]
fn detail_switches_at_its_thresholds() {
    assert_eq!(detail(1.99), Detail::Dot);
    assert_eq!(detail(f32::NAN), Detail::Dot);
    assert_eq!(detail(2.0), Detail::Simple);
    assert_eq!(detail(23.99), Detail::Simple);
    assert_eq!(detail(24.0), Detail::Full);
}

#[test]
fn label_px_is_the_exact_size_between_4_and_256() {
    assert_eq!(label_px(3.99, 1.0), None);
    assert_eq!(label_px(f32::NAN, 1.0), None);
    assert_eq!(label_px(4.0, 1.0), Some(4.0));
    assert_eq!(label_px(16.0, 0.25), Some(4.0));
    assert_eq!(label_px(20.0, 4.374), Some((20.0_f64 * 4.374) as f32));
    assert_eq!(label_px(1000.0, 1.0), Some(256.0));
}

const SCALES: [f32; 2] = [1.0, 2.0];

/// Exact label sizes from 4 to 256 px in tenths, with both ends exact.
fn label_sizes() -> impl Iterator<Item = f32> {
    (0..2520).map(|i| 4.0 + i as f32 * 0.1).chain([256.0])
}

#[test]
fn glyph_px_never_exceeds_the_exact_size() {
    for px in label_sizes().chain([64.0, 2f32.powf(17.0 / 8.0)]) {
        for scale in SCALES {
            for settled in [false, true] {
                let g = glyph_px(px, scale, settled);
                assert!(
                    g <= px && g > 0.0,
                    "{px} at {scale}, settled {settled}: {g}"
                );
            }
        }
    }
    // A fractional scale can floor to a whole device pixel that divides back a hair above px.
    let g = glyph_px(31.199_999, 1.25, true);
    assert!(g <= 31.199_999, "31.199999 at 1.25, settled: {g}");
}

#[test]
fn moving_lands_on_an_eighth_octave_step_within_one_step() {
    for px in label_sizes() {
        for scale in SCALES {
            let g = glyph_px(px, scale, false);
            let k = 8.0 * g.log2();
            assert!((k - k.round()).abs() < 1e-3, "{px}: {g} is off-step");
            assert!(
                g >= px * 2f32.powf(-1.0 / 8.0) * (1.0 - 1e-6),
                "{px}: {g} is over a step low"
            );
        }
    }
    let mut steps: Vec<u32> = label_sizes()
        .map(|px| glyph_px(px, 1.0, false).to_bits())
        .collect();
    steps.dedup();
    assert_eq!(steps.len(), 49, "eighth-octave steps from 4 to 256");
}

#[test]
fn settled_is_a_whole_device_pixel_up_to_64_device_px_and_the_moving_size_above() {
    for scale in SCALES {
        for px in label_sizes() {
            let g = glyph_px(px, scale, true);
            if px * scale <= 64.0 {
                assert!(
                    (px - g) * scale < 1.0,
                    "{px} at {scale}: {g} is a device px short or more"
                );
                assert_eq!(
                    (g * scale).fract(),
                    0.0,
                    "{px} at {scale}: {g} is not whole"
                );
            } else {
                assert_eq!(g, glyph_px(px, scale, false), "{px} at {scale}");
            }
        }
    }
}

#[test]
fn dash_patterns_scale_with_width_and_fall_back_to_solid() {
    assert_eq!(dash_array(Dash::Solid, 2.0, 100.0), None);
    assert_eq!(dash_array(Dash::Dashed, 2.0, 100.0), Some([8.0, 10.0]));
    assert_eq!(dash_array(Dash::Dotted, 2.0, 100.0), Some([1.5, 8.0]));
    assert_eq!(dash_array(Dash::Dashed, 0.5, 100.0), Some([4.0, 5.0]));
    assert_eq!(
        dash_array(Dash::Dashed, 1.0, 9.0 * 2000.0),
        Some([4.0, 5.0])
    );
    assert_eq!(dash_array(Dash::Dashed, 1.0, 9.0 * 2000.0 + 9.0), None);
    assert_eq!(dash_array(Dash::Dashed, 1.0, f32::NAN), None);
    assert_eq!(dash_array(Dash::Dotted, f32::INFINITY, 100.0), None);
}

#[test]
fn a_pan_that_would_overflow_the_origin_is_refused() {
    let mut c = Camera::new((0.0, 0.0), 0.1);
    c.pan(1e308, 0.0);
    assert_eq!(c, Camera::new((0.0, 0.0), 0.1));
    let mut c = Camera::default();
    c.pan(1e300, 0.0);
    assert_eq!(c, Camera::default(), "finite but past ORIGIN_MAX");
}

#[test]
fn a_zoom_that_would_overflow_the_origin_is_refused() {
    let mut c = Camera::new((0.0, 0.0), 0.1);
    c.zoom_about((1e308, 0.0), 2.0);
    assert_eq!(c, Camera::new((0.0, 0.0), 0.1));
}

#[test]
fn an_overflowing_dash_pattern_draws_solid() {
    assert_eq!(dash_array(Dash::Dashed, f32::MAX, 1.0), None);
    assert_eq!(dash_array(Dash::Dotted, f32::MAX, 1.0), None);
}

// A finite magnitude spread across every exponent up to `max`, either sign.
fn magnitude(r: &mut fastrand::Rng, max: f64) -> f64 {
    let m = (10f64.powf(r.f64() * 309.0)).min(max) * r.f64();
    if r.bool() { m } else { -m }
}

// Half the time a size a real pan or zoom could produce, so the accept path is sampled as well
// as the refuse path; otherwise any finite magnitude.
fn step(r: &mut fastrand::Rng) -> f64 {
    if r.bool() {
        let m = 10f64.powf(r.f64() * 14.0 - 3.0);
        if r.bool() { m } else { -m }
    } else {
        magnitude(r, f64::MAX)
    }
}

#[test]
fn camera_origin_stays_finite_and_bounded_under_any_finite_input() {
    let mut r = fastrand::Rng::with_seed(0x5ca1e);
    // Applied and refused steps for pan and zoom, so the sweep cannot quietly stop sampling one.
    let [mut pans, mut zooms] = [[0u32; 2]; 2];
    for run in 0..200 {
        let mut c = Camera::default();
        for step_no in 0..50 {
            let before = c;
            if r.bool() {
                c.pan(step(&mut r), step(&mut r));
                pans[usize::from(c == before)] += 1;
            } else {
                let screen = (step(&mut r), step(&mut r));
                let factor = if r.bool() {
                    10f64.powf(r.f64() * 2.0 - 1.0)
                } else {
                    magnitude(&mut r, f64::MAX).abs()
                };
                let under = before.to_world(screen);
                c.zoom_about(screen, factor);
                zooms[usize::from(c == before)] += 1;
                // A committed zoom keeps the world point under the cursor, to rounding.
                if c != before && under.0.is_finite() && under.1.is_finite() {
                    let after = c.to_world(screen);
                    for (a, u, s) in [(after.0, under.0, screen.0), (after.1, under.1, screen.1)] {
                        let scale = 1f64.max(u.abs()).max((s / c.zoom).abs());
                        assert!(
                            (a - u).abs() <= 1e-12 * scale,
                            "run {run} step {step_no}: {c:?}"
                        );
                    }
                }
            }
            let (x, y) = c.origin;
            assert!(
                x.is_finite()
                    && y.is_finite()
                    && x.abs() <= Camera::ORIGIN_MAX
                    && y.abs() <= Camera::ORIGIN_MAX,
                "run {run} step {step_no}: {before:?} -> {c:?}"
            );
        }
    }
    for n in pans.into_iter().chain(zooms) {
        assert!(n >= 1000, "applied/refused: pans {pans:?} zooms {zooms:?}");
    }
}

#[test]
fn normal_pans_and_zooms_still_move_the_camera() {
    let mut c = Camera::new((1e11, -1e11), 1.0);
    c.pan(100.0, -100.0);
    assert_eq!(c.origin, (1e11 - 100.0, -1e11 + 100.0));
    let under = c.to_world((640.0, 360.0));
    c.zoom_about((640.0, 360.0), 2.0);
    assert_eq!(c.zoom, 2.0);
    let after = c.to_world((640.0, 360.0));
    assert!(
        (after.0 - under.0).abs() < 1e-3 && (after.1 - under.1).abs() < 1e-3,
        "{c:?}"
    );
}

#[test]
fn dash_output_is_finite_or_solid_under_any_finite_input() {
    let mut r = fastrand::Rng::with_seed(0xda5);
    for _ in 0..20_000 {
        let width = magnitude(&mut r, f64::from(f32::MAX)) as f32;
        let path = magnitude(&mut r, f64::from(f32::MAX)).abs() as f32;
        for dash in [Dash::Solid, Dash::Dashed, Dash::Dotted] {
            if let Some([on, off]) = dash_array(dash, width, path) {
                assert!(
                    on.is_finite() && off.is_finite() && (on + off).is_finite(),
                    "{dash:?} {width} {path}: [{on}, {off}]"
                );
            }
        }
    }
}
