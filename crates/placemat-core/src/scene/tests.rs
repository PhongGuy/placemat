//! The value types, and how invalidate keeps the private arrow links current.

use std::borrow::Cow;

use super::{FixedAdvance, Geometry, Op, Op32, OpSet, Rect, Scene, SetKind, TextMeasure};
use crate::board::{
    Align, Anchor, Arrow, ArrowEnd, Board, Boxed, Colour, Element, ElementId, Fill, FillStyle,
    Font, FontFamily, Kind, LABEL_FONT, Point, Seed, Size, Text, ZKey,
};

const STUB: FixedAdvance = FixedAdvance::new(0.5, 1.25);

fn id(s: &str) -> ElementId {
    ElementId::new(s).unwrap()
}

fn rect(i: &str, x: i32) -> Element {
    let body = Boxed::new(Point::new(x, 0), Size::new(200, 100));
    Element::new(
        id(i),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Rect(body),
    )
}

fn arrow(from: &str, to: &str) -> Element {
    let end = |t: &str, x| ArrowEnd::Bound {
        target: id(t),
        anchor: Anchor::new(x, 5_000),
    };
    let a = Arrow::new(end(from, 10_000), end(to, 0));
    Element::new(
        id("x"),
        Seed::new(2).unwrap(),
        ZKey::new("a2").unwrap(),
        Kind::Arrow(a),
    )
}

type Row = (String, u32, Rect, (f64, f64), Geometry);

/// Everything `visible` reports for the whole scene, since `Scene` has no equality of its own.
fn rows(scene: &Scene) -> Vec<Row> {
    let all = Rect::new(-1e12, -1e12, 1e12, 1e12);
    let row = |v: super::Visible<'_>| {
        (
            v.id.to_string(),
            v.rank,
            v.bounds,
            v.origin,
            v.geometry.clone(),
        )
    };
    scene.visible(all).map(row).collect()
}

fn targets_of<'a>(scene: &'a Scene, arrow: &str) -> Vec<&'a str> {
    let arrow = id(arrow);
    let under = scene.arrows.iter().filter(|(_, set)| set.contains(&arrow));
    under.map(|(t, _)| t.as_str()).collect()
}

#[test]
fn invalidate_relinks_a_rebound_arrow() {
    let mut board = Board::new();
    for (i, x) in [("a", 0), ("b", 400), ("c", 800)] {
        board.insert(rect(i, x)).unwrap();
    }
    board.insert(arrow("a", "b")).unwrap();
    let mut scene = Scene::build(&board, &STUB);
    assert_eq!(targets_of(&scene, "x"), ["a", "b"]);

    // Rebinding moves the arrow from under b to under c, so moving c must now redraw it.
    board.insert(arrow("a", "c")).unwrap();
    scene.invalidate(&board, &STUB, &id("x"));
    assert_eq!(targets_of(&scene, "x"), ["a", "c"]);

    board.insert(rect("c", 1600)).unwrap();
    scene.invalidate(&board, &STUB, &id("c"));
    let fresh = Scene::build(&board, &STUB);
    assert_eq!(rows(&scene), rows(&fresh));
    // An emptied set left under b would never show in the rows, only in the map.
    assert_eq!(scene.arrows, fresh.arrows);
}

#[test]
fn rect_new_sorts_each_axis() {
    let r = Rect::new(10.0, 5.0, -2.0, 7.0);
    assert_eq!((r.x0, r.y0, r.x1, r.y1), (-2.0, 5.0, 10.0, 7.0));
    assert_eq!((r.width(), r.height()), (12.0, 2.0));
}

#[test]
fn rects_that_touch_intersect_and_union_covers_both() {
    let a = Rect::new(0.0, 0.0, 10.0, 10.0);
    assert!(
        a.intersects(&Rect::new(10.0, 10.0, 20.0, 20.0)),
        "touching corners"
    );
    assert!(!a.intersects(&Rect::new(10.5, 0.0, 20.0, 10.0)), "apart");
    assert_eq!(
        a.union(&Rect::new(-5.0, 3.0, 4.0, 30.0)),
        Rect::new(-5.0, 0.0, 10.0, 30.0)
    );
}

