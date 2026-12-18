//! Culling to canvas items and the accessibility leaf each item publishes.

use std::path::Path;

use gpui_kit::accesskit::{self, Role};
use placemat_app::viewer::frame::{
    canvas_info, cull_moved, handle_leaves, leaf_bounds, leaf_description, leaf_id, leaf_name,
    leaf_role, leaves,
};
use placemat_app::viewer::handles;
use placemat_core::board::{
    Board, ElementId, TEXT_LINE_CHARS_MAX, TEXT_LINES_MAX, load, read_file,
};
use placemat_core::edit::Selection;
use placemat_core::scene::{Camera, Detail, FixedAdvance, Rect, Scene, Visible};

fn canonical(name: &str) -> Board {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../placemat-core/tests/fixtures/boards/canonical")
        .join(name);
    read_file(&path).unwrap().board
}

/// The plain cull: nothing dragged, so every element sits where the board puts it.
fn unmoved(
    scene: &Scene,
    camera: Camera,
    viewport: (f64, f64),
) -> impl Iterator<Item = (Visible<'_>, placemat_app::viewer::frame::Item<'_>)> {
    cull_moved(scene, camera, viewport, (0.0, 0.0), |_| false)
}

fn el<'a>(b: &'a Board, id: &str) -> &'a placemat_core::board::Element {
    b.get(&ElementId::new(id).unwrap()).unwrap()
}

#[test]
fn cull_maps_visible_bounds_through_the_camera_in_paint_order() {
    let board = canonical("rect.board");
    let scene = Scene::build(&board, &FixedAdvance::new(0.5, 1.25));
    let camera = Camera::new((50.0, 100.0), 2.0);
    let items: Vec<_> = unmoved(&scene, camera, (2000.0, 1000.0))
        .map(|(_, i)| i)
        .collect();
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["3kTq8wZp", "7hWc4nRd"]);
    let world = scene
        .visible(Rect::new(-1e9, -1e9, 1e9, 1e9))
        .next()
        .unwrap()
        .bounds;
    let s = items[0].screen;
    assert_eq!(
        (s.x0, s.y0),
        ((world.x0 - 50.0) * 2.0, (world.y0 - 100.0) * 2.0)
    );
    assert_eq!(
        (s.x1, s.y1),
        ((world.x1 - 50.0) * 2.0, (world.y1 - 100.0) * 2.0)
    );
    assert_eq!(items[0].detail, Detail::Full);
    assert!(items[0].rank < items[1].rank);
}

#[test]
fn cull_moved_places_a_dragged_item_at_its_shifted_screen_box() {
    let board = canonical("rect.board");
    let scene = Scene::build(&board, &FixedAdvance::new(0.5, 1.25));
    let camera = Camera::new((0.0, 0.0), 2.0);
    let plain: Vec<_> = unmoved(&scene, camera, (4000.0, 4000.0))
        .map(|(_, i)| i)
        .collect();
    let first = plain[0].id.clone();
    let moved: Vec<_> = cull_moved(&scene, camera, (4000.0, 4000.0), (10.0, -5.0), |id| {
        *id == first
    })
    .map(|(_, i)| i)
    .collect();
    assert_eq!(moved.len(), plain.len());
    let (a, b) = (plain[0].screen, moved[0].screen);
    assert_eq!(
        (b.x0, b.y0, b.x1, b.y1),
        (a.x0 + 20.0, a.y0 - 10.0, a.x1 + 20.0, a.y1 - 10.0)
    );
    assert_eq!(moved[1].screen, plain[1].screen);
}

