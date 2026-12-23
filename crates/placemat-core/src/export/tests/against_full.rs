//! The export against the same writer over `Scene::build`: the same bytes, stats, refusals and
//! pixels, over every fixture and over boxes in every line fill.

use std::path::{Path, PathBuf};

use super::{fixture, hatched, ink, same_pixels, three};
use crate::board::{
    Board, Boxed, Colour, Dash, Element, ElementId, Fill, FillStyle, Kind, Point, Seed, Size, load,
};
use crate::export::{
    ExportError, Options, PNG_NODES_MAX, PNG_SVG_BYTES_MAX, Stats, png, svg, write_svg,
};
use crate::scene::{Rect, SetKind};

/// What an SVG export gave: its bytes, and its stats or its error in words.
type Outcome = (Vec<u8>, Result<Stats, String>);

fn outcome(out: Vec<u8>, r: Result<Stats, ExportError>) -> Outcome {
    (out, r.map_err(|e| format!("{e:?}")))
}

fn exported(board: &Board, cap: usize, nodes: usize) -> Outcome {
    let mut out = Vec::new();
    let r = write_svg(board, &Options::default(), &mut out, cap, nodes);
    outcome(out, r)
}

/// The reference: the full scene, held whole, through the same writer.
fn from_full(board: &Board, cap: usize, nodes: usize) -> Outcome {
    let (o, mut out) = (Options::default(), Vec::new());
    let r = svg::frame_view(board, &o, None)
        .and_then(|framed| svg::write_framed(&framed, board, &o, &mut out, cap, nodes));
    outcome(out, r)
}

/// Asserts the export equals the reference uncapped, one byte short and one node short; true
/// when the board drew.
fn same_svg(name: &str, board: &Board) -> bool {
    let same = |cap, nodes| {
        let (got, want) = (exported(board, cap, nodes), from_full(board, cap, nodes));
        assert_eq!(got.1, want.1, "{name}: the result under {cap}, {nodes}");
        assert!(got.0 == want.0, "{name}: the bytes under {cap}, {nodes}");
        want
    };
    let (bytes, stats) = same(usize::MAX, usize::MAX);
    let Ok(stats) = stats else {
        return false;
    };
    assert!(same(bytes.len() - 1, usize::MAX).1.is_err(), "{name}");
    assert!(same(usize::MAX, stats.nodes - 1).1.is_err(), "{name}");
    true
}

/// Every `.board` under `tests/fixtures` that loads, with its path.
fn fixtures() -> Vec<(PathBuf, Board)> {
    let mut out = Vec::new();
    let mut stack = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x == "board")
                && let Ok(loaded) = load(&std::fs::read(&path).unwrap())
            {
                out.push((path, loaded.board));
            }
        }
    }
    out
}

/// One board per shape and line fill, holding a labelled, translucent box of each of `sizes`
/// in each of three strokes.
fn line_filled(sizes: &[(i32, i32)]) -> Vec<(String, Board)> {
    let mut out = Vec::new();
    for style in [FillStyle::Hachure, FillStyle::CrossHatch, FillStyle::Zigzag] {
        for (shape, kind) in [
            ("rect", Kind::Rect as fn(Boxed) -> Kind),
            ("ellipse", Kind::Ellipse),
            ("diamond", Kind::Diamond),
        ] {
            let mut b = Board::new();
            for &(w, h) in sizes {
                // Width and roughness in tenths: the default, the roughest, and a smooth dash.
                for (width, roughness, dash) in [
                    (20, 10, Dash::Solid),
                    (40, 100, Dash::Solid),
                    (10, 0, Dash::Dashed),
                ] {
                    let n = u32::try_from(b.len()).unwrap();
                    let at = i32::try_from(n).unwrap() * 23;
                    let mut body = Boxed::new(Point::new(at - 111, 57 - at), Size::new(w, h));
                    body.fill = Fill::Colour {
                        colour: Colour::rgba(0xa5, 0xd8, 0xff, 0x80),
                        style,
                    };
                    body.label = Some(format!("{shape} {n}"));
                    let mut e = Element::new(
                        ElementId::new(&format!("e{n}")).unwrap(),
                        Seed::new(n + 1).unwrap(),
                        b.next_z().unwrap(),
                        kind(body),
                    );
                    (e.stroke.width, e.stroke.roughness, e.stroke.dash) = (width, roughness, dash);
                    b.insert(e).unwrap();
                }
            }
            out.push((format!("{style:?} {shape}"), b));
        }
    }
    out
}

