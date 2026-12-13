//! The SVG for shapes: the frame, each set's paint, dashes, floors, thin ink and colours.

use placemat_core::board::{
    Arrow, ArrowEnd, Board, Boxed, Colour, Dash, Element, ElementId, Fill, FillStyle, Head, Kind,
    Path, Point, Seed, Size, ZKey,
};
use placemat_core::export::{self, ExportError, Options};
use placemat_core::font::BundledMeasure;
use placemat_core::scene::{Scene, SetKind};

use crate::util::{svg_of, svg_with, view_box};

fn el(i: &str, z: &str, kind: Kind) -> Element {
    let mut e = Element::new(
        ElementId::new(i).unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new(z).unwrap(),
        kind,
    );
    e.stroke.roughness = 0;
    e
}

fn rect(i: &str, z: &str, x: i32, fill: Fill) -> Element {
    let mut body = Boxed::new(Point::new(x, 0), Size::new(200, 100));
    body.fill = fill;
    el(i, z, Kind::Rect(body))
}

fn line(points: Vec<Point>, width: u16, dash: Dash) -> Element {
    let mut e = el("l", "a1", Kind::Line(Path::new(Point::new(0, 0), points)));
    (e.stroke.width, e.stroke.dash) = (width, dash);
    e
}

fn ink(width: u16) -> Element {
    let pts = vec![Point::new(0, 0), Point::new(500, 0), Point::new(1000, 300)];
    let mut e = el("f", "a1", Kind::Freedraw(Path::new(Point::new(0, 0), pts)));
    e.stroke.width = width;
    e
}

fn board(es: Vec<Element>) -> Board {
    let mut b = Board::new();
    for e in es {
        b.insert(e).unwrap();
    }
    b
}

fn paths(svg: &str) -> Vec<&str> {
    svg.lines().filter(|l| l.starts_with("<path")).collect()
}

fn sets(b: &Board, kind: SetKind) -> usize {
    let scene = Scene::build(b, &BundledMeasure);
    scene
        .visible(scene.bounds().unwrap())
        .flat_map(|v| &v.geometry.rough)
        .filter(|s| s.kind == kind)
        .count()
}

#[test]
fn an_empty_board_is_refused_and_nothing_is_written() {
    let mut out = Vec::new();
    let r = export::svg(&Board::new(), &Options::default(), &mut out);
    assert!(matches!(r, Err(ExportError::Empty)), "{r:?}");
    assert!(out.is_empty());
}

