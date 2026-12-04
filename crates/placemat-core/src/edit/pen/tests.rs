use super::{CAPTURE_LERP, Ink, cap, simplify, tolerance};
use crate::board::{Board, Element, ElementId, Kind, LIMITS, Path, Point, Seed, ZKey};

fn line(id: &str, n: usize) -> Element {
    Element::new(
        ElementId::new(id).unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Line(Path::new(Point::new(0, 0), vec![Point::new(0, 0); n])),
    )
}

/// Distance from `p` to the segment `a`-`b`.
fn to_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

#[test]
fn points_left_counts_down_from_the_board_total() {
    let mut b = Board::new();
    assert_eq!(b.points_left(), LIMITS.points_total);
    b.insert(line("l", 4)).unwrap();
    assert_eq!(b.points_left(), LIMITS.points_total - 4);
}

#[test]
fn the_cap_is_the_element_limit_or_the_headroom() {
    assert_eq!(cap(&Board::new()), LIMITS.points_per_element);
    let mut b = Board::new();
    for i in 0..24 {
        b.insert(line(&format!("l{i}"), 10_000)).unwrap();
    }
    b.insert(line("last", 5_000)).unwrap();
    assert_eq!(cap(&b), 5_000);
}

#[test]
fn tolerance_follows_zoom_under_an_eighth_of_the_ink_and_never_below_a_tenth() {
    let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
    assert!(close(tolerance(1.0, 20), 0.375), "width 2: an eighth of 3");
    assert!(close(tolerance(1.0, 40), 0.5), "width 4: half a pixel");
    assert!(
        close(tolerance(0.1, 20), 0.375),
        "zoomed out: the eighth caps it"
    );
    assert!(
        close(tolerance(10.0, 20), 0.1),
        "zoomed in: the tenth floors it"
    );
    assert!(
        close(tolerance(1.0, 5), 0.1),
        "thin ink: the floor wins over the eighth"
    );
    assert!(close(tolerance(1.0, 0), 0.1), "zero width: the floor");
}

#[test]
fn short_inputs_come_back_as_they_are() {
    assert!(simplify(&[], 1.0).is_empty());
    assert_eq!(simplify(&[(1.0, 2.0)], 1.0), [(1.0, 2.0)]);
    assert_eq!(
        simplify(&[(0.0, 0.0), (5.0, 5.0)], 1.0),
        [(0.0, 0.0), (5.0, 5.0)]
    );
}

#[test]
fn a_straight_run_keeps_only_its_ends_and_a_corner_stays() {
    let run: Vec<(f64, f64)> = (0..=10).map(|k| (f64::from(k), 0.0)).collect();
    assert_eq!(simplify(&run, 0.1), [(0.0, 0.0), (10.0, 0.0)]);
    let corner = [(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)];
    assert_eq!(simplify(&corner, 0.1), corner);
}

#[test]
fn every_dropped_point_stays_within_tolerance() {
    let wave: Vec<(f64, f64)> = (0..200)
        .map(|k| (f64::from(k), 20.0 * (f64::from(k) * 0.1).sin()))
        .collect();
    for tol in [0.1, 0.375, 2.0] {
        let kept = simplify(&wave, tol);
        assert_eq!(kept.first(), wave.first(), "tol {tol}: first kept");
        assert_eq!(kept.last(), wave.last(), "tol {tol}: last kept");
        assert!(kept.len() < wave.len(), "tol {tol}: something dropped");
        // Kept points are a subsequence, so each input index lies between two kept indices.
        let idx: Vec<usize> = kept
            .iter()
            .map(|k| {
                wave.iter()
                    .position(|q| q == k)
                    .expect("a kept point is an input point")
            })
            .collect();
        for (i, p) in wave.iter().enumerate() {
            let s = idx
                .windows(2)
                .position(|w| w[0] <= i && i <= w[1])
                .expect("every index is bracketed");
            let d = to_segment(*p, wave[idx[s]], wave[idx[s + 1]]);
            assert!(d <= tol + 1e-9, "tol {tol}: {p:?} is {d} off");
        }
    }
}

#[test]
fn ten_thousand_points_simplify_without_recursion() {
    let zigzag: Vec<(f64, f64)> = (0..10_000)
        .map(|k| (f64::from(k), if k % 2 == 0 { 0.0 } else { 5.0 }))
        .collect();
    assert_eq!(simplify(&zigzag, 0.1).len(), 10_000, "every corner is kept");
}

