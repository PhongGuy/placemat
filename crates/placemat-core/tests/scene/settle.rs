use std::time::{Duration, Instant};

use placemat_core::scene::{SETTLE, Settle};

const MS: Duration = Duration::from_millis(1);

#[test]
fn at_rest_before_any_change() {
    let (s, t0) = (Settle::default(), Instant::now());
    assert!(!s.is_moving(t0));
    assert_eq!(s.due(t0), None);
}

#[test]
fn a_change_moves_the_canvas_until_exactly_settle() {
    let (mut s, t0) = (Settle::default(), Instant::now());
    s.camera_changed(t0);
    assert!(s.is_moving(t0));
    assert_eq!(s.due(t0), Some(SETTLE));
    assert!(s.is_moving(t0 + SETTLE - MS));
    assert_eq!(s.due(t0 + SETTLE - MS), Some(MS));
    assert!(!s.is_moving(t0 + SETTLE));
    assert_eq!(s.due(t0 + SETTLE), None);
    assert!(!s.is_moving(t0 + SETTLE * 10));
}

#[test]
fn a_second_change_restarts_the_wait() {
    let (mut s, t0) = (Settle::default(), Instant::now());
    s.camera_changed(t0);
    let t1 = t0 + SETTLE * 2 / 3;
    s.camera_changed(t1);
    assert!(
        s.is_moving(t0 + SETTLE),
        "the first change's deadline no longer counts"
    );
    assert_eq!(s.due(t0 + SETTLE), Some(t1 + SETTLE - (t0 + SETTLE)));
    assert!(!s.is_moving(t1 + SETTLE));
}
