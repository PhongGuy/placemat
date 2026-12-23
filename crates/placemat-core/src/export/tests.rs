mod against_full;

use std::collections::BTreeSet;

use resvg::tiny_skia::Pixmap;

use super::png;
use super::svg::{self, num, sig8};
use super::{
    Cap, ExportError, Options, PNG_NODES_MAX, PNG_SVG_BYTES_MAX, Stats, View, render_png,
    render_view, write_svg,
};
use crate::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Path, Point, Seed, Size, Text,
    ZKey,
};
use crate::scene::Rect;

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
        matches!(
            r,
            Err(ExportError::TooLarge { width, height, cap: Cap::Detail }) if (width, height) == (w, h)
        ),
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
        matches!(
            r,
            Err(ExportError::TooLarge { width, height, cap: Cap::Detail }) if (width, height) == (w, h)
        ),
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

/// Every document `svg::drafted` hands out for `board` with no caps.
fn batch_docs(board: &Board, options: &Options, min_bytes: usize) -> Vec<String> {
    let framed = svg::frame(board, options).unwrap();
    let mut docs = Vec::new();
    let limits = svg::Limits {
        cap: usize::MAX,
        nodes: usize::MAX,
        min_bytes,
    };
    let mut each = |doc: &[u8]| {
        docs.push(String::from_utf8(doc.to_vec()).unwrap());
        Ok(())
    };
    svg::drafted(&framed, board, options, &limits, &|| false, &mut each).unwrap();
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
    let want = png::encode(&png::single(&hatched(), 2, &o).unwrap()).unwrap();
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
    // One ask after the cap pass, one before each of the three elements, one before encoding.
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

fn region(x: f64, y: f64, w: f64, h: f64) -> Option<Rect> {
    Some(Rect::new(x, y, x + w, y + h))
}

fn viewed(board: &Board, region: Option<Rect>, max_side: u32) -> (Pixmap, super::Shown) {
    png::view_pixmap(
        board,
        &View::new(region, max_side),
        &Options::default(),
        PNG_SVG_BYTES_MAX,
        PNG_NODES_MAX,
        0,
        &|| false,
    )
    .unwrap()
}

#[test]
fn a_region_is_fitted_to_the_longest_side_at_most_two_pixels_a_unit() {
    let b = one_box();
    for (r, max_side, scale, w, h) in [
        (region(0.0, 0.0, 784.0, 392.0), 1568, 2.0, 1568, 784),
        (region(0.0, 0.0, 3136.0, 1568.0), 1568, 0.5, 1568, 784),
        (region(-5.0, 7.0, 1.0, 1.0), 1568, 2.0, 2, 2),
        (region(0.0, 0.0, 10.0, 5.0), 4, 0.4, 4, 2),
        (region(0.0, 0.0, 2.0, 2.0), 1, 0.5, 1, 1),
        (region(0.0, 0.0, 1000.0, 1.0), 256, 0.256, 256, 1),
        (region(0.0, 0.0, 1.0, 3000.0), 1500, 0.5, 1, 1500),
    ] {
        let (p, s) = viewed(&b, r, max_side);
        assert_eq!(
            (s.scale, s.width, s.height),
            (scale, w, h),
            "{r:?} at {max_side}"
        );
        assert_eq!((p.width(), p.height()), (w, h), "{r:?} at {max_side}");
        assert_eq!(Some(s.region), r);
    }
}

#[test]
fn the_whole_board_is_framed_like_the_export_and_fitted() {
    let b = one_box();
    let [x, y, w, h] = svg::frame(&b, &Options::default())
        .unwrap()
        .frame
        .map(svg::written);
    for max_side in [1568, 116, 3] {
        let (_, s) = viewed(&b, None, max_side);
        let scale = (f64::from(max_side) / w.max(h)).min(2.0);
        let px = |side: f64| ((side * scale).ceil() as u32).clamp(1, max_side);
        assert_eq!(s.scale, scale, "{max_side}");
        assert_eq!((s.width, s.height), (px(w), px(h)), "{max_side}");
        assert_eq!(s.region, Rect::new(x, y, x + w, y + h));
        assert_eq!(s.drawn, 1);
    }
    // Without a background, the whole view at scale 2 is the 2x export, pixel for pixel.
    let bare = Options {
        background: None,
        ..Options::default()
    };
    let (p, _) = png::view_pixmap(
        &b,
        &View::new(None, 1568),
        &bare,
        PNG_SVG_BYTES_MAX,
        PNG_NODES_MAX,
        0,
        &|| false,
    )
    .unwrap();
    let want = png::single(&b, 2, &bare).unwrap();
    assert!(
        p.data() == want.data(),
        "the 2x view differs from the 2x export"
    );
}

/// Asserts the one-element batches of `view` give one render of the same view's whole SVG.
fn same_view(name: &str, board: &Board, view: View) {
    let o = Options::default();
    let want = png::view_single(board, &view, &o).unwrap();
    let (got, _) = png::view_pixmap(
        board,
        &view,
        &o,
        PNG_SVG_BYTES_MAX,
        PNG_NODES_MAX,
        0,
        &|| false,
    )
    .unwrap();
    assert_eq!(
        (got.width(), got.height()),
        (want.width(), want.height()),
        "{name} {view:?}"
    );
    let differ = got
        .data()
        .iter()
        .zip(want.data())
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(differ, 0, "{name} {view:?}: {differ} bytes differ");
}

#[test]
fn a_view_in_batches_equals_one_render_of_the_same_view() {
    // hatched() spans about x -123..336, y 457..980; ink() about x -1234..-234, y 567..1567;
    // three()'s text starts at (0, 300), so its region cuts through the glyphs.
    for (name, board, r) in [
        ("hatched", hatched(), region(-50.0, 480.0, 333.0, 211.0)),
        ("ink", ink(), region(-1000.0, 800.0, 300.0, 200.0)),
        ("text", three(), region(-10.0, 290.0, 30.0, 20.0)),
    ] {
        assert!(
            viewed(&board, r, 517).1.drawn > 0,
            "{name}: the region meets nothing"
        );
        for view in [
            View::new(None, 300),
            View::new(None, 1568),
            View::new(r, 517),
            View::new(r, 1568),
        ] {
            same_view(name, &board, view);
        }
    }
}

#[test]
fn a_view_equals_one_render_on_every_golden_board() {
    // The goldens mix every fill style, arrows bound and free, ink, text and tags.
    for rel in GOLDENS {
        for view in [View::new(None, 1568), View::new(None, 333)] {
            same_view(rel, &fixture(rel), view);
        }
    }
}

/// A stop that counts its asks and says yes on the `k`th (never, for 0).
fn counting(k: usize) -> (std::rc::Rc<std::cell::Cell<usize>>, impl Fn() -> bool) {
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = std::rc::Rc::clone(&asked);
    (asked, move || {
        seen.set(seen.get() + 1);
        seen.get() == k
    })
}

#[test]
fn a_view_asks_stop_once_per_drawn_element_plus_two() {
    // One ask before drawing, one before each element the view meets, one before encoding.
    let b = hatched();
    for r in [None, region(-50.0, 480.0, 100.0, 40.0)] {
        let v = View::new(r, 517);
        let (asked, stop) = counting(0);
        let (_, shown) = render_view(&b, &v, &Options::default(), &stop).unwrap();
        assert!(shown.drawn > 0, "{r:?} meets nothing");
        assert_eq!(asked.get(), shown.drawn + 2, "{r:?}: the asks");
        for k in 1..=shown.drawn + 2 {
            let (asked, stop) = counting(k);
            let r = render_view(&b, &v, &Options::default(), &stop);
            assert!(matches!(r, Err(ExportError::Cancelled)), "stop {k}: {r:?}");
            assert_eq!(asked.get(), k, "stop {k}: asked again after a yes");
        }
    }
}

/// The bytes and nodes of the one SVG a view's elements would make, background left to the
/// pixmap as the view leaves it.
fn view_detail(board: &Board, r: Option<Rect>) -> (usize, usize) {
    let bare = Options {
        background: None,
        ..Options::default()
    };
    let framed = svg::frame_view(board, &bare, r).unwrap();
    let mut out = Vec::new();
    let stats = svg::write_framed(&framed, board, &bare, &mut out, usize::MAX, usize::MAX).unwrap();
    (out.len(), stats.nodes)
}

#[test]
fn a_view_s_detail_caps_count_exactly_its_one_svg() {
    let shapes = fixture("export/shapes.board");
    let labels = fixture("export/labels.board");
    for (name, b, r) in [
        ("three", three(), None),
        ("three corner", three(), region(0.0, 0.0, 100.0, 50.0)),
        ("hatched", hatched(), None),
        (
            "hatched part",
            hatched(),
            region(-50.0, 480.0, 333.0, 211.0),
        ),
        ("shapes", shapes, None),
        ("labels", labels, None),
    ] {
        let (bytes, nodes) = view_detail(&b, r);
        let v = View::new(r, 1568);
        let at = |bytes, nodes| png::view(&b, &v, &Options::default(), bytes, nodes, 0, &|| false);
        assert!(at(bytes, nodes).is_ok(), "{name}: within both caps");
        for (cap, n) in [(bytes - 1, nodes), (bytes, nodes - 1)] {
            let got = at(cap, n).map(|_| ());
            assert!(
                matches!(
                    got,
                    Err(ExportError::TooLarge {
                        cap: Cap::Detail,
                        ..
                    })
                ),
                "{name} at {cap} bytes, {n} nodes: {got:?}"
            );
        }
    }
}

#[test]
fn a_detail_refusal_comes_while_drawing() {
    // A cap the last element crosses is found only once the earlier ones are drawn.
    let b = hatched();
    let (bytes, nodes) = view_detail(&b, None);
    let v = View::new(None, 517);
    let (asked, stop) = counting(0);
    let r = png::view(&b, &v, &Options::default(), bytes, nodes - 1, 0, &stop);
    assert!(
        matches!(
            r,
            Err(ExportError::TooLarge {
                cap: Cap::Detail,
                ..
            })
        ),
        "{r:?}"
    );
    assert_eq!(asked.get(), 1 + b.len(), "asked before each element");
}

#[test]
fn a_region_shows_its_own_part_of_the_board() {
    // Dark pixels and the drawn count for a region of the 200 x 100 outlined box.
    let look = |r| {
        let (p, s) = viewed(&one_box(), r, 1568);
        (p.pixels().iter().filter(|c| c.red() < 128).count(), s.drawn)
    };
    let (corner, drawn) = look(region(-10.0, -10.0, 20.0, 20.0));
    assert!(
        corner > 0 && drawn == 1,
        "the corner: {corner} dark, {drawn} drawn"
    );
    assert_eq!(
        look(region(50.0, 30.0, 100.0, 40.0)),
        (0, 1),
        "inside the outline"
    );
    assert_eq!(
        look(region(400.0, 0.0, 50.0, 50.0)),
        (0, 0),
        "beside the box"
    );
}

#[test]
fn a_blank_view_is_the_background_colour_in_every_pixel() {
    // The edge of the range: an f32 rect there loses its height, the pixmap fill does not.
    let edge = region(
        f64::from(i32::MAX),
        f64::from(i32::MIN),
        f64::from(u32::MAX),
        1.0,
    );
    let far = region(5000.0, 5000.0, 40.0, 30.0);
    let translucent = Options {
        background: Some(Colour::rgba(0x10, 0x20, 0x30, 0x80)),
        ..Options::default()
    };
    let bare = Options {
        background: None,
        ..Options::default()
    };
    for (name, board, r, size) in [
        ("far", three(), far, (80, 60)),
        ("empty", Board::new(), far, (80, 60)),
        ("edge", three(), edge, (1568, 1)),
    ] {
        for options in [Options::default(), translucent, bare] {
            let view = View::new(r, 1568);
            let (p, s) = png::view_pixmap(
                &board,
                &view,
                &options,
                PNG_SVG_BYTES_MAX,
                PNG_NODES_MAX,
                0,
                &|| false,
            )
            .unwrap();
            assert_eq!(
                ((s.width, s.height), s.drawn),
                (size, 0),
                "{name} {options:?}"
            );
            let mut one = Pixmap::new(1, 1).unwrap();
            if let Some(bg) = options.background {
                let [red, green, blue, alpha] = bg.channels();
                one.fill(resvg::tiny_skia::Color::from_rgba8(red, green, blue, alpha));
            }
            let want = one.pixels()[0];
            assert!(
                p.pixels().iter().all(|c| *c == want),
                "{name} {options:?}: not all background"
            );
        }
    }
}

#[test]
fn only_a_whole_empty_board_is_empty() {
    let r = render_view(
        &Board::new(),
        &View::new(None, 1568),
        &Options::default(),
        &|| false,
    );
    assert!(matches!(r, Err(ExportError::Empty)), "{r:?}");
}

#[test]
fn a_view_stops_at_each_stop_point_and_decides_its_pixel_caps_first() {
    // The region meets only the plain box: one element.
    let v = View::new(region(0.0, 0.0, 100.0, 50.0), 1568);
    let at = |k: usize| {
        let asked = std::cell::Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() == k
        };
        let r = render_view(&three(), &v, &Options::default(), &stop);
        (r.map(|_| ()), asked.get())
    };
    let (r, asked) = at(0);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(
        asked, 3,
        "after the pixel caps, before the one element, before encoding"
    );
    for k in 1..=3 {
        let (r, asked) = at(k);
        assert!(matches!(r, Err(ExportError::Cancelled)), "stop {k}: {r:?}");
        assert_eq!(asked, k, "stop {k}: asked again after a yes");
    }
    let wide = View::new(region(0.0, 0.0, 20_000.0, 10.0), 100_000);
    let r = png::view(
        &one_box(),
        &wide,
        &Options::default(),
        100,
        1 << 20,
        0,
        &|| true,
    );
    assert!(
        matches!(
            r,
            Err(ExportError::TooLarge {
                cap: Cap::Pixels,
                ..
            })
        ),
        "pixel cap: {r:?}"
    );
    // The detail caps are counted while drawing, but a cap the SVG header alone passes is
    // still refused before the first ask.
    let r = png::view(&one_box(), &v, &Options::default(), 50, 1 << 20, 0, &|| {
        true
    });
    assert!(
        matches!(
            r,
            Err(ExportError::TooLarge {
                cap: Cap::Detail,
                ..
            })
        ),
        "header past the byte cap: {r:?}"
    );
}