#[test]
fn fixed_advance_counts_characters_not_bytes_in_every_family() {
    let m = FixedAdvance::new(0.5, 1.25);
    for family in [FontFamily::Hand, FontFamily::Normal, FontFamily::Code] {
        assert_eq!(m.line_width("é€a", 20.0, family), 3.0 * 0.5 * 20.0);
        assert_eq!(m.line_height(20.0, family), 1.25 * 20.0);
    }
}

/// One em per char in the hand face, half in the plain face, a quarter in the code face, so a
/// width names the family it was measured in.
struct ByFamily;

impl TextMeasure for ByFamily {
    fn line_width(&self, line: &str, size: f32, family: FontFamily) -> f32 {
        let em = match family {
            FontFamily::Hand => 1.0,
            FontFamily::Normal => 0.5,
            FontFamily::Code => 0.25,
        };
        line.chars().count() as f32 * em * size
    }
    fn line_height(&self, size: f32, _: FontFamily) -> f32 {
        1.25 * size
    }
}

fn text(i: &str, family: FontFamily, content: &str) -> Element {
    let mut t = Text::new(Point::new(0, 300), content.to_owned());
    t.font = Font {
        family,
        size: 200,
        align: Align::Left,
    };
    Element::new(
        id(i),
        Seed::new(3).unwrap(),
        ZKey::new("a3").unwrap(),
        Kind::Text(t),
    )
}

#[test]
fn the_label_default_is_hand_at_20_centred() {
    assert_eq!(
        (LABEL_FONT.family, LABEL_FONT.size, LABEL_FONT.align),
        (FontFamily::Hand, 200, Align::Center)
    );
}

#[test]
fn free_text_measures_in_its_own_family() {
    for (family, em) in [
        (FontFamily::Hand, 1.0f32),
        (FontFamily::Normal, 0.5),
        (FontFamily::Code, 0.25),
    ] {
        let mut board = Board::new();
        board.insert(text("t", family, "abcd")).unwrap();
        let [(_, _, bounds, _, g)] =
            <[Row; 1]>::try_from(rows(&Scene::build(&board, &ByFamily))).unwrap();
        assert_eq!(
            bounds.x1 - bounds.x0,
            f64::from(4.0 * em * 20.0),
            "{family:?}"
        );
        let label = g.label.unwrap();
        assert_eq!((label.family, label.world_size), (family, 20.0));
    }
}

#[test]
fn box_and_arrow_labels_measure_in_the_label_font() {
    let mut board = Board::new();
    let mut r = rect("r", 0);
    if let Kind::Rect(b) = &mut r.kind {
        b.label = Some("abcd".to_owned());
    }
    board.insert(r).unwrap();
    let mut a = Arrow::new(
        ArrowEnd::Free(Point::new(0, 400)),
        ArrowEnd::Free(Point::new(400, 400)),
    );
    a.label = Some("ab".to_owned());
    let a = Element::new(
        id("x"),
        Seed::new(2).unwrap(),
        ZKey::new("a2").unwrap(),
        Kind::Arrow(a),
    );
    board.insert(a).unwrap();
    let rows = rows(&Scene::build(&board, &ByFamily));
    let label = |i: &str| {
        rows.iter()
            .find(|r| r.0 == i)
            .and_then(|r| r.4.label.clone())
            .unwrap()
    };
    let boxed = label("r");
    assert_eq!((boxed.family, boxed.world_size), (FontFamily::Hand, 20.0));
    // A 200 x 100 box: the 80-wide, 25-high block is centred on (100, 50).
    assert_eq!(boxed.at, (60.0, 37.5));
    let arrowed = label("x");
    assert_eq!(
        (arrowed.family, arrowed.world_size),
        (FontFamily::Hand, 20.0)
    );
    assert_eq!(arrowed.lines.len(), 1);
}

#[test]
fn a_new_set_sits_at_its_element_origin_and_yields_its_ops_in_order() {
    let ops = vec![
        Op::Move(1.0, 2.0),
        Op::Line(3.5, -4.0),
        Op::Cubic([0.0, 1.0, 2.0, 3.0, 4.0, 5.0]),
    ];
    let set = OpSet::new(SetKind::Sketch, ops.clone());
    assert_eq!(set.kind, SetKind::Sketch);
    assert_eq!(set.at, (0.0, 0.0));
    assert_eq!(set.ops().len(), 3);
    assert_eq!(set.ops().collect::<Vec<_>>(), ops);
}

