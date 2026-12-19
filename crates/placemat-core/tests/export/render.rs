//! One recipe for both formats: `render` against `svg` and `png`, the formats' names, and the
//! default file name.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use placemat_core::board::{Board, Element, ElementId, Kind, Point, Seed, Text, ZKey};
use placemat_core::export::{self, ExportError, Format, Options, PNG_SCALE, default_name, render};

use crate::util::board;

#[test]
fn render_is_svg_and_png_byte_for_byte() {
    let o = Options::default();
    for rel in [
        "export/shapes.board",
        "export/ink.board",
        "export/labels.board",
    ] {
        let b = board(rel);
        let mut svg = Vec::new();
        let stats = export::svg(&b, &o, &mut svg).unwrap();
        let (got, got_stats) = render(&b, Format::Svg, 1, &o, &|| false).unwrap();
        assert!(got == svg, "{rel}: the SVG differs");
        assert_eq!(got_stats, stats, "{rel}: the SVG's stats");
        for scale in [1, PNG_SCALE] {
            let (got, got_stats) = render(&b, Format::Png, scale, &o, &|| false).unwrap();
            let want = export::png(&b, scale, &o).unwrap();
            assert!(got == want, "{rel} at {scale}x: the PNG differs");
            assert_eq!(got_stats, stats, "{rel} at {scale}x: the PNG's stats");
        }
    }
}

#[test]
fn a_png_reports_the_glyphs_its_svg_pass_missed() {
    let mut b = Board::new();
    let text = Text::new(Point::new(0, 0), "a b\u{200b}\u{6f22}".into());
    let (id, seed, z) = (
        ElementId::new("t").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
    );
    b.insert(Element::new(id, seed, z, Kind::Text(text)))
        .unwrap();
    let o = Options::default();
    let (_, svg) = render(&b, Format::Svg, 1, &o, &|| false).unwrap();
    let (_, png) = render(&b, Format::Png, 1, &o, &|| false).unwrap();
    assert_eq!(svg.missing_glyphs, 1);
    assert_eq!(png, svg);
}

#[test]
fn stop_cancels_a_png_and_an_svg_never_asks() {
    let b = board("export/shapes.board");
    let o = Options::default();
    let stopped = render(&b, Format::Png, 1, &o, &|| true);
    assert!(matches!(stopped, Err(ExportError::Cancelled)));
    assert!(render(&b, Format::Svg, 1, &o, &|| true).is_ok());
    let empty = render(&Board::new(), Format::Png, 1, &o, &|| false);
    assert!(matches!(empty, Err(ExportError::Empty)));
}

#[test]
fn a_format_is_known_by_its_extension_in_any_case() {
    let (svg, png) = (Some(Format::Svg), Some(Format::Png));
    let rows = [
        ("svg", svg),
        ("SVG", svg),
        ("png", png),
        ("PnG", png),
        ("", None),
        ("board", None),
        ("svgz", None),
        ("jpg", None),
    ];
    for (ext, want) in rows {
        assert_eq!(Format::from_extension(OsStr::new(ext)), want, "{ext:?}");
    }
    assert_eq!(
        (Format::Svg.extension(), Format::Png.extension(), PNG_SCALE),
        ("svg", "png", 2)
    );
}

#[test]
fn the_default_name_is_the_board_s_file_name_with_the_format_s_extension() {
    let rows = [
        (Some("/repo/plan.board"), Format::Svg, "plan.svg"),
        (Some("plan.board"), Format::Png, "plan.png"),
        (Some("notes"), Format::Svg, "notes.svg"),
        (Some("a.b.board"), Format::Png, "a.b.png"),
        (Some("dir.d/plan.BOARD"), Format::Svg, "plan.svg"),
        (Some(".."), Format::Svg, "Untitled.svg"),
        (None, Format::Svg, "Untitled.svg"),
        (None, Format::Png, "Untitled.png"),
    ];
    for (file, format, want) in rows {
        assert_eq!(
            default_name(file.map(Path::new), format),
            PathBuf::from(want),
            "{file:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_name_that_is_not_utf8_stays_distinct() {
    use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
    let raw = std::ffi::OsString::from_vec(b"caf\xff.board".to_vec());
    let name = default_name(Some(Path::new(&raw)), Format::Svg);
    assert_eq!(name.as_os_str().as_bytes(), b"caf\xff.svg");
}