#[test]
fn the_caps_count_only_the_culled_view() {
    let o = Options::default();
    let nodes = |r| {
        let framed = svg::frame_view(&three(), &o, r).unwrap();
        svg::write_framed(
            &framed,
            &three(),
            &o,
            &mut std::io::sink(),
            PNG_SVG_BYTES_MAX,
            PNG_NODES_MAX,
        )
        .unwrap()
        .nodes
    };
    let corner = region(0.0, 0.0, 100.0, 50.0);
    let (few, all) = (nodes(corner), nodes(None));
    assert!(
        few < all,
        "{few} nodes in the corner, {all} in the whole board"
    );
    let at = |r| {
        png::view(
            &three(),
            &View::new(r, 1568),
            &o,
            PNG_SVG_BYTES_MAX,
            few,
            0,
            &|| false,
        )
        .map(|_| ())
    };
    assert!(at(corner).is_ok(), "the corner fits its own count");
    let whole = at(None);
    assert!(
        matches!(whole, Err(ExportError::TooLarge { .. })),
        "{whole:?}"
    );
}

#[test]
fn each_too_large_names_the_cap_that_stopped_it() {
    let o = Options::default();
    let which = |r: Result<(), ExportError>| {
        if let Err(ExportError::TooLarge { cap, .. }) = r {
            Some(cap)
        } else {
            None
        }
    };
    let b = one_box();
    let mut sink = Vec::new();
    assert_eq!(
        which(write_svg(&b, &o, &mut sink, 100, usize::MAX).map(|_| ())),
        Some(Cap::Detail)
    );
    assert_eq!(
        which(write_svg(&b, &o, &mut sink, 1 << 20, 2).map(|_| ())),
        Some(Cap::Detail)
    );
    assert_eq!(
        which(render_png(&b, 2, &o, 100, 1 << 20).map(|_| ())),
        Some(Cap::Detail)
    );
    assert_eq!(
        which(render_png(&b, 2, &o, 1 << 20, 2).map(|_| ())),
        Some(Cap::Detail)
    );
    let v = View::new(region(0.0, 0.0, 100.0, 50.0), 1568);
    let at = |bytes, nodes| png::view(&b, &v, &o, bytes, nodes, 0, &|| false).map(|_| ());
    assert_eq!(which(at(100, 1 << 20)), Some(Cap::Detail));
    assert_eq!(which(at(1 << 20, 2)), Some(Cap::Detail));
    let wide = View::new(region(0.0, 0.0, 20_000.0, 10.0), 100_000);
    let r = png::view(&b, &wide, &o, 1 << 20, 1 << 20, 0, &|| false).map(|_| ());
    assert_eq!(which(r), Some(Cap::Pixels));
}

