//! The export glue: default names, and a run that writes a parsable file or nothing.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use placemat_app::export::{Failure, Format, default_name, run};
use placemat_core::board::{Board, Boxed, Element, ElementId, Kind, Point, Seed, Size, ZKey};
use placemat_core::export::ExportError;

fn one_box() -> Board {
    let mut b = Board::new();
    b.insert(Element::new(
        ElementId::new("a").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(200, 100))),
    ))
    .unwrap();
    b
}

#[test]
fn the_default_name_is_the_board_s_stem_with_the_format_s_extension() {
    let name = |file: Option<&str>, format| default_name(file.map(Path::new), format);
    assert_eq!(
        name(Some("/repo/plan.board"), Format::Svg),
        std::path::PathBuf::from("plan.svg")
    );
    assert_eq!(
        name(Some("plan.board"), Format::Png),
        std::path::PathBuf::from("plan.png")
    );
    assert_eq!(
        name(None, Format::Svg),
        std::path::PathBuf::from("Untitled.svg")
    );
}

#[test]
fn an_svg_run_writes_one_svg_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.svg");
    let (saved, stats) = run(&one_box(), Format::Svg, &path, &AtomicBool::new(false)).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("<svg ") && text.trim_end().ends_with("</svg>"));
    assert_eq!((saved.bytes, stats.missing_glyphs), (text.len(), 0));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_png_run_writes_a_png() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.png");
    run(&one_box(), Format::Png, &path, &AtomicBool::new(false)).unwrap();
    assert_eq!(&std::fs::read(&path).unwrap()[..8], b"\x89PNG\r\n\x1a\n");
}

#[test]
fn an_empty_board_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.svg");
    assert!(matches!(
        run(&Board::new(), Format::Svg, &path, &AtomicBool::new(false)),
        Err(Failure::Export(ExportError::Empty))
    ));
    assert!(!path.exists());
}

#[test]
fn a_run_cancelled_before_it_saves_writes_nothing() {
    for format in [Format::Png, Format::Svg] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("x.{}", format.extension()));
        let r = run(&one_box(), format, &path, &AtomicBool::new(true));
        assert!(
            matches!(r, Err(Failure::Export(ExportError::Cancelled))),
            "{format:?}: {r:?}"
        );
        let left = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(left, 0, "{format:?} touched the directory");
    }
}