#[test]
fn cull_drops_what_the_viewport_misses_and_simplifies_small_shapes() {
    let board = canonical("rect.board");
    let scene = Scene::build(&board, &FixedAdvance::new(0.5, 1.25));
    let left: Vec<_> = unmoved(&scene, Camera::new((0.0, 0.0), 1.0), (400.0, 400.0))
        .map(|(_, i)| i)
        .collect();
    assert_eq!(
        left.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
        ["3kTq8wZp"]
    );
    let far: Vec<_> = unmoved(&scene, Camera::new((0.0, 0.0), 0.1), (400.0, 400.0))
        .map(|(_, i)| i)
        .collect();
    assert_eq!(far.len(), 2);
    assert!(
        far.iter().all(|i| i.detail == Detail::Simple),
        "200 units at 0.1 is 20 px"
    );
}

#[test]
fn leaves_take_the_role_for_their_kind() {
    let arrows = canonical("arrow.board");
    assert_eq!(leaf_role(&el(&arrows, "3kTq8wZp").kind), Role::Group);
    assert_eq!(leaf_role(&el(&arrows, "9rLm2xQe").kind), Role::Image);
    assert_eq!(
        leaf_role(&el(&canonical("ellipse.board"), "b2Dy6sKu").kind),
        Role::Group
    );
    assert_eq!(
        leaf_role(&el(&canonical("diamond.board"), "d1Mn5pQr").kind),
        Role::Group
    );
    assert_eq!(
        leaf_role(&el(&canonical("text.board"), "q1Nf3jTb").kind),
        Role::Label
    );
    assert_eq!(
        leaf_role(&el(&canonical("line.board"), "e5Gp0vXa").kind),
        Role::Image
    );
    assert_eq!(
        leaf_role(&el(&canonical("freedraw.board"), "f7Hj2kLm").kind),
        Role::Image
    );
}

#[test]
fn leaves_are_named_by_label_or_content_else_by_kind_and_id() {
    let arrows = canonical("arrow.board");
    assert_eq!(leaf_name(el(&arrows, "3kTq8wZp")), "Web client");
    assert_eq!(leaf_name(el(&arrows, "7hWc4nRd")), "Rect 7hWc4nRd");
    assert_eq!(leaf_name(el(&arrows, "9rLm2xQe")), "HTTPS");
    assert_eq!(leaf_name(el(&arrows, "aFree001")), "Arrow aFree001");
    assert_eq!(
        leaf_name(el(&canonical("diamond.board"), "d1Mn5pQr")),
        "Diamond d1Mn5pQr",
        "an empty label is none"
    );
    assert_eq!(
        leaf_name(el(&canonical("text.board"), "q1Nf3jTb")),
        "Sketch of the v1 request path.…",
        "a later line is marked"
    );
    assert_eq!(
        leaf_name(el(&canonical("freedraw.board"), "f7Hj2kLm")),
        "Freedraw f7Hj2kLm"
    );
    assert_eq!(
        leaf_id(&ElementId::new("q1Nf3jTb").unwrap()),
        "shape-q1Nf3jTb"
    );
}

/// The leaf name of the canonical rect relabelled `label`.
fn named(label: &str) -> String {
    let mut board = canonical("rect.board");
    let id = ElementId::new("3kTq8wZp").unwrap();
    board.set_label(&id, Some(label.to_owned())).unwrap();
    leaf_name(board.get(&id).unwrap())
}

#[test]
fn a_long_label_names_its_leaf_by_its_first_256_chars_and_marks_the_cut() {
    assert_eq!(named(&"é".repeat(300)), format!("{}…", "é".repeat(256)));
}

#[test]
fn a_label_of_exactly_256_chars_is_not_marked() {
    assert_eq!(named(&"é".repeat(256)), "é".repeat(256));
}

#[test]
fn a_trailing_empty_line_is_not_a_dropped_line() {
    assert_eq!(named("a\n"), "a");
}

#[test]
fn a_hidden_code_point_on_a_dropped_line_is_tagged_after_the_mark() {
    assert_eq!(named("a\n\u{202E}"), "a…<U+202E>");
}

#[test]
fn the_cut_tail_is_tagged_before_a_later_line() {
    let label = format!("{}\u{200B}\n\u{202E}", "a".repeat(300));
    assert_eq!(named(&label), format!("{}…<U+200B>", "a".repeat(256)));
}