#[test]
fn the_view_box_is_the_scene_bounds_plus_the_margin_behind_a_white_background() {
    let b = board(vec![rect("a", "a1", 0, Fill::None)]);
    let s = Scene::build(&b, &BundledMeasure).bounds().unwrap();
    let svg = svg_of(&b);
    let want = [
        s.x0 - 16.0,
        s.y0 - 16.0,
        s.width() + 32.0,
        s.height() + 32.0,
    ];
    for (got, want) in view_box(&svg).iter().zip(want) {
        assert!((got - want).abs() <= 0.0051, "{got} vs {want}");
    }
    let bg = svg.lines().nth(1).unwrap();
    assert!(
        bg.starts_with("<rect ") && bg.ends_with(r##"fill="#ffffff"/>"##),
        "{bg}"
    );
}

#[test]
fn the_margin_and_background_follow_the_options() {
    let b = board(vec![rect("a", "a1", 0, Fill::None)]);
    let mut o = Options::default();
    (o.margin, o.background) = (40.0, None);
    let svg = svg_with(&b, &o);
    assert!(!svg.contains("<rect"), "no background");
    assert!((view_box(&svg)[2] - view_box(&svg_of(&b))[2] - 48.0).abs() <= 0.01);
    o.margin = -5.0;
    let negative = view_box(&svg_with(&b, &o))[2];
    o.margin = 0.0;
    assert_eq!(
        negative,
        view_box(&svg_with(&b, &o))[2],
        "a negative margin counts as 0"
    );
}

#[test]
fn a_solid_box_fills_evenodd_and_strokes_bevelled_with_round_caps() {
    let blue = Colour::rgb(0xa5, 0xd8, 0xff);
    let b = board(vec![rect(
        "a",
        "a1",
        0,
        Fill::Colour {
            colour: blue,
            style: FillStyle::Solid,
        },
    )]);
    let svg = svg_of(&b);
    let p = paths(&svg);
    assert_eq!(p.len(), sets(&b, SetKind::Fill) + sets(&b, SetKind::Stroke));
    assert!(
        p.iter()
            .any(|l| l.contains(r##"fill="#a5d8ff" fill-rule="evenodd""##)),
        "{svg}"
    );
    let stroke = r##"fill="none" stroke="#1e1e1e" stroke-width="2" stroke-linecap="round" stroke-linejoin="bevel"/>"##;
    assert!(p.iter().any(|l| l.ends_with(stroke)), "{svg}");
}

#[test]
fn a_dashed_arrow_dashes_its_shaft_and_never_its_heads() {
    let mut a = Arrow::new(
        ArrowEnd::Free(Point::new(0, 0)),
        ArrowEnd::Free(Point::new(400, 0)),
    );
    (a.heads.start, a.heads.end) = (Head::Arrow, Head::Triangle);
    let mut e = el("a", "a1", Kind::Arrow(a));
    e.stroke.dash = Dash::Dashed;
    let b = board(vec![e]);
    let svg = svg_of(&b);
    let dashed = paths(&svg)
        .iter()
        .filter(|l| l.contains(r#"stroke-dasharray="8 10""#))
        .count();
    assert_eq!(dashed, sets(&b, SetKind::Stroke));
    let plain = paths(&svg)
        .iter()
        .filter(|l| l.contains("stroke=") && !l.contains("dasharray"))
        .count();
    assert_eq!(plain, sets(&b, SetKind::Undashed));
}

#[test]
fn a_zero_width_dashed_line_strokes_at_the_floor_with_floored_dashes() {
    let svg = svg_of(&board(vec![line(
        vec![Point::new(0, 0), Point::new(3000, 0)],
        0,
        Dash::Dashed,
    )]));
    assert!(
        svg.contains(r#"stroke-width="1""#) && svg.contains(r#"stroke-dasharray="4 5""#),
        "{svg}"
    );
}

#[test]
fn a_dash_past_the_period_cap_draws_solid() {
    let far = line(
        vec![Point::new(0, 0), Point::new(100_000_000, 0)],
        0,
        Dash::Dashed,
    );
    assert!(!svg_of(&board(vec![far])).contains("dasharray"));
}

#[test]
fn wide_ink_fills_nonzero_and_thin_ink_strokes_its_spine_one_unit_wide() {
    let wide = svg_of(&board(vec![ink(40)]));
    assert!(
        wide.contains(r#"fill-rule="nonzero""#) && !wide.contains("stroke-width"),
        "{wide}"
    );
    let thin = svg_of(&board(vec![ink(5)]));
    assert!(
        !thin.contains("nonzero") && thin.contains(r#"stroke-width="1""#),
        "{thin}"
    );
}

#[test]
fn a_translucent_colour_is_six_digit_hex_and_an_opacity() {
    let mut e = rect("a", "a1", 0, Fill::None);
    e.stroke.colour = Colour::rgba(0x1e, 0x1e, 0x1e, 0x80);
    let svg = svg_of(&board(vec![e]));
    assert!(
        svg.contains(r##"stroke="#1e1e1e" stroke-opacity="0.5""##),
        "{svg}"
    );
}

#[test]
fn elements_come_in_paint_order_each_in_its_own_group() {
    let svg = svg_of(&board(vec![
        rect("a", "a2", 0, Fill::None),
        rect("b", "a1", 500, Fill::None),
    ]));
    let b = svg.find("translate(500 0)").unwrap();
    let a = svg.find("translate(0 0)").unwrap();
    assert!(b < a, "a1 paints before a2");
    assert_eq!(svg.matches("<g ").count(), 2);
}

#[test]
fn a_far_head_is_written_in_its_own_frame_and_nothing_else_moves() {
    let m = 1 << 24;
    let mut a = Arrow::new(
        ArrowEnd::Free(Point::new(-m, -m)),
        ArrowEnd::Free(Point::new(m, m)),
    );
    (a.heads.start, a.heads.end) = (Head::None, Head::Arrow);
    let svg = svg_of(&board(vec![el("a", "a1", Kind::Arrow(a))]));
    let p = paths(&svg);
    assert_eq!(p.len(), 2, "the shaft and one head: {svg}");
    let (shaft, head) = (p.first().unwrap(), p.last().unwrap());
    assert!(
        !shaft.contains("transform="),
        "the shaft stays in the element frame: {shaft}"
    );
    assert!(
        head.contains(r#"" transform="translate(33554432 33554432)""#),
        "the head is moved to the shaft's end: {head}"
    );
    let small = svg_of(&board(vec![rect("r", "a1", 0, Fill::None)]));
    assert!(
        paths(&small).iter().all(|l| !l.contains("transform=")),
        "a set at its element origin writes no transform: {small}"
    );
}
