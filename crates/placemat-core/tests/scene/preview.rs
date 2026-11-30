//! The drag preview's cull: moved elements are culled and reported where they are drawn.

use placemat_core::board::Board;
use placemat_core::scene::{Rect, Scene};

use crate::util::{STUB, everything, rect};

fn two() -> Scene {
    let mut b = Board::new();
    b.insert(rect("a", "a1", 0, 0)).unwrap();
    b.insert(rect("b", "a2", 2000, 0)).unwrap();
    Scene::build(&b, &STUB)
}

#[test]
fn a_shape_dragged_into_view_is_culled_at_its_shifted_place() {
    let scene = two();
    let view = Rect::new(0.0, 0.0, 800.0, 600.0);
    let plain: Vec<String> = scene.visible(view).map(|v| v.id.to_string()).collect();
    assert_eq!(plain, ["a"]);
    let original = scene
        .visible(everything())
        .find(|v| v.id.as_str() == "b")
        .unwrap();
    let moved: Vec<_> = scene
        .visible_moved(view, (-1900.0, 0.0), |id| id.as_str() == "b")
        .collect();
    assert_eq!(
        moved.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    let b = moved[1];
    assert_eq!(b.rank, original.rank);
    assert_eq!(
        b.bounds,
        Rect::new(
            original.bounds.x0 - 1900.0,
            original.bounds.y0,
            original.bounds.x1 - 1900.0,
            original.bounds.y1
        )
    );
    assert_eq!(b.origin, (original.origin.0 - 1900.0, original.origin.1));
}

#[test]
fn a_shape_dragged_out_of_view_is_culled() {
    let scene = two();
    let view = Rect::new(0.0, 0.0, 800.0, 600.0);
    let moved: Vec<String> = scene
        .visible_moved(view, (5000.0, 0.0), |id| id.as_str() == "a")
        .map(|v| v.id.to_string())
        .collect();
    assert!(moved.is_empty());
}

#[test]
fn a_zero_offset_matches_visible() {
    let scene = two();
    let a: Vec<_> = scene.visible(everything()).collect();
    let b: Vec<_> = scene
        .visible_moved(everything(), (0.0, 0.0), |_| true)
        .collect();
    assert_eq!(a, b);
}