#[test]
fn an_empty_first_line_over_later_text_names_the_kind_and_marks_it() {
    assert_eq!(named("\nlater"), "Rect 3kTq8wZp…");
    assert_eq!(named("\n\u{202E}"), "Rect 3kTq8wZp…<U+202E>");
}

#[test]
fn a_label_mixing_lookalike_scripts_names_them_after_the_text() {
    assert_eq!(
        named("p\u{430}ypal.com login"),
        "p\u{430}ypal.com login (mixes Latin and Cyrillic in \"p\u{430}ypal\")"
    );
    assert_eq!(
        named("\u{3BF}k p\u{430}y"),
        "\u{3BF}k p\u{430}y (mixes Greek, Latin and Cyrillic in \"\u{3BF}k\")"
    );
    assert_eq!(
        named("Hello \u{41F}\u{440}\u{438}"),
        "Hello \u{41F}\u{440}\u{438}"
    );
}

#[test]
fn the_scripts_follow_the_cut_mark_and_its_tag() {
    // The mixed word sits on a dropped line, so the scripts still name the whole label.
    assert_eq!(
        named("a\n\u{202E}p\u{430}y"),
        "a…<U+202E> (mixes Latin and Cyrillic in \"p\u{430}y\")"
    );
}

#[test]
fn the_quoted_word_is_capped_at_32_source_chars_and_shows_its_tags() {
    let long = format!("p{}", "\u{430}".repeat(40));
    assert_eq!(
        named(&long),
        format!(
            "{long} (mixes Latin and Cyrillic in \"p{}\")",
            "\u{430}".repeat(31)
        )
    );
    let stray = "p\u{FE0F}\u{FE0F}\u{430}y";
    let shown = "p\u{FE0F}<U+FE0F>\u{430}y";
    assert_eq!(
        named(stray),
        format!("{shown} (mixes Latin and Cyrillic in \"{shown}\")")
    );
}

/// The leaf description of the canonical rect relabelled `label`.
fn described(label: &str) -> Option<String> {
    let mut board = canonical("rect.board");
    let id = ElementId::new("3kTq8wZp").unwrap();
    board.set_label(&id, Some(label.to_owned())).unwrap();
    leaf_description(board.get(&id).unwrap())
}

#[test]
fn a_label_the_name_shows_whole_has_no_description() {
    assert_eq!(described("Web client"), None);
    assert_eq!(described(&"é".repeat(256)), None);
    assert_eq!(described("a\n"), None);
}

#[test]
fn a_two_line_label_is_described_by_both_lines() {
    assert_eq!(described("first\nsecond").as_deref(), Some("first\nsecond"));
}

#[test]
fn a_line_past_the_name_cap_is_described_whole_and_unmarked() {
    assert_eq!(described(&"é".repeat(300)), Some("é".repeat(300)));
}

#[test]
fn a_crlf_label_is_described_without_a_carriage_return_tag() {
    assert_eq!(described("a\r\nb").as_deref(), Some("a\nb"));
}

#[test]
fn a_hidden_code_point_on_a_later_line_is_described_as_its_tag() {
    assert_eq!(
        described("a\nb\nc\u{202E}d").as_deref(),
        Some("a\nb\nc<U+202E>d")
    );
}

#[test]
fn a_description_is_cut_at_the_board_text_cap_with_newlines_counted() {
    let cap = TEXT_LINES_MAX * TEXT_LINE_CHARS_MAX;
    assert_eq!(cap, 4096);
    let full = format!("{}\n{}", "a".repeat(2000), "a".repeat(cap - 2001));
    assert_eq!(full.chars().count(), cap);
    assert_eq!(
        described(&full).as_deref(),
        Some(full.as_str()),
        "at the cap"
    );
    let over = format!("{full}\u{202E}");
    assert_eq!(
        described(&over),
        Some(format!("{full}…<U+202E>")),
        "the dropped tail's hidden code point follows the mark"
    );
}