#[test]
fn a_set_origin_is_the_element_origin_plus_its_offset_in_f64() {
    let mut set = OpSet::new(SetKind::Stroke, vec![Op::Move(0.0, 0.0)]);
    set.at = (67_108_864.0, -3.0);
    assert_eq!(
        set.origin_in((0.25, 1e9)),
        (67_108_864.25, 1e9 - 3.0),
        "the offset adds exactly in f64"
    );
}

#[test]
fn a_rect_contains_points_on_its_edges_and_corners() {
    let r = Rect::new(10.0, 20.0, 30.0, 40.0);
    for p in [
        (10.0, 20.0),
        (30.0, 40.0),
        (10.0, 30.0),
        (20.0, 40.0),
        (20.0, 30.0),
    ] {
        assert!(r.contains(p), "{p:?} is on or inside the edges");
    }
    let below_x0 = 10.0_f64.next_down();
    let above_y1 = 40.0_f64.next_up();
    for p in [
        (below_x0, 30.0),
        (20.0, above_y1),
        (31.0, 30.0),
        (20.0, 19.0),
    ] {
        assert!(!r.contains(p), "{p:?} is outside");
    }
    let point = Rect::new(5.0, 5.0, 5.0, 5.0);
    assert!(
        point.contains((5.0, 5.0)),
        "a zero-size rect holds its own point"
    );
}

#[test]
fn an_op_keeps_a_far_coordinate_that_f32_cannot_hold() {
    let far = 16_777_214.7_f64;
    assert_ne!(far, f64::from(far as f32), "f32 rounds this coordinate");
    let op = Op::Cubic([far, 0.0, far, 1.0, far, -far]);
    assert!(
        matches!(op, Op::Cubic(c) if c[0] == far && c[5] == -far),
        "the op keeps it exactly: {op:?}"
    );
}

#[test]
fn a_single_precision_op_takes_half_the_bytes() {
    assert_eq!(std::mem::size_of::<Op32>(), 28);
    assert_eq!(std::mem::size_of::<Op>(), 56);
}

fn bits(ops: &[Op]) -> Vec<u64> {
    ops.iter()
        .flat_map(|op| match *op {
            Op::Move(x, y) | Op::Line(x, y) => vec![x, y],
            Op::Cubic(c) => c.to_vec(),
        })
        .map(f64::to_bits)
        .collect()
}

#[test]
fn a_set_of_f32_exact_values_is_stored_single_and_widens_exactly() {
    let ops = vec![
        Op::Move(f64::from(0.1_f32), -3.0),
        Op::Line(f64::from(65_536.25_f32), f64::from(1e-3_f32)),
        Op::Cubic([0.5, -0.0, 7.0, 8.0, f64::from(f32::MAX), f64::INFINITY]),
    ];
    let set = OpSet::new(SetKind::Stroke, ops.clone());
    assert_eq!(set.stored_bytes(), 3 * std::mem::size_of::<Op32>());
    let back: Vec<Op> = set.ops().collect();
    assert_eq!(
        bits(&back),
        bits(&ops),
        "every value widens to its own bits"
    );
}

#[test]
fn one_value_f32_cannot_hold_keeps_the_whole_set_double() {
    let far = 16_777_214.7_f64;
    let ops = vec![Op::Move(0.0, 0.0), Op::Line(far, 5.0), Op::Line(0.1, 0.0)];
    let set = OpSet::new(SetKind::Stroke, ops.clone());
    assert_eq!(set.stored_bytes(), 3 * std::mem::size_of::<Op>());
    assert_eq!(bits(&set.ops().collect::<Vec<_>>()), bits(&ops));
}

#[test]
fn an_f32_subnormal_value_is_stored_single_and_widens_exactly() {
    let tiny = f64::from(f32::from_bits(1));
    let ops = vec![Op::Move(tiny, -tiny), Op::Line(0.0, tiny)];
    let set = OpSet::new(SetKind::Stroke, ops.clone());
    assert_eq!(set.stored_bytes(), 2 * std::mem::size_of::<Op32>());
    assert_eq!(bits(&set.ops().collect::<Vec<_>>()), bits(&ops));
}

