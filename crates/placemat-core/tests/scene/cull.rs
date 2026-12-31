//! The flat cull scan, paint order and the invalidate choke point.

use placemat_core::board::{Align, ArrowEnd, Board, Element, ElementId, Kind, Point, Seed, Text};
use placemat_core::font::BundledMeasure;
use placemat_core::scene::{Rect, Scene};

use crate::util::{Row, STUB, arrow, everything, id, rect, rows, small_board, z};

fn order(rows: &[Row]) -> Vec<(&str, u32)> {
    rows.iter().map(|r| (r.0.as_str(), r.1)).collect()
}

#[test]
fn visible_returns_the_intersecting_elements_in_paint_order() {
    let mut board = Board::new();
    for e in [
        rect("a", "a3", 0, 0),
        rect("b", "a1", 1000, 0),
        rect("c", "a2", 0, 0),
    ] {
        board.insert(e).unwrap();
    }
    let scene = Scene::build(&board, &STUB);
    assert_eq!(
        order(&rows(&scene, everything())),
        [("b", 0), ("c", 1), ("a", 2)]
    );
    assert_eq!(
        order(&rows(&scene, Rect::new(0.0, 0.0, 300.0, 150.0))),
        [("c", 1), ("a", 2)]
    );
    assert!(
        rows(&scene, Rect::new(5000.0, 5000.0, 6000.0, 6000.0)).is_empty(),
        "far view not empty"
    );
}

#[test]
fn equal_z_keys_paint_in_id_order() {
    let mut board = Board::new();
    board.insert(rect("m", "a1", 0, 0)).unwrap();
    board.insert(rect("k", "a1", 0, 0)).unwrap();
    assert_eq!(
        order(&rows(&Scene::build(&board, &STUB), everything())),
        [("k", 0), ("m", 1)]
    );
}

#[test]
fn bounds_is_the_union_or_none_when_empty() {
    assert_eq!(Scene::build(&Board::new(), &STUB).bounds(), None);
    let mut board = Board::new();
    board.insert(rect("a", "a1", 0, 0)).unwrap();
    board.insert(rect("b", "a1", 1000, 500)).unwrap();
    let b = Scene::build(&board, &STUB).bounds().unwrap();
    assert!(
        b.x0 <= 0.0 && b.y0 <= 0.0 && b.x1 >= 1200.0 && b.y1 >= 600.0,
        "{b:?}"
    );
}

#[test]
fn moving_a_target_regenerates_its_bound_arrows() {
    let mut board = Board::new();
    for e in [
        rect("a", "a1", 0, 0),
        rect("b", "a1", 400, 0),
        arrow("x", "a2", "a", "b"),
    ] {
        board.insert(e).unwrap();
    }
    let mut scene = Scene::build(&board, &STUB);
    let before = rows(&scene, everything());
    board.insert(rect("b", "a1", 400, 300)).unwrap();
    scene.invalidate(&board, &STUB, &id("b"));
    let after = rows(&scene, everything());
    assert_eq!(after, rows(&Scene::build(&board, &STUB), everything()));
    let arrow_bounds = |rows: &[Row]| rows.iter().find(|r| r.0 == "x").unwrap().2;
    assert_ne!(
        arrow_bounds(&before),
        arrow_bounds(&after),
        "the arrow kept its old ends"
    );
}

#[test]
fn invalidate_adds_removes_and_reranks() {
    let mut board = Board::new();
    for e in [rect("a", "a1", 0, 0), rect("b", "a2", 0, 0)] {
        board.insert(e).unwrap();
    }
    let mut scene = Scene::build(&board, &STUB);
    let mut a = board.get(&id("a")).unwrap().clone();
    a.z = z("a3");
    board.insert(a).unwrap();
    scene.invalidate(&board, &STUB, &id("a"));
    assert_eq!(order(&rows(&scene, everything())), [("b", 0), ("a", 1)]);
    board.remove(&id("b"));
    scene.invalidate(&board, &STUB, &id("b"));
    board.insert(rect("c", "a01", 0, 0)).unwrap();
    scene.invalidate(&board, &STUB, &id("c"));
    assert_eq!(order(&rows(&scene, everything())), [("c", 0), ("a", 1)]);
}