#[test]
fn a_newline_is_one_char_of_the_cap() {
    let cap = TEXT_LINES_MAX * TEXT_LINE_CHARS_MAX;
    let label = format!("{}\nb", "a".repeat(cap - 1));
    assert_eq!(
        described(&label),
        Some(format!("{}\n…", "a".repeat(cap - 1)))
    );
}

#[test]
fn a_cap_spent_at_a_newline_marks_the_later_lines_and_tags_their_hidden_code_point() {
    let cap = TEXT_LINES_MAX * TEXT_LINE_CHARS_MAX;
    let full = "a".repeat(cap);
    assert_eq!(
        described(&format!("{full}\nx\u{202E}")),
        Some(format!("{full}…<U+202E>"))
    );
    assert_eq!(
        described(&format!("{full}\n\ny")),
        Some(format!("{full}…")),
        "text past an empty line is still dropped text"
    );
}

#[test]
fn a_cap_spent_at_a_trailing_newline_is_not_marked() {
    let full = "a".repeat(TEXT_LINES_MAX * TEXT_LINE_CHARS_MAX);
    assert_eq!(described(&format!("{full}\n")), Some(full.clone()));
    assert_eq!(described(&format!("{full}\n\n")), Some(full));
}

#[test]
fn a_line_one_past_the_name_cap_is_described() {
    assert_eq!(described(&"é".repeat(257)), Some("é".repeat(257)));
}

#[test]
fn a_cut_description_leaves_the_lookalike_note_to_the_name() {
    let label = "p\u{430}ypal ".repeat(700);
    let got = described(&label).unwrap();
    assert!(got.ends_with('…'), "cut: {}", got.chars().count());
    assert!(!got.contains("(mixes"));
    assert!(named(&label).contains("(mixes Latin and Cyrillic in \"p\u{430}ypal\")"));
}

#[test]
fn an_empty_first_line_is_kept_in_the_description() {
    assert_eq!(described("\nlater").as_deref(), Some("\nlater"));
    assert_eq!(named("\nlater"), "Rect 3kTq8wZp…");
}

/// Three overlapping rects whose paint order (z) is the reverse of their top-to-bottom order.
const STACKED: &str = r##"placemat-board version=1

rect "low" {
    at 0 100
    seed 1
    size 200 100
    fill none
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a1"
}

rect "high" {
    at 50 0
    seed 2
    size 200 100
    fill none
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    label "Top"
    z "a2"
}

rect "mid" {
    at 25 50
    seed 3
    size 200 100
    fill none
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a3"
}
"##;

#[test]
fn leaves_come_in_paint_order_not_screen_order() {
    let board = load(STACKED.as_bytes()).unwrap().board;
    let scene = Scene::build(&board, &FixedAdvance::new(0.5, 1.25));
    let items: Vec<_> = unmoved(&scene, Camera::new((0.0, 0.0), 1.0), (800.0, 600.0))
        .map(|(_, i)| i)
        .collect();
    let canvas = Rect::new(10.0, 20.0, 810.0, 620.0);
    let found = leaves(&items, &board, &Selection::default(), canvas, 2.0);
    let authors: Vec<&str> = found.iter().map(|l| l.author.as_str()).collect();
    assert_eq!(
        authors,
        ["shape-low", "shape-high", "shape-mid"],
        "z order, not top order"
    );
    assert_eq!(found[1].name, "Top");
    assert_eq!(found[0].name, "Rect low");
    assert!(found.iter().all(|l| l.role == Role::Group));
    let low = items[0].screen;
    assert_eq!(Some(found[0].bounds), leaf_bounds(low, canvas, 2.0));
}