/// The colour type byte of a PNG's header: 2 is RGB, 6 is RGBA.
fn colour_type(png: &[u8]) -> u8 {
    assert_eq!(&png[12..16], b"IHDR", "the header chunk comes first");
    png[25]
}

/// Asserts `encode` writes the pixels `encode_png` does, as the given colour type.
fn encodes_as(name: &str, pixmap: &Pixmap, colour: u8) {
    let got = png::encode(pixmap).unwrap();
    assert_eq!(colour_type(&got), colour, "{name}: the colour type");
    let want = Pixmap::decode_png(&pixmap.encode_png().unwrap()).unwrap();
    let got = Pixmap::decode_png(&got).unwrap();
    assert_eq!(
        (got.width(), got.height()),
        (want.width(), want.height()),
        "{name}"
    );
    assert!(got.data() == want.data(), "{name}: the pixels differ");
}

#[test]
fn an_opaque_image_is_rgb_and_one_clear_pixel_makes_it_rgba() {
    use resvg::tiny_skia::{Color, PremultipliedColorU8};
    let mut p = Pixmap::new(7, 5).unwrap();
    p.fill(Color::from_rgba8(12, 200, 90, 255));
    encodes_as("opaque", &p, 2);
    for (name, at) in [("first", 0), ("last", 34)] {
        let mut p = p.clone();
        p.pixels_mut()[at] = PremultipliedColorU8::from_rgba(3, 50, 22, 64).unwrap();
        encodes_as(name, &p, 6);
    }
}