#[test]
fn a_new_stroke_is_its_press_in_tenths_from_the_snapped_press() {
    let ink = Ink::new((10.4, 20.6), 10);
    assert_eq!(ink.len(), 1);
    let p = ink.path();
    assert_eq!(p.at, Point::new(10, 21));
    assert_eq!(p.points, [Point::new(4, -4)]);
}

#[test]
fn moves_under_one_screen_pixel_are_skipped() {
    let mut ink = Ink::new((0.0, 0.0), 10);
    assert!(!ink.push((0.5, 0.0), 1.0), "half a pixel at zoom 1");
    assert!(ink.push((0.5, 0.0), 4.0), "two pixels at zoom 4");
    assert_eq!(ink.len(), 2);
}

#[test]
fn a_taken_move_lags_toward_the_last_point() {
    let mut ink = Ink::new((0.0, 0.0), 10);
    assert!(ink.push((3.0, 0.0), 1.0));
    // 3 * 0.575 = 1.725 units, 17.25 tenths.
    assert!((3.0 * CAPTURE_LERP - 1.725).abs() < 1e-12);
    assert_eq!(ink.path().points, [Point::new(0, 0), Point::new(17, 0)]);
}

#[test]
fn points_that_round_together_are_dropped() {
    let mut ink = Ink::new((0.0, 0.0), 10);
    assert!(ink.push((0.01, 0.0), 100.0), "a pixel at zoom 100");
    assert_eq!(ink.len(), 2);
    assert_eq!(
        ink.path().points,
        [Point::new(0, 0)],
        "0.00575 rounds to 0 tenths"
    );
}

#[test]
fn the_cap_stops_the_stroke_and_its_release() {
    let mut ink = Ink::new((0.0, 0.0), 3);
    let taken: Vec<bool> = [10.0, 20.0, 30.0, 40.0]
        .iter()
        .map(|&x| ink.push((x, 0.0), 1.0))
        .collect();
    assert_eq!(taken, [true, true, false, false]);
    assert_eq!(ink.len(), 3);
    let done = ink.finish(Some((50.0, 50.0)), 1.0, 20);
    assert!(
        done.points.len() <= 3,
        "the release point does not pass the cap"
    );
    assert_eq!(
        done.points.last(),
        Some(&Point::new(500, 500)),
        "it replaces the last point"
    );
}

#[test]
fn release_ends_the_stroke_under_the_pointer_and_simplifies() {
    let mut ink = Ink::new((0.0, 0.0), 10);
    assert!(ink.push((3.0, 0.0), 1.0));
    let done = ink.finish(Some((3.0, 0.0)), 1.0, 20);
    assert_eq!(done.at, Point::new(0, 0));
    assert_eq!(done.points, [Point::new(0, 0), Point::new(30, 0)]);
}

#[test]
fn a_release_under_a_pixel_away_still_ends_the_stroke_there() {
    let mut ink = Ink::new((0.0, 0.0), 10);
    assert!(ink.push((1.0, 0.0), 1.0));
    // Captured 0.575; the release 0.425 further on is under a pixel but still taken.
    let done = ink.finish(Some((1.0, 0.0)), 1.0, 20);
    assert_eq!(done.points, [Point::new(0, 0), Point::new(10, 0)]);
}

#[test]
fn a_click_released_where_it_pressed_is_a_dot() {
    let ink = Ink::new((2.0, 3.0), 10);
    assert_eq!(
        ink.finish(Some((2.0, 3.0)), 1.0, 20).points,
        [Point::new(0, 0)]
    );
}

#[test]
fn finishing_without_a_release_keeps_what_was_captured() {
    let mut ink = Ink::new((0.0, 0.0), 10);
    assert!(ink.push((3.0, 0.0), 1.0));
    assert_eq!(
        ink.finish(None, 1.0, 20).points,
        [Point::new(0, 0), Point::new(17, 0)]
    );
}

#[test]
fn the_pixel_filter_measures_from_the_last_taken_pointer_position() {
    let mut ink = Ink::new((0.0, 0.0), 10);
    assert!(ink.push((1.0, 0.0), 1.0), "a pixel from the press");
    // 0.95 from the raw (1, 0) but about 1.04 from the captured (0.575, 0).
    assert!(
        !ink.push((1.0, 0.95), 1.0),
        "under a pixel from the raw position"
    );
    assert_eq!(ink.len(), 2);

    // A refused move leaves the raw position where it was, so a slow drag still lands.
    let mut slow = Ink::new((0.0, 0.0), 10);
    assert!(!slow.push((0.5, 0.0), 1.0), "half a pixel is refused");
    assert!(
        slow.push((1.0, 0.0), 1.0),
        "a pixel from the press, not from the refused move"
    );
    assert_eq!(slow.len(), 2);
}