#[test]
fn a_shape_leaf_carries_its_description_and_a_handle_leaf_none() {
    let mut board = load(STACKED.as_bytes()).unwrap().board;
    let high = ElementId::new("high").unwrap();
    board
        .set_label(&high, Some("Top\nmore".to_owned()))
        .unwrap();
    let advance = FixedAdvance::new(0.5, 1.25);
    let scene = Scene::build(&board, &advance);
    let camera = Camera::new((0.0, 0.0), 1.0);
    let items: Vec<_> = unmoved(&scene, camera, (800.0, 600.0))
        .map(|(_, i)| i)
        .collect();
    let canvas = Rect::new(0.0, 0.0, 800.0, 600.0);
    let found = leaves(&items, &board, &Selection::default(), canvas, 1.0);
    assert_eq!(found[1].author, "shape-high");
    assert_eq!(found[1].description.as_deref(), Some("Top\nmore"));
    assert_eq!(found[0].description, None, "an unlabelled rect");
    let e = board.get(&high).unwrap();
    let focus = handles::focus(e, &board, &advance, None, (0.0, 0.0), camera);
    let grips = handle_leaves(&focus, canvas, 1.0);
    assert!(!grips.is_empty());
    assert!(grips.iter().all(|l| l.description.is_none()));
}

#[test]
fn a_selected_shape_publishes_selected_and_the_rest_do_not() {
    let board = load(STACKED.as_bytes()).unwrap().board;
    let scene = Scene::build(&board, &FixedAdvance::new(0.5, 1.25));
    let items: Vec<_> = unmoved(&scene, Camera::new((0.0, 0.0), 1.0), (800.0, 600.0))
        .map(|(_, i)| i)
        .collect();
    let canvas = Rect::new(0.0, 0.0, 800.0, 600.0);
    let chosen: Selection = [ElementId::new("mid").unwrap()].into_iter().collect();
    let found = leaves(&items, &board, &chosen, canvas, 1.0);
    let flags: Vec<(&str, bool)> = found
        .iter()
        .map(|l| (l.author.as_str(), l.selected))
        .collect();
    assert_eq!(
        flags,
        [
            ("shape-low", false),
            ("shape-high", false),
            ("shape-mid", true)
        ]
    );
    let none = leaves(&items, &board, &Selection::default(), canvas, 1.0);
    assert!(none.iter().all(|l| !l.selected));
}

#[test]
fn leaves_skip_items_wholly_off_the_canvas() {
    let board = load(STACKED.as_bytes()).unwrap().board;
    let scene = Scene::build(&board, &FixedAdvance::new(0.5, 1.25));
    let items: Vec<_> = unmoved(&scene, Camera::new((0.0, 0.0), 1.0), (800.0, 600.0))
        .map(|(_, i)| i)
        .collect();
    let narrow = Rect::new(0.0, 0.0, 800.0, 40.0);
    let found = leaves(&items, &board, &Selection::default(), narrow, 1.0);
    assert_eq!(
        found.iter().map(|l| l.author.as_str()).collect::<Vec<_>>(),
        ["shape-high"]
    );
}

#[test]
fn leaf_bounds_move_onto_the_window_clip_to_the_canvas_and_scale() {
    let canvas = Rect::new(100.0, 40.0, 500.0, 340.0);
    let inside = leaf_bounds(Rect::new(10.0, 10.0, 50.0, 30.0), canvas, 2.0).unwrap();
    assert_eq!(
        (inside.x0, inside.y0, inside.x1, inside.y1),
        (220.0, 100.0, 300.0, 140.0)
    );
    let edge = leaf_bounds(Rect::new(-20.0, -20.0, 10.0, 10.0), canvas, 2.0).unwrap();
    assert_eq!(
        edge,
        accesskit::Rect {
            x0: 200.0,
            y0: 80.0,
            x1: 220.0,
            y1: 100.0
        }
    );
    assert_eq!(
        leaf_bounds(Rect::new(-50.0, 0.0, -10.0, 10.0), canvas, 1.0),
        None
    );
}

#[test]
fn a_zero_width_shape_on_the_canvas_gets_a_one_pixel_wide_leaf() {
    let canvas = Rect::new(100.0, 40.0, 500.0, 340.0);
    let line = leaf_bounds(Rect::new(10.0, 10.0, 10.0, 50.0), canvas, 2.0).unwrap();
    assert_eq!(
        (line.x0, line.y0, line.x1, line.y1),
        (219.0, 100.0, 221.0, 180.0)
    );
}

