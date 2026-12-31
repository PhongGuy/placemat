//! Hit testing on the true outline, topmost first, and the containing marquee query.

use placemat_core::board::{
    Arrow, ArrowEnd, Board, Boxed, Colour, Element, Fill, FillStyle, Kind, Path, Point, Seed, Size,
    Text,
};
use placemat_core::scene::{INK_SIZE_FACTOR, Rect, Scene};

use crate::util::{STUB, everything, id, z};

fn solid(mut b: Boxed) -> Boxed {
    b.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Solid,
    };
    b
}

fn boxed(x: i32, y: i32) -> Boxed {
    Boxed::new(Point::new(x, y), Size::new(200, 100))
}

fn el(i: &str, z_key: &str, kind: Kind) -> Element {
    Element::new(id(i), Seed::new(1).unwrap(), z(z_key), kind)
}

fn scene_of(elements: Vec<Element>) -> (Board, Scene) {
    let mut board = Board::new();
    for e in elements {
        board.insert(e).unwrap();
    }
    let scene = Scene::build(&board, &STUB);
    (board, scene)
}

fn hit(s: &(Board, Scene), x: f64, y: f64, margin: f64) -> Option<String> {
    s.1.hit(&s.0, (x, y), margin).map(ToString::to_string)
}

#[test]
fn overlapping_filled_boxes_hit_the_topmost() {
    let s = scene_of(vec![
        el("a", "a1", Kind::Rect(solid(boxed(0, 0)))),
        el("b", "a2", Kind::Rect(solid(boxed(100, 0)))),
    ]);
    assert_eq!(hit(&s, 150.0, 50.0, 1.0).as_deref(), Some("b"));
    assert_eq!(hit(&s, 50.0, 50.0, 1.0).as_deref(), Some("a"));
    assert_eq!(hit(&s, 250.0, 50.0, 1.0).as_deref(), Some("b"));
    assert_eq!(hit(&s, 350.0, 50.0, 1.0), None);
}

#[test]
fn an_unfilled_box_hits_on_its_outline_only() {
    // Default stroke width 20 tenths: half is 1 unit, so margin 1 gives a 2-unit band.
    let s = scene_of(vec![el("a", "a1", Kind::Rect(boxed(0, 0)))]);
    assert_eq!(hit(&s, 100.0, 50.0, 1.0), None);
    assert_eq!(hit(&s, 0.5, 50.0, 1.0).as_deref(), Some("a"));
    assert_eq!(hit(&s, 201.5, 50.0, 1.0).as_deref(), Some("a"));
    assert_eq!(hit(&s, 203.5, 50.0, 1.0), None);
}

#[test]
fn a_diamond_misses_its_box_corners() {
    let s = scene_of(vec![el("d", "a1", Kind::Diamond(solid(boxed(0, 0))))]);
    assert_eq!(hit(&s, 100.0, 50.0, 1.0).as_deref(), Some("d"));
    assert_eq!(hit(&s, 5.0, 5.0, 1.0), None);
    assert_eq!(hit(&s, 195.0, 95.0, 1.0), None);
    assert_eq!(hit(&s, 50.0, 25.0, 1.0).as_deref(), Some("d"));
}

#[test]
fn an_ellipse_misses_inside_its_box_but_outside_the_curve() {
    let s = scene_of(vec![el("e", "a1", Kind::Ellipse(solid(boxed(0, 0))))]);
    assert_eq!(hit(&s, 100.0, 50.0, 1.0).as_deref(), Some("e"));
    assert_eq!(hit(&s, 10.0, 10.0, 1.0), None);
    assert_eq!(hit(&s, 190.0, 90.0, 1.0), None);
    assert_eq!(hit(&s, 100.0, 1.0, 1.0).as_deref(), Some("e"));
}

#[test]
fn a_diagonal_line_hits_within_tolerance_and_scales_with_margin() {
    // Points are tenths relative to `at`: (0,0) to (100,100) in world units.
    let line = Path::new(
        Point::new(0, 0),
        vec![Point::new(0, 0), Point::new(1000, 1000)],
    );
    let s = scene_of(vec![el("l", "a1", Kind::Line(line))]);
    assert_eq!(hit(&s, 50.0, 50.0, 1.0).as_deref(), Some("l"));
    // Distance from (50,52) to y=x is about 1.41, inside 1 + 1.
    assert_eq!(hit(&s, 50.0, 52.0, 1.0).as_deref(), Some("l"));
    // Distance about 8.49: outside 1 + 1, inside 10 + 1.
    assert_eq!(hit(&s, 50.0, 62.0, 1.0), None);
    assert_eq!(hit(&s, 50.0, 62.0, 10.0).as_deref(), Some("l"));
    // Inside the bounding box but far from the line.
    assert_eq!(hit(&s, 90.0, 10.0, 1.0), None);
}

