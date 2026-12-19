use std::collections::BTreeSet;

use resvg::tiny_skia::Pixmap;

use super::png;
use super::svg::{self, num, sig8};
use super::{ExportError, Options, PNG_NODES_MAX, PNG_SVG_BYTES_MAX, Stats, render_png, write_svg};
use crate::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Path, Point, Seed, Size, Text,
    ZKey,
};

#[test]
fn numbers_round_to_hundredths_and_trim() {
    for (v, s) in [
        (0.0, "0"),
        (-0.0, "0"),
        (-0.004, "0"),
        (2.0, "2"),
        (0.1, "0.1"),
        (12.5, "12.5"),
        (-3.25, "-3.25"),
        (-1234.567, "-1234.57"),
        (10_000_000.01, "10000000.01"),
    ] {
        assert_eq!(num(v), s, "{v}");
    }
}

fn one_box() -> Board {
    let mut b = Board::new();
    let e = Element::new(
        ElementId::new("a").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(200, 100))),
    );
    b.insert(e).unwrap();
    b
}

#[test]
fn a_write_past_the_cap_is_too_large() {
    let mut out = Vec::new();
    let r = write_svg(&one_box(), &Options::default(), &mut out, 100, usize::MAX);
    let s = crate::scene::Scene::build(&one_box(), &crate::font::BundledMeasure)
        .bounds()
        .unwrap();
    let (w, h) = (
        (s.width() + 32.0).ceil() as u32,
        (s.height() + 32.0).ceil() as u32,
    );
    assert!(
        matches!(r, Err(ExportError::TooLarge { width, height }) if (width, height) == (w, h)),
        "{r:?}"
    );
    assert!(
        write_svg(
            &one_box(),
            &Options::default(),
            &mut Vec::new(),
            1 << 20,
            usize::MAX
        )
        .is_ok()
    );
}

/// Nodes usvg builds from our output, counted from the text: one per start tag, one more per `<use>`, one for the root.
fn tag_nodes(svg: &str) -> usize {
    let starts = svg
        .match_indices('<')
        .filter(|(i, _)| !matches!(svg.as_bytes().get(i + 1), Some(b'/' | b'?' | b'!')))
        .count();
    starts + svg.matches("<use ").count() + 1
}

#[test]
fn the_node_count_never_undercounts_and_the_node_cap_is_too_large() {
    let mut out = Vec::new();
    let stats = write_svg(
        &one_box(),
        &Options::default(),
        &mut out,
        1 << 20,
        usize::MAX,
    )
    .unwrap();
    assert!(
        stats.nodes >= tag_nodes(std::str::from_utf8(&out).unwrap()),
        "{} nodes counted",
        stats.nodes
    );
    let r = write_svg(
        &one_box(),
        &Options::default(),
        &mut Vec::new(),
        1 << 20,
        stats.nodes - 1,
    );
    assert!(matches!(r, Err(ExportError::TooLarge { .. })), "{r:?}");
    assert!(
        write_svg(
            &one_box(),
            &Options::default(),
            &mut Vec::new(),
            1 << 20,
            stats.nodes
        )
        .is_ok()
    );
}

struct Broken;
impl std::io::Write for Broken {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("disk gone"))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_failing_writer_is_an_io_error() {
    let r = write_svg(
        &one_box(),
        &Options::default(),
        &mut Broken,
        1 << 20,
        usize::MAX,
    );
    assert!(matches!(r, Err(ExportError::Io(_))), "{r:?}");
}

#[test]
fn scales_keep_eight_significant_digits() {
    for (v, s) in [
        (0.01953125, "0.01953125"),
        (0.1, "0.1"),
        (0.002, "0.002"),
        (1.0 / 2048.0 * 20.0, "0.009765625"),
        (1.0 / 3.0, "0.33333333"),
    ] {
        assert_eq!(sig8(v), s, "{v}");
    }
}