#[test]
fn a_zero_width_shape_off_the_canvas_gets_no_leaf() {
    let canvas = Rect::new(100.0, 40.0, 500.0, 340.0);
    assert_eq!(
        leaf_bounds(Rect::new(-50.0, 10.0, -50.0, 50.0), canvas, 1.0),
        None
    );
}

#[test]
fn a_zero_width_shape_on_the_canvas_edge_gets_a_half_pixel_leaf() {
    // Only the inside half of its 1 px stroke is on the canvas, so only that half is a leaf.
    let canvas = Rect::new(100.0, 40.0, 500.0, 340.0);
    let edge = leaf_bounds(Rect::new(0.0, 10.0, 0.0, 50.0), canvas, 2.0).unwrap();
    assert_eq!(
        (edge.x0, edge.y0, edge.x1, edge.y1),
        (200.0, 100.0, 201.0, 180.0)
    );
}

#[test]
fn a_zero_area_point_on_the_canvas_gets_a_one_pixel_leaf() {
    let canvas = Rect::new(100.0, 40.0, 500.0, 340.0);
    let point = leaf_bounds(Rect::new(10.0, 10.0, 10.0, 10.0), canvas, 1.0).unwrap();
    assert_eq!(
        (point.x0, point.y0, point.x1, point.y1),
        (109.5, 49.5, 110.5, 50.5)
    );
}

/// A smooth hairline: no stroke width or roughness to give it any height.
const FLAT: &str = r##"placemat-board version=1

line "flat" {
    at 100 100
    seed 1
    points 0 0 200 0
    stroke "#1e1e1e" width=0 roughness=0 dash=solid
    z "a1"
}
"##;

#[test]
fn a_flat_hairline_still_publishes_its_leaf() {
    let board = load(FLAT.as_bytes()).unwrap().board;
    let scene = Scene::build(&board, &FixedAdvance::new(0.5, 1.25));
    let items: Vec<_> = unmoved(&scene, Camera::new((0.0, 0.0), 1.0), (800.0, 600.0))
        .map(|(_, i)| i)
        .collect();
    assert_eq!(items.len(), 1);
    let found = leaves(
        &items,
        &board,
        &Selection::default(),
        Rect::new(0.0, 0.0, 800.0, 600.0),
        1.0,
    );
    assert_eq!(
        found.iter().map(|l| l.author.as_str()).collect::<Vec<_>>(),
        ["shape-flat"]
    );
    let b = found[0].bounds;
    assert_eq!((b.y1 - b.y0), 1.0, "{b:?}");
}

#[test]
fn the_canvas_node_is_named_board_canvas_for_session_trees() {
    let mut node = accesskit::Node::new(Role::Canvas);
    canvas_info(&mut node);
    assert_eq!(node.author_id(), Some("board-canvas"));
    assert_eq!(node.label(), Some("Board"));
}

#[test]
fn a_leaf_name_shows_hidden_characters_as_tags() {
    let mut board = canonical("rect.board");
    let id = ElementId::new("3kTq8wZp").unwrap();
    let mut name = |label: &str| {
        board.set_label(&id, Some(label.to_owned())).unwrap();
        leaf_name(board.get(&id).unwrap())
    };
    assert_eq!(name("report\u{202E}txt.exe"), "report<U+202E>txt.exe");
    assert_eq!(name("a\tb\r\nsecond"), "a b…");
    assert_eq!(name("a\rb"), "a<U+000D>b");
    assert_eq!(name("\u{645}\u{631}\u{200F}"), "\u{645}\u{631}\u{200F}");
    assert_eq!(
        name("\u{202E}".repeat(300).as_str()),
        format!("{}…<U+202E>", "<U+202E>".repeat(256)),
        "cap the source, then expand"
    );
}