#[test]
fn a_diagonal_arrow_hits_its_shaft_not_its_box() {
    let a = Arrow::new(
        ArrowEnd::Free(Point::new(0, 0)),
        ArrowEnd::Free(Point::new(100, 100)),
    );
    let s = scene_of(vec![el("x", "a1", Kind::Arrow(a))]);
    assert_eq!(hit(&s, 40.0, 40.0, 1.0).as_deref(), Some("x"));
    assert_eq!(hit(&s, 90.0, 10.0, 1.0), None);
}

#[test]
fn text_hits_on_its_bounds() {
    let t = Text::new(Point::new(0, 0), "hello".into());
    let s = scene_of(vec![el("t", "a1", Kind::Text(t))]);
    let b = s.1.bounds_of(&id("t")).unwrap();
    let centre = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
    assert_eq!(hit(&s, centre.0, centre.1, 1.0).as_deref(), Some("t"));
    assert_eq!(hit(&s, b.x1 + 50.0, centre.1, 1.0), None);
}

#[test]
fn contained_takes_wholly_inside_bounds_in_paint_order() {
    let (_, scene) = scene_of(vec![
        el("b", "a1", Kind::Rect(boxed(300, 0))),
        el("a", "a2", Kind::Rect(boxed(0, 0))),
    ]);
    let ids = |r: Rect| {
        scene
            .contained(r)
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(Rect::new(-20.0, -20.0, 250.0, 150.0)), ["a"]);
    assert_eq!(ids(Rect::new(-20.0, -20.0, 550.0, 150.0)), ["b", "a"]);
    assert_eq!(ids(Rect::new(-20.0, -20.0, 400.0, 150.0)), ["a"]);
    assert!(ids(Rect::new(1000.0, 1000.0, 2000.0, 2000.0)).is_empty());
    assert!(scene.bounds_of(&id("nope")).is_none());
    assert!(scene.bounds_of(&id("a")).unwrap().intersects(&everything()));
}

#[test]
fn a_freedraw_hits_anywhere_on_its_ink_but_not_in_its_loop() {
    // Centreline (0,0) (30,0) (30,20) (15,20) (15,-15); the last run crosses the first at (15, 0).
    let points = [(0, 0), (300, 0), (300, 200), (150, 200), (150, -150)]
        .map(|(x, y)| Point::new(x, y))
        .to_vec();
    let s = scene_of(vec![el(
        "ink",
        "a1",
        Kind::Freedraw(Path::new(Point::new(0, 0), points)),
    )]);
    assert_eq!(
        hit(&s, 8.0, 0.0, 0.0).as_deref(),
        Some("ink"),
        "inside the ink"
    );
    assert_eq!(
        hit(&s, 15.0, 0.0, 0.0).as_deref(),
        Some("ink"),
        "where the loop crosses itself"
    );
    // At least 7 units from every centreline run, so outside the ink for any SIZE_FACTOR under 6.
    assert_eq!(hit(&s, 22.0, 10.0, 0.0), None, "inside the loop's hole");
}

#[test]
fn a_wide_freedraw_hits_deep_inside_its_ink_and_not_past_its_edge() {
    // Width 4 units inks a radius of 2 * INK_SIZE_FACTOR around the centreline.
    let mut e = el(
        "ink",
        "a1",
        Kind::Freedraw(Path::new(
            Point::new(0, 0),
            vec![Point::new(0, 0), Point::new(300, 0)],
        )),
    );
    e.stroke.width = 40;
    let s = scene_of(vec![e]);
    let r = 2.0 * f64::from(INK_SIZE_FACTOR);
    assert_eq!(
        hit(&s, 15.0, 0.0, 0.0).as_deref(),
        Some("ink"),
        "on the centreline"
    );
    // Past the painted edge, a zero margin misses: the ink's edge already is the stroke's.
    assert_eq!(hit(&s, 15.0, r + 0.1, 0.0), None, "just past the ink");
    assert_eq!(
        hit(&s, 15.0, r + 0.1, 0.2).as_deref(),
        Some("ink"),
        "within the margin"
    );
}

#[test]
fn a_text_of_no_width_is_still_picked_near_its_line() {
    // A lone direction mark: shown, so not tagged, with nothing to draw.
    let t = Text::new(Point::new(0, 0), "\u{200F}".into());
    let mut board = Board::new();
    board.insert(el("t", "a1", Kind::Text(t))).unwrap();
    let scene = Scene::build(&board, &placemat_core::font::BundledMeasure);
    let bounds = scene.bounds().unwrap();
    assert_eq!((bounds.x0, bounds.x1), (0.0, 0.0));
    let s = (board, scene);
    assert_eq!(hit(&s, 2.0, 10.0, 4.0).as_deref(), Some("t"));
    assert_eq!(hit(&s, 12.0, 10.0, 4.0), None);
}