#[test]
fn a_view_encodes_as_rgb_only_over_an_opaque_background() {
    let view = View::new(None, 512);
    let clear = Options {
        background: None,
        ..Options::default()
    };
    for (name, options, colour) in [("white", Options::default(), 2), ("clear", clear, 6)] {
        let never = || false;
        let (pixmap, _) = png::view_pixmap(
            &hatched(),
            &view,
            &options,
            PNG_SVG_BYTES_MAX,
            PNG_NODES_MAX,
            0,
            &never,
        )
        .unwrap();
        encodes_as(name, &pixmap, colour);
        let (got, _) = png::view(
            &hatched(),
            &view,
            &options,
            PNG_SVG_BYTES_MAX,
            PNG_NODES_MAX,
            0,
            &never,
        )
        .unwrap();
        assert!(
            got == png::encode(&pixmap).unwrap(),
            "{name}: a view uses the encoder"
        );
    }
}

#[test]
fn an_export_with_a_partly_covered_edge_stays_rgba() {
    let options = Options {
        margin: 7.37,
        ..Options::default()
    };
    let pixmap = batched(&hatched(), 1, &options);
    let opaque = pixmap.pixels().iter().filter(|p| p.alpha() == 255).count();
    assert!(
        opaque > 0 && opaque < pixmap.pixels().len(),
        "the frame no longer ends inside a pixel: {opaque} opaque"
    );
    encodes_as("fractional edge", &pixmap, 6);
}