#[test]
fn a_value_below_the_smallest_f32_subnormal_keeps_the_set_double() {
    let ops = vec![Op::Move(0.0, 0.0), Op::Line(1e-50, 1.0)];
    let set = OpSet::new(SetKind::Stroke, ops.clone());
    assert_eq!(set.stored_bytes(), 2 * std::mem::size_of::<Op>());
    assert_eq!(bits(&set.ops().collect::<Vec<_>>()), bits(&ops));
}

#[test]
fn a_nan_value_stays_nan_in_single_storage() {
    let set = OpSet::new(SetKind::Stroke, vec![Op::Move(f64::NAN, 1.0)]);
    assert_eq!(set.stored_bytes(), std::mem::size_of::<Op32>());
    assert!(
        matches!(set.ops().next(), Some(Op::Move(x, y)) if x.is_nan() && y == 1.0),
        "{set:?}"
    );
}

#[test]
fn sets_compare_by_their_values() {
    let a = OpSet::new(SetKind::Stroke, vec![Op::Move(1.0, 2.0)]);
    assert_eq!(a, OpSet::new(SetKind::Stroke, vec![Op::Move(1.0, 2.0)]));
    assert_ne!(a, OpSet::new(SetKind::Stroke, vec![Op::Move(1.0, 2.5)]));
    assert_ne!(a, OpSet::new(SetKind::Fill, vec![Op::Move(1.0, 2.0)]));
    let far = 16_777_214.7_f64;
    assert_ne!(
        OpSet::new(SetKind::Stroke, vec![Op::Move(far, 0.0)]),
        OpSet::new(SetKind::Stroke, vec![Op::Move(f64::from(far as f32), 0.0)]),
        "a double set never equals its f32 rounding"
    );
}

#[test]
fn every_build_and_invalidation_draws_a_newer_generation() {
    let mut board = Board::new();
    board.insert(rect("a", 0)).unwrap();
    let first = Scene::build(&board, &STUB);
    let mut scene = Scene::build(&board, &STUB);
    assert!(
        scene.generation() > first.generation(),
        "a rebuild of the same board is new"
    );
    let before = scene.generation();
    board.insert(rect("b", 400)).unwrap();
    scene.invalidate(&board, &STUB, &id("b"));
    assert!(scene.generation() > before, "an invalidation is new");
    let before = scene.generation();
    scene.invalidate_many(&board, &STUB, &std::collections::BTreeSet::new());
    assert!(scene.generation() > before, "even an empty one");
}

/// An element of `kind` at paint key `z`.
fn at_z(i: &str, z: &str, kind: Kind) -> Element {
    Element::new(id(i), Seed::new(3).unwrap(), ZKey::new(z).unwrap(), kind)
}

fn labelled_box(label: &str) -> Kind {
    let mut b = Boxed::new(Point::new(0, 0), Size::new(200, 100));
    b.label = Some(label.to_owned());
    Kind::Rect(b)
}

fn labelled_arrow(label: &str) -> Kind {
    let mut a = Arrow::new(
        ArrowEnd::Free(Point::new(0, 0)),
        ArrowEnd::Free(Point::new(100, 0)),
    );
    a.label = Some(label.to_owned());
    Kind::Arrow(a)
}

fn text_kind(content: &str) -> Kind {
    Kind::Text(Text::new(Point::new(0, 0), content.to_owned()))
}

fn hidden_ids(scene: &Scene) -> Vec<&str> {
    scene.hidden_labels().map(|i| i.as_str()).collect()
}

#[test]
fn hidden_labels_cover_boxes_arrows_and_text_in_paint_order() {
    let mut board = Board::new();
    // Inserted out of paint order, so the result's order comes from z alone.
    board
        .insert(at_z("t", "a3", text_kind("x\u{202E}y")))
        .unwrap();
    board
        .insert(at_z("b", "a1", labelled_box("\u{200B}")))
        .unwrap();
    board
        .insert(at_z("plain", "Z1", labelled_box("plain")))
        .unwrap();
    board
        .insert(at_z("x", "a2", labelled_arrow("go\u{2066}")))
        .unwrap();
    let scene = Scene::build(&board, &STUB);
    assert_eq!(hidden_ids(&scene), ["b", "x", "t"]);
}