/// Sides of either sign, under a unit of gap, and flat to a line or a dot.
const NEAR: &[(i32, i32)] = &[
    (300, 200),
    (-180, 240),
    (170, -90),
    (-60, -60),
    (3, 2),
    (150, 0),
    (0, -150),
    (0, 0),
];

/// Sides past 65,536 units, where ops no longer fit f32.
const FAR: &[(i32, i32)] = &[(70_000, 300), (-300, -70_001)];

/// Whether the full scene of `board` holds fill lines.
fn holds_fill_lines(board: &Board) -> bool {
    let framed = svg::frame_view(board, &Options::default(), None);
    framed.is_ok_and(sketched)
}

/// Whether any element of the framed scene holds a fill line set.
fn sketched(mut framed: svg::Framed) -> bool {
    let all = Rect::new(-1e12, -1e12, 1e12, 1e12);
    framed
        .scene_mut()
        .visible(all)
        .any(|v| v.geometry.rough.iter().any(|s| s.kind == SetKind::Sketch))
}

#[test]
fn every_fixture_exports_the_full_scene_s_svg() {
    let (mut drew, mut filled) = (0, 0);
    for (path, board) in fixtures() {
        drew += usize::from(same_svg(&path.display().to_string(), &board));
        filled += usize::from(holds_fill_lines(&board));
    }
    assert!(
        drew > 30 && filled > 3,
        "{drew} drew, {filled} with fill lines"
    );
}

#[test]
fn every_line_fill_exports_the_full_scene_s_svg() {
    for (name, board) in line_filled(NEAR).into_iter().chain(line_filled(FAR)) {
        assert!(holds_fill_lines(&board), "{name}: no fill lines");
        assert!(same_svg(&name, &board), "{name} drew nothing");
    }
}

#[test]
fn every_line_fill_draws_the_full_scene_s_pixels() {
    for (name, board) in line_filled(NEAR) {
        same_pixels(&name, &board, &Options::default());
    }
}

#[test]
fn a_png_reports_the_full_scene_s_stats() {
    let mut boards = line_filled(NEAR);
    boards.extend([
        ("hatched".to_owned(), hatched()),
        ("ink".to_owned(), ink()),
        ("three".to_owned(), three()),
        ("labels".to_owned(), fixture("export/labels.board")),
        ("hidden".to_owned(), fixture("boards/hidden/labels.board")),
    ]);
    let o = Options::default();
    for (name, board) in boards {
        let (bytes, stats) = from_full(&board, usize::MAX, usize::MAX);
        let stats = stats.unwrap();
        let at = |cap, nodes| png::pixmap(&board, 1, &o, cap, nodes, 0, &|| false).map(|r| r.1);
        let got = at(PNG_SVG_BYTES_MAX, PNG_NODES_MAX).unwrap();
        assert_eq!(got, stats, "{name}");
        // The caps hold the whole SVG to the byte and the node.
        assert!(at(bytes.len(), stats.nodes).is_ok(), "{name}: at both caps");
        for (cap, nodes) in [
            (bytes.len() - 1, stats.nodes),
            (bytes.len(), stats.nodes - 1),
        ] {
            let r = at(cap, nodes);
            assert!(
                matches!(r, Err(ExportError::TooLarge { .. })),
                "{name}: {r:?}"
            );
        }
    }
}

#[test]
fn the_export_frames_a_scene_without_fill_lines() {
    let framed = svg::frame(&hatched(), &Options::default()).unwrap();
    assert!(!sketched(framed), "the export's scene holds fill lines");
}