/// Faint random-walk ink in six colours, all over itself: smooth shades that a PNG's row
/// filters pack tighter than the export's own settings do.
fn faint_ink() -> Board {
    let mut rng = fastrand::Rng::with_seed(3);
    let mut b = Board::new();
    let colours = [
        [0x1e, 0x1e, 0x1e],
        [0xe0, 0x31, 0x31],
        [0x2f, 0x9e, 0x44],
        [0x19, 0x71, 0xc2],
        [0xf0, 0x8c, 0x00],
        [0x9c, 0x36, 0xb5],
    ];
    for i in 0..30 {
        let mut at = (rng.i32(0..3800), rng.i32(0..3800));
        let points = (0..1500)
            .map(|_| {
                at.0 = (at.0 + rng.i32(-300..=300)).clamp(0, 3800);
                at.1 = (at.1 + rng.i32(-300..=300)).clamp(0, 3800);
                Point::new(at.0, at.1)
            })
            .collect();
        let [r, g, bl] = colours[i % colours.len()];
        let kind = Kind::Freedraw(Path::new(Point::new(0, 0), points));
        add(&mut b, kind, 40, Colour::rgba(r, g, bl, 30));
    }
    b
}

/// The faint ink's view with no byte limit, what it shows, its PNG and the one
/// `encode_png` makes, which is the smaller.
fn two_sizes(b: &Board) -> (View, super::Shown, Vec<u8>, Vec<u8>) {
    let v = View::new(None, 750);
    let o = Options::default();
    let (fast, shown) = render_view(b, &v, &o, &|| false).unwrap();
    let never = || false;
    let (pixmap, _) =
        png::view_pixmap(b, &v, &o, PNG_SVG_BYTES_MAX, PNG_NODES_MAX, 0, &never).unwrap();
    let small = pixmap.encode_png().unwrap();
    assert!(
        fast.len() > small.len(),
        "the ink no longer grows: {} and {} bytes",
        fast.len(),
        small.len()
    );
    (v, shown, fast, small)
}