#[test]
fn hidden_labels_count_a_character_past_the_display_cut() {
    // The layout keeps 256 chars a line and 16 lines; the flag reads the whole source.
    let long_line = format!("{}\u{202E}", "a".repeat(300));
    let many_lines = format!("{}\u{202E}", "a\n".repeat(20));
    let mut board = Board::new();
    board
        .insert(at_z("long", "a1", text_kind(&long_line)))
        .unwrap();
    board
        .insert(at_z("deep", "a2", labelled_box(&many_lines)))
        .unwrap();
    let scene = Scene::build(&board, &STUB);
    assert_eq!(hidden_ids(&scene), ["long", "deep"]);
}

#[test]
fn hidden_labels_skip_context_kept_selectors_and_crlf() {
    let mut board = Board::new();
    // An emoji presentation selector and a CRLF line end draw no tag on the canvas.
    board
        .insert(at_z("emoji", "a1", text_kind("\u{2764}\u{FE0F}")))
        .unwrap();
    board
        .insert(at_z("crlf", "a2", text_kind("a\r\nb")))
        .unwrap();
    // A selector opening a line, or a lone CR mid-line, is tagged, so it counts.
    board
        .insert(at_z("lone", "a3", text_kind("a\n\u{FE0F}")))
        .unwrap();
    board.insert(at_z("cr", "a4", text_kind("a\rb"))).unwrap();
    let scene = Scene::build(&board, &STUB);
    assert_eq!(hidden_ids(&scene), ["lone", "cr"]);
}

#[test]
fn hidden_labels_follow_invalidate() {
    let mut board = Board::new();
    board
        .insert(at_z("a", "a1", labelled_box("clean")))
        .unwrap();
    board
        .insert(at_z("b", "a2", text_kind("\u{202E}")))
        .unwrap();
    let mut scene = Scene::build(&board, &STUB);
    assert_eq!(hidden_ids(&scene), ["b"]);

    board
        .insert(at_z("a", "a1", labelled_box("\u{202E}")))
        .unwrap();
    scene.invalidate(&board, &STUB, &id("a"));
    assert_eq!(hidden_ids(&scene), ["a", "b"]);

    board.insert(at_z("b", "a2", text_kind("clean"))).unwrap();
    scene.invalidate(&board, &STUB, &id("b"));
    assert_eq!(hidden_ids(&scene), ["a"]);

    board.remove(&id("a"));
    scene.invalidate(&board, &STUB, &id("a"));
    assert!(hidden_ids(&scene).is_empty());
}

fn finding_ids(scene: &Scene) -> Vec<&str> {
    scene.findings().map(|i| i.as_str()).collect()
}

#[test]
fn findings_join_hidden_and_lookalike_labels_once_each_in_paint_order() {
    let mut board = Board::new();
    board
        .insert(at_z("both", "a3", text_kind("p\u{430}y\u{202E}")))
        .unwrap();
    board
        .insert(at_z("mix", "a1", labelled_box("p\u{430}ypal")))
        .unwrap();
    board
        .insert(at_z(
            "plain",
            "a2",
            labelled_box("Hello \u{41F}\u{440}\u{438}"),
        ))
        .unwrap();
    board
        .insert(at_z("tag", "a4", labelled_arrow("go\u{2066}")))
        .unwrap();
    // A mix past the display cut still counts: the whole source is read.
    let deep = format!("{}p\u{430}y", "a\n".repeat(20));
    board.insert(at_z("deep", "a5", text_kind(&deep))).unwrap();
    let mut scene = Scene::build(&board, &STUB);
    let lookalike: Vec<&str> = scene.lookalike_labels().map(|i| i.as_str()).collect();
    assert_eq!(lookalike, ["mix", "both", "deep"]);
    assert_eq!(hidden_ids(&scene), ["both", "tag"]);
    assert_eq!(finding_ids(&scene), ["mix", "both", "tag", "deep"]);

    board
        .insert(at_z("mix", "a1", labelled_box("paypal")))
        .unwrap();
    scene.invalidate(&board, &STUB, &id("mix"));
    board
        .insert(at_z("plain", "a2", labelled_box("\u{3BF}k")))
        .unwrap();
    scene.invalidate(&board, &STUB, &id("plain"));
    assert_eq!(finding_ids(&scene), ["plain", "both", "tag", "deep"]);
}