#[test]
fn glyphs_bands_and_boxes_count_their_nodes() {
    let mut b = Board::new();
    let t = crate::board::Text::new(Point::new(0, 0), "a b\u{200b}\u{6f22}".into());
    b.insert(Element::new(
        ElementId::new("t").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Text(t),
    ))
    .unwrap();
    let mut out = Vec::new();
    let stats = write_svg(&b, &Options::default(), &mut out, 1 << 20, usize::MAX).unwrap();
    let svg = std::str::from_utf8(&out).unwrap();
    assert!(
        svg.contains("<use ") && svg.contains(r##"fill="#f7f7f9""##) && stats.missing_glyphs == 1,
        "{svg}"
    );
    assert!(
        stats.nodes >= tag_nodes(svg),
        "{} counted, {} in the text",
        stats.nodes,
        tag_nodes(svg)
    );
    let r = write_svg(
        &b,
        &Options::default(),
        &mut Vec::new(),
        1 << 20,
        stats.nodes - 1,
    );
    assert!(matches!(r, Err(ExportError::TooLarge { .. })), "{r:?}");
}

#[test]
fn a_png_past_its_svg_cap_is_too_large_in_pixels() {
    let r = render_png(&one_box(), 2, &Options::default(), 100, 1 << 20);
    let s = crate::scene::Scene::build(&one_box(), &crate::font::BundledMeasure)
        .bounds()
        .unwrap();
    // The viewBox side as written, times the scale, rounded up.
    let px = |side: f64| (num(side + 32.0).parse::<f64>().unwrap() * 2.0).ceil() as u32;
    let (w, h) = (px(s.width()), px(s.height()));
    assert!(
        matches!(r, Err(ExportError::TooLarge { width, height }) if (width, height) == (w, h)),
        "{r:?}"
    );
}

#[test]
fn a_png_past_its_node_cap_is_too_large() {
    let mut b = one_box();
    let mut t = crate::board::Text::new(Point::new(0, 200), "abcdef".into());
    t.font.size = 200;
    b.insert(Element::new(
        ElementId::new("t").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a2").unwrap(),
        Kind::Text(t),
    ))
    .unwrap();
    let nodes = crate::export::svg(&b, &Options::default(), &mut Vec::new())
        .unwrap()
        .nodes;
    let r = render_png(&b, 1, &Options::default(), 1 << 20, nodes - 1);
    assert!(matches!(r, Err(ExportError::TooLarge { .. })), "{r:?}");
    assert!(render_png(&b, 1, &Options::default(), 1 << 20, nodes).is_ok());
}

#[test]
fn a_scale_outside_one_to_two_is_clamped() {
    let at = |s| {
        render_png(&one_box(), s, &Options::default(), 1 << 20, 1 << 20)
            .unwrap()
            .len()
    };
    assert_eq!(at(0), at(1));
    assert_eq!(at(9), at(2));
}

/// Whether any node under `group` is an image.
fn has_image(group: &resvg::usvg::Group) -> bool {
    group.children().iter().any(|n| match n {
        resvg::usvg::Node::Image(_) => true,
        resvg::usvg::Node::Group(g) => has_image(g),
        resvg::usvg::Node::Path(_) | resvg::usvg::Node::Text(_) => false,
    })
}

#[test]
fn the_rasteriser_loads_no_image_from_a_data_url_or_a_file() {
    use base64::Engine as _;
    let mut red = resvg::tiny_skia::Pixmap::new(4, 4).unwrap();
    red.fill(resvg::tiny_skia::Color::from_rgba8(255, 0, 0, 255));
    let png = red.encode_png().unwrap();
    let dir = tempfile::TempDir::new().unwrap();
    let file = dir.path().join("red.png");
    std::fs::write(&file, &png).unwrap();
    let data = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png)
    );
    for href in [data, file.display().to_string()] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><image href="{href}" width="4" height="4"/></svg>"#
        );
        // The same SVG under usvg's own defaults does load it, so the check can see an image.
        let loose =
            resvg::usvg::Tree::from_data(svg.as_bytes(), &resvg::usvg::Options::default()).unwrap();
        assert!(has_image(loose.root()), "{href}");
        let tree = super::png::tree(svg.as_bytes()).unwrap();
        assert!(!has_image(tree.root()), "{href} was loaded");
    }
}