#[test]
fn a_view_over_its_byte_cap_is_encoded_smaller_before_it_is_refused() {
    let b = faint_ink();
    let (view, shown, fast, small) = two_sizes(&b);
    let drawn = shown.drawn;
    let at = |bytes_max, k| {
        let v = View {
            bytes_max: Some(bytes_max),
            ..view
        };
        let (asked, stop) = counting(k);
        let r = render_view(&b, &v, &Options::default(), &stop).map(|(png, _)| png);
        (r, asked.get())
    };

    let (r, asked) = at(fast.len(), 0);
    assert!(r.unwrap() == fast, "a view at its cap keeps the fast bytes");
    assert_eq!(asked, drawn + 2, "the asks with no retry");

    for cap in [fast.len() - 1, small.len()] {
        let (r, asked) = at(cap, 0);
        assert!(r.unwrap() == small, "cap {cap}: the smaller encoding");
        assert_eq!(asked, drawn + 3, "cap {cap}: the asks with a retry");
    }

    let (r, asked) = at(small.len() - 1, 0);
    assert!(
        matches!(
            r,
            Err(ExportError::TooLarge { width, height, cap: Cap::Bytes })
                if (width, height) == (shown.width, shown.height)
        ),
        "under both sizes: {:?}",
        r.map(|png| png.len())
    );
    assert_eq!(asked, drawn + 3, "the asks of a refusal");
}

#[test]
fn a_stop_before_the_smaller_encoding_cancels_it() {
    let b = faint_ink();
    let (mut view, shown, _, small) = two_sizes(&b);
    view.bytes_max = Some(small.len());
    let (asked, stop) = counting(shown.drawn + 3);
    let r = render_view(&b, &view, &Options::default(), &stop).map(|(png, _)| png.len());
    assert!(matches!(r, Err(ExportError::Cancelled)), "{r:?}");
    assert_eq!(asked.get(), shown.drawn + 3, "asked again after a yes");
}

/// Prints the time and size of a large cross-hatched box at the default view size, best of five.
#[test]
#[ignore = "release timing: heavy cargo test --release -p placemat-core --lib one_cross_hatched_box_as_a_view -- --ignored --nocapture"]
fn one_cross_hatched_box_as_a_view() {
    let mut body = Boxed::new(Point::new(0, 0), Size::new(4000, 4000));
    body.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::CrossHatch,
    };
    let mut e = Element::new(
        ElementId::new("e0").unwrap(),
        Seed::new(7).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Rect(body),
    );
    e.stroke.width = 1;
    let mut b = Board::new();
    b.insert(e).unwrap();
    let view = View::new(None, 1568);
    let mut best = f64::MAX;
    let mut bytes = 0;
    for _ in 0..5 {
        let start = std::time::Instant::now();
        let (png, _) = png::view(
            &b,
            &view,
            &Options::default(),
            PNG_SVG_BYTES_MAX,
            PNG_NODES_MAX,
            0,
            &|| false,
        )
        .unwrap();
        best = best.min(start.elapsed().as_secs_f64());
        bytes = png.len();
    }
    println!("one cross-hatched box at 1568 px: {best:.2} s, {bytes} bytes");
    assert!(bytes < 3_750_000, "too big for one tool reply: {bytes}");
}
