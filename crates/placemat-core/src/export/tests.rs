use super::svg::{num, sig8};
use super::{ExportError, Options, render_png, write_svg};
use crate::board::{Board, Boxed, Element, ElementId, Kind, Point, Seed, Size, ZKey};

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