/// The SVG of a freedraw thin enough at zoom 1 to paint its spine, with its ink set and its
/// spine moved to the given origins; only the `<path>` lines.
fn thin_ink_paths(set_at: (f64, f64), spine_at: (f64, f64)) -> Vec<String> {
    let id = ElementId::new("ink").unwrap();
    let mut e = Element::new(
        id.clone(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Freedraw(Path::new(
            Point::new(0, 0),
            vec![Point::new(0, 0), Point::new(1000, 500)],
        )),
    );
    e.stroke.width = 2;
    let mut board = Board::new();
    board.insert(e).unwrap();
    let options = Options::default();
    let mut framed = svg::frame(&board, &options).unwrap();
    let g = framed.scene_mut().geometry_mut(&id).unwrap();
    assert!(g.spine.is_some() && g.rough.len() == 1, "{g:?}");
    g.rough[0].at = set_at;
    g.spine.as_mut().unwrap().at = spine_at;
    let mut out = Vec::new();
    svg::write_framed(&framed, &board, &options, &mut out, 1 << 20, usize::MAX).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("<path"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn thin_ink_translates_its_path_by_the_spine_origin() {
    let moved = thin_ink_paths((0.0, 0.0), (12.5, -4.0));
    assert!(
        matches!(moved.as_slice(), [p] if p.contains(r#" transform="translate(12.5 -4)""#)),
        "{moved:?}"
    );
    // The ink set's own origin does not apply when its spine paints.
    let home = thin_ink_paths((30.0, 40.0), (0.0, 0.0));
    assert!(
        matches!(home.as_slice(), [p] if !p.contains("transform")),
        "{home:?}"
    );
}

/// A plain box, a labelled box and a text, in that paint order.
fn three() -> Board {
    let mut b = one_box();
    let mut labelled = Boxed::new(Point::new(300, 0), Size::new(200, 100));
    labelled.label = Some("ab".into());
    let text = Text::new(Point::new(0, 300), "bc d".into());
    for (id, z, kind) in [
        ("b", "a2", Kind::Rect(labelled)),
        ("c", "a3", Kind::Text(text)),
    ] {
        let e = Element::new(
            ElementId::new(id).unwrap(),
            Seed::new(1).unwrap(),
            ZKey::new(z).unwrap(),
            kind,
        );
        b.insert(e).unwrap();
    }
    b
}

/// Every document `svg::batches` hands out for `board`.
fn batch_docs(board: &Board, options: &Options, min_bytes: usize) -> Vec<String> {
    let framed = svg::frame(board, options).unwrap();
    let mut docs = Vec::new();
    svg::batches(&framed, board, options, min_bytes, &mut |doc: &[u8]| {
        docs.push(String::from_utf8(doc.to_vec()).unwrap());
        Ok::<(), ExportError>(())
    })
    .unwrap();
    docs
}

fn whole_svg(board: &Board, options: &Options) -> String {
    let mut out = Vec::new();
    crate::export::svg(board, options, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn one_unbounded_batch_is_the_whole_export_byte_for_byte() {
    let o = Options::default();
    assert_eq!(
        batch_docs(&three(), &o, usize::MAX),
        [whole_svg(&three(), &o)],
        "one batch"
    );
}

#[test]
fn single_element_batches_split_the_export_with_the_background_once() {
    let o = Options::default();
    let whole = whole_svg(&three(), &o);
    let docs = batch_docs(&three(), &o, 0);
    assert_eq!(docs.len(), 3, "{docs:?}");
    // The element groups: from the first `<g ` line up to the closing `</svg>`.
    let groups = |doc: &str| -> String {
        doc.lines()
            .skip_while(|l| !l.starts_with("<g "))
            .take_while(|l| *l != "</svg>")
            .map(|l| format!("{l}\n"))
            .collect()
    };
    let joined: String = docs.iter().map(|d| groups(d)).collect();
    assert_eq!(
        joined,
        groups(&whole),
        "the groups differ from the export's"
    );
    for (i, doc) in docs.iter().enumerate() {
        assert_eq!(
            doc.lines().next(),
            whole.lines().next(),
            "batch {i}: the header"
        );
        let rects = doc.lines().filter(|l| l.starts_with("<rect x=")).count();
        assert_eq!(
            rects,
            usize::from(i == 0),
            "batch {i}: the background\n{doc}"
        );
        assert!(doc.ends_with("</svg>\n"), "batch {i} is not closed");
        let ids = |marker: &str| -> BTreeSet<String> {
            doc.split(marker)
                .skip(1)
                .map(|s| s.split('"').next().unwrap().to_owned())
                .collect()
        };
        assert_eq!(
            ids(r##"<use href="#"##),
            ids(r#"<path id=""#),
            "batch {i}: defs vs uses\n{doc}"
        );
        assert!(
            png::tree(doc.as_bytes()).is_ok(),
            "batch {i} does not parse"
        );
    }
    assert!(!docs[0].contains("<defs>"), "the plain box needs no glyphs");
}

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/export/goldens.rs"
));

/// A board under `tests/fixtures/`.
fn fixture(rel: &str) -> Board {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(rel);
    crate::board::load(&std::fs::read(&path).unwrap())
        .unwrap()
        .board
}

/// Puts `kind` on top of `b` with a `width`-tenths stroke in `colour`.
fn add(b: &mut Board, kind: Kind, width: u16, colour: Colour) {
    let n = u32::try_from(b.len()).unwrap();
    let mut e = Element::new(
        ElementId::new(&format!("e{n}")).unwrap(),
        Seed::new(n + 1).unwrap(),
        b.next_z().unwrap(),
        kind,
    );
    (e.stroke.width, e.stroke.colour) = (width, colour);
    b.insert(e).unwrap();
}

/// Random-walk ink: hairlines that paint their spine and wide translucent strokes, overlapping.
/// Points are tenths of a unit, so it spans at most 1000 x 1000 units.
fn ink() -> Board {
    let mut rng = fastrand::Rng::with_seed(7);
    let mut b = Board::new();
    let strokes = [
        (2, Colour::rgb(0x1e, 0x1e, 0x1e)),
        (40, Colour::rgba(0xe0, 0x31, 0x31, 0x80)),
        (2, Colour::rgba(0x2f, 0x9e, 0x44, 0xc0)),
        (40, Colour::rgba(0x19, 0x71, 0xc2, 0x99)),
    ];
    for (width, colour) in strokes {
        let mut at = (5000, 5000);
        let points = (0..1500)
            .map(|_| {
                at.0 = (at.0 + rng.i32(-300..=300)).clamp(0, 10_000);
                at.1 = (at.1 + rng.i32(-300..=300)).clamp(0, 10_000);
                Point::new(at.0, at.1)
            })
            .collect();
        let kind = Kind::Freedraw(Path::new(Point::new(-1234, 567), points));
        add(&mut b, kind, width, colour);
    }
    b
}

/// Overlapping translucent cross-hatched boxes at an odd origin, one labelled.
fn hatched() -> Board {
    let mut b = Board::new();
    for i in 0..8 {
        let mut body = Boxed::new(Point::new(-123 + 37 * i, 457 + 29 * i), Size::new(300, 260));
        body.fill = Fill::Colour {
            colour: Colour::rgba(0xa5, 0xd8, 0xff, 0x80),
            style: FillStyle::CrossHatch,
        };
        if i == 3 {
            body.label = Some("Hatch 3".into());
        }
        add(
            &mut b,
            Kind::Rect(body),
            10,
            Colour::rgba(0x1e, 0x1e, 0x1e, 0xb0),
        );
    }
    b
}

/// The pixmap the PNG export draws, one element per batch.
fn batched(board: &Board, scale: u8, options: &Options) -> Pixmap {
    png::pixmap(
        board,
        scale,
        options,
        PNG_SVG_BYTES_MAX,
        PNG_NODES_MAX,
        0,
        &|| false,
    )
    .unwrap()
    .0
}

/// Asserts the one-element batches give the single render's pixmap at 1x and 2x.
fn same_pixels(name: &str, board: &Board, options: &Options) {
    for scale in [1, 2] {
        let want = png::single(board, scale, options).unwrap();
        let got = batched(board, scale, options);
        let size = |p: &Pixmap| (p.width(), p.height());
        assert_eq!(
            size(&got),
            size(&want),
            "{name} at {scale}x: the size differs"
        );
        let differ = got
            .data()
            .iter()
            .zip(want.data())
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(differ, 0, "{name} at {scale}x: {differ} bytes differ");
    }
}

#[test]
fn batched_pixels_equal_the_single_render_on_every_golden_board() {
    for rel in GOLDENS {
        same_pixels(rel, &fixture(rel), &Options::default());
    }
}

#[test]
fn batched_pixels_equal_the_single_render_on_ink_and_hatched_boxes() {
    same_pixels("ink", &ink(), &Options::default());
    let mut bare = Options::default();
    (bare.background, bare.margin) = (None, 7.37);
    for options in [Options::default(), bare] {
        same_pixels(&format!("hatched {options:?}"), &hatched(), &options);
    }
}

#[test]
fn the_production_batches_encode_the_single_render_s_png() {
    let o = Options::default();
    let want = png::single(&hatched(), 2, &o)
        .unwrap()
        .encode_png()
        .unwrap();
    let got = render_png(&hatched(), 2, &o, PNG_SVG_BYTES_MAX, PNG_NODES_MAX).unwrap();
    assert!(got == want, "the PNG changed");
}

/// `png::render` of [`three`] one element per batch, with a stop that says yes on its `k`th
/// ask (never, for 0); the result and how often it was asked.
fn stopped_at(k: usize) -> (Result<(Vec<u8>, Stats), ExportError>, usize) {
    let asked = std::cell::Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        asked.get() == k
    };
    let o = Options::default();
    let r = png::render(&three(), 1, &o, PNG_SVG_BYTES_MAX, PNG_NODES_MAX, 0, &stop);
    (r, asked.get())
}

#[test]
fn a_stop_at_any_stop_point_cancels_and_nothing_runs_past_it() {
    // One ask after the cap pass, one before each of the three batches, one before encoding.
    let (whole, asked) = stopped_at(0);
    assert_eq!(asked, 5, "the stop points");
    let want = crate::export::png(&three(), 1, &Options::default()).unwrap();
    assert!(whole.unwrap().0 == want, "an unstopped render is the PNG");
    for k in [1, 3, 5] {
        let (r, asked) = stopped_at(k);
        assert!(matches!(r, Err(ExportError::Cancelled)), "stop {k}: {r:?}");
        assert_eq!(asked, k, "stop {k}: asked again after a yes");
    }
}

#[test]
fn every_cap_is_decided_before_the_first_stop() {
    let yes = || true;
    let o = Options::default();
    let r = png::render(&one_box(), 2, &o, 100, 1 << 20, 0, &yes);
    assert!(
        matches!(r, Err(ExportError::TooLarge { .. })),
        "byte cap: {r:?}"
    );
    let r = png::render(&Board::new(), 2, &o, 1 << 20, 1 << 20, 0, &yes);
    assert!(matches!(r, Err(ExportError::Empty)), "empty: {r:?}");
    let r = crate::export::png_until(&one_box(), 1, &o, &yes);
    assert!(matches!(r, Err(ExportError::Cancelled)), "png_until: {r:?}");
}