#[test]
fn every_flagged_label_shows_a_tag_even_past_the_cut() {
    const ENGLAND: &str = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
    let sources = [
        format!("{}\u{202E}", "a".repeat(300)),
        format!("{}\u{202E}", "a\n".repeat(20)),
        format!("{}b\nc\u{200B}", "a\n".repeat(15)),
        format!("{}{ENGLAND}\u{202E}", "a".repeat(250)),
        format!("{}\u{1F3F4}\u{E0067}\u{202E}", "a".repeat(255)),
        "x\u{202E}y".to_owned(),
    ];
    let mut board = Board::new();
    for (n, s) in sources.iter().enumerate() {
        let z = format!("a{}", n + 1);
        board
            .insert(at_z(&format!("t{n}"), &z, text_kind(s)))
            .unwrap();
        board
            .insert(at_z(&format!("b{n}"), &format!("{z}V"), labelled_box(s)))
            .unwrap();
    }
    let scene = Scene::build(&board, &STUB);
    let rows = rows(&scene);
    let flagged = hidden_ids(&scene);
    assert!(flagged.len() >= 10, "{flagged:?}");
    for i in flagged {
        let row = rows.iter().find(|r| r.0 == i).unwrap();
        let label = row.4.label.as_ref().unwrap();
        assert!(
            label.lines.iter().any(|l| !l.hidden.is_empty()),
            "{i} is flagged but shows no tag"
        );
    }
}

#[test]
fn a_cut_label_counts_its_mark_and_tail_tag_as_glyphs() {
    let mut board = Board::new();
    let source = format!("{}\u{202E}", "a".repeat(300));
    board.insert(at_z("t", "a1", text_kind(&source))).unwrap();
    let rows = rows(&Scene::build(&board, &STUB));
    let label = rows.first().and_then(|r| r.4.label.as_ref()).unwrap();
    // 256 kept chars, the ellipsis and the eight chars of `<U+202E>`.
    assert_eq!(label.glyphs(), 256 + 1 + 8);
}

#[test]
fn ops_from_reads_the_ops_from_an_index_in_either_storage() {
    let ops = |x: f64| vec![Op::Move(x, 0.0), Op::Line(1.0, 2.0), Op::Line(3.0, 4.0)];
    // 0.1 does not survive f32, so the second set is stored in f64.
    let (single, double) = (
        OpSet::new(SetKind::Stroke, ops(0.0)),
        OpSet::new(SetKind::Stroke, ops(0.1)),
    );
    for set in [&single, &double] {
        for start in 0..=4 {
            let want: Vec<Op> = set.ops().skip(start).collect();
            assert_eq!(set.ops_from(start).len(), want.len(), "from {start}");
            assert_eq!(
                set.ops_from(start).collect::<Vec<_>>(),
                want,
                "from {start}"
            );
        }
    }
}

#[test]
fn full_rebuilds_only_what_an_outline_scene_left_out() {
    let mut board = Board::new();
    for (i, x, style) in [
        ("lines", 0, Some(FillStyle::CrossHatch)),
        ("plain", 400, None),
        ("solid", 800, Some(FillStyle::Solid)),
    ] {
        let mut body = Boxed::new(Point::new(x, 0), Size::new(200, 100));
        body.label = Some(i.to_owned());
        if let Some(style) = style {
            body.fill = Fill::Colour {
                colour: Colour::rgb(0, 0, 0),
                style,
            };
        }
        board.insert(at_z(i, "a1", Kind::Rect(body))).unwrap();
    }
    board.insert(arrow("lines", "plain")).unwrap();
    board.insert(at_z("t", "a3", text_kind("words"))).unwrap();
    let all = Rect::new(-1e12, -1e12, 1e12, 1e12);
    for (scene, rebuilt) in [
        (Scene::outline(&board, &STUB), vec!["lines"]),
        (Scene::build(&board, &STUB), vec![]),
    ] {
        let mut owned = Vec::new();
        for v in scene.visible(all) {
            let full = scene.full(&v, &board, &STUB);
            let draft = Scene::draft(board.get(v.id).unwrap(), &board, &STUB);
            assert_eq!(*full, draft.geometry, "{}", v.id);
            assert_eq!(
                (v.bounds, v.origin),
                (draft.bounds, draft.origin),
                "{}",
                v.id
            );
            if matches!(full, Cow::Owned(_)) {
                owned.push(v.id.as_str());
            }
        }
        assert_eq!(owned, rebuilt);
    }
}