fn shift(kind: &mut Kind, dx: i32, dy: i32) {
    let p = match kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => &mut b.at,
        Kind::Line(p) | Kind::Freedraw(p) => &mut p.at,
        Kind::Text(t) => &mut t.at,
        Kind::Arrow(a) => {
            let ArrowEnd::Free(p) = &mut a.from else {
                return;
            };
            p
        }
        _ => return,
    };
    (p.x, p.y) = (p.x + dx, p.y + dy);
}

/// One random edit; returns the id to invalidate.
fn edit(b: &mut Board, r: &mut fastrand::Rng) -> ElementId {
    let ids: Vec<ElementId> = b.elements().map(|e| e.id.clone()).collect();
    if ids.is_empty() || r.u8(..4) == 0 {
        let new = format!("n{}", r.u32(..));
        b.insert(rect(&new, "a2", r.i32(-2000..=2000), 0)).unwrap();
        return id(&new);
    }
    let target = ids[r.usize(..ids.len())].clone();
    let mut e = b.get(&target).unwrap().clone();
    match r.u8(..3) {
        0 => drop(b.remove(&target)),
        1 => {
            e.z = z(["a01", "a2", "a4"][r.usize(..3)]);
            b.insert(e).unwrap();
        }
        _ => {
            shift(&mut e.kind, r.i32(-500..=500), r.i32(-500..=500));
            b.insert(e).unwrap();
        }
    }
    target
}

#[test]
fn invalidate_after_any_edit_matches_a_fresh_build() {
    for s in 0..50 {
        let mut r = fastrand::Rng::with_seed(s);
        let mut board = small_board(&mut r);
        let mut scene = Scene::build(&board, &STUB);
        for step in 0..8 {
            let changed = edit(&mut board, &mut r);
            scene.invalidate(&board, &STUB, &changed);
            let fresh = rows(&Scene::build(&board, &STUB), everything());
            assert_eq!(rows(&scene, everything()), fresh, "seed {s} step {step}");
        }
    }
}

/// Whether the canvas's cull keeps the one element of `scene` in a view of `x0` to `x1`.
fn kept(scene: &Scene, x0: f64, x1: f64) -> bool {
    let view = Rect::new(x0, 0.0, x1, 25.0);
    let mut seen = scene.visible_moved(view, (0.0, 0.0), |_| false);
    seen.next().is_some_and(|v| {
        assert_eq!(Some(v.bounds), scene.bounds(), "the cull widens no bounds");
        true
    })
}

#[test]
fn a_text_a_fallback_font_paints_past_its_box_is_not_culled_at_the_views_edge() {
    // Noto Sans Hebrew paints this line 129.8 wide at size 20, some 26 past its box.
    const PAINTED: f64 = 129.8;
    for align in [Align::Left, Align::Center, Align::Right] {
        let mut t = Text::new(Point::new(0, 0), "ממשק משתמש".to_owned());
        t.font.align = align;
        let mut board = Board::new();
        let text = Element::new(id("t"), Seed::new(1).unwrap(), z("a1"), Kind::Text(t));
        board.insert(text).unwrap();
        let scene = Scene::build(&board, &BundledMeasure);
        let laid = scene.bounds().unwrap().x1;
        assert!(PAINTED - laid > 20.0, "laid out {laid} wide");
        // Where the ink ends on each side, as the canvas aligns it within the box.
        let left = match align {
            Align::Left => 0.0,
            Align::Center => (laid - PAINTED) / 2.0,
            Align::Right | _ => laid - PAINTED,
        };
        let right = left + PAINTED;
        if left < 0.0 {
            assert!(kept(&scene, -500.0, left + 1.0), "{align:?}: the left end");
        }
        if right > laid {
            assert!(kept(&scene, right - 1.0, 900.0), "{align:?}: the right end");
        }
        assert!(!kept(&scene, laid + 300.0, 900.0), "{align:?}: far off");
        assert!(!kept(&scene, -900.0, -300.0), "{align:?}: far off");
    }
}

#[test]
fn a_text_the_face_covers_is_culled_at_its_box() {
    let t = Text::new(Point::new(0, 0), "Ærø Привет".to_owned());
    let mut board = Board::new();
    let text = Element::new(id("t"), Seed::new(1).unwrap(), z("a1"), Kind::Text(t));
    board.insert(text).unwrap();
    let scene = Scene::build(&board, &BundledMeasure);
    let laid = scene.bounds().unwrap().x1;
    assert!(kept(&scene, laid - 1.0, 900.0));
    assert!(!kept(&scene, laid + 1.0, 900.0));
}
