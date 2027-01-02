//! What the canvas paints while a shape is pulled about, through the window's own events.

use gpui_kit::TestAppContext;
use placemat_core::board::{Anchor, Arrow, ArrowEnd, Colour, Dash, Kind, Point as At};

use super::replay::with;
use super::slot::{CROSS, boxed, cross_box};
use super::stage::Stage;
use super::*;

const RED: Colour = Colour::rgb(0xe0, 0x31, 0x31);
const GREEN: Colour = Colour::rgb(0x2f, 0x9e, 0x44);
const BLUE: Colour = Colour::rgb(0x19, 0x71, 0xc2);

fn inked(mut e: BoardItem, colour: Colour) -> BoardItem {
    e.stroke.colour = colour;
    e
}

/// An arrow from the middle of "a" to `to`.
fn spoke(name: &str, to: (i32, i32), dash: Dash) -> BoardItem {
    let mut e = boxed(name, (0, 0), (10, 10), None, 10);
    let hub = ArrowEnd::Bound {
        target: placemat_core::board::ElementId::new("a").unwrap(),
        anchor: Anchor::new(5000, 5000),
    };
    e.kind = Kind::Arrow(Arrow::new(hub, ArrowEnd::Free(At::new(to.0, to.1))));
    e.stroke.dash = dash;
    e
}

/// The colours a frame paints in, in order, repeats merged.
fn colours(frame: &Frame) -> Vec<&'static str> {
    let named = [(RED, "red"), (GREEN, "green"), (BLUE, "blue")];
    let name = |c: Rgba| {
        let shown = |of: Colour| {
            let themes = [Appearance::Light, Appearance::Dark];
            themes.map(|on| paint::rgba(of.shown(on))).contains(&c)
        };
        named.iter().find(|(of, _)| shown(*of)).unwrap().1
    };
    let mut out = Vec::new();
    for draw in &frame.draws {
        if let Draw::Path(_, c) | Draw::Dot(_, c) = draw {
            out.push(name(*c));
        }
    }
    out.dedup();
    out
}

/// The bytes GPUI uploads for a frame's paths, and the curve evaluations its shader then does.
fn uploaded(frame: Frame, scale: f64) -> (u64, f64) {
    let board = Board::new();
    let mut view = fitted(&Scene::outline(&board, &MEASURE));
    (view.viewport, view.scale) = (super::stage::STAGE, scale);
    let paths = frame.draws.into_iter().filter_map(|d| match d {
        Draw::Path(path, _) => Some(path),
        Draw::Dot(..) | Draw::Text(_) => None,
    });
    let binned = paths.map(|path| bin(path, view));
    binned.fold((0, 0.0), |(b, e), (bytes, evals)| (b + bytes, e + evals))
}

#[gpui_kit::test]
fn a_resized_box_and_its_arrow_paint_over_the_board(cx: &mut TestAppContext) {
    let board = with(
        Board::new(),
        [
            inked(boxed("a", (0, 0), (200, 200), None, 10), RED),
            inked(spoke("b", (700, 100), Dash::Solid), GREEN),
            inked(boxed("c", (300, -50), (200, 300), None, 10), BLUE),
        ],
    );
    let mut stage = Stage::open(cx, &board, 2.0, 1.0, (300.0, 100.0));
    let still = stage.frame();
    assert_eq!(colours(&still), ["red", "green", "blue"]);
    // An unfilled box is picked by its border.
    stage.click((200.0, 160.0));
    let from = stage.corner_of("a");
    stage.press(from);
    stage.drag((from.0 + 40.0, from.1 + 25.0));
    let pulled = stage.frame();
    assert_eq!(colours(&pulled), ["blue", "green", "red"]);
    assert_eq!(
        pulled.outlines.len(),
        1,
        "one outline, around the drawn box"
    );
    stage.release((from.0 + 40.0, from.1 + 25.0));
    let after = stage.frame();
    assert_eq!(colours(&after), ["red", "green", "blue"]);
}

#[gpui_kit::test]
fn a_large_box_pulled_far_in_uploads_what_is_on_the_canvas(cx: &mut TestAppContext) {
    let mut stage = Stage::open(cx, &cross_box(), 2.0, 30.0, (1995.0, 1995.0));
    stage.click((1990.0, 1992.0));
    let from = stage.corner_of("c");
    stage.press(from);
    stage.drag((from.0 - 3.0, from.1 - 2.0));
    let frame = stage.frame();
    assert!(stage.read(|e| e.tools().resizing().is_some()));
    let (bytes, _) = uploaded(frame, 2.0);
    assert!((1..1 << 20).contains(&bytes), "{bytes} bytes");
}

/// Every path of a frame with its colour, in the order they paint.
fn marks(frame: &Frame) -> Vec<String> {
    let paths = frame.draws.iter().filter_map(|d| match d {
        Draw::Path(path, colour) => Some(format!("{path:?} {colour:?}")),
        Draw::Dot(..) | Draw::Text(_) => None,
    });
    paths.collect()
}

/// A cut box pulled over another one, with an arrow bound to it, through the outlines and cuts the
/// board's own shapes left behind.
#[gpui_kit::test]
fn a_pulled_shape_paints_the_paths_it_paints_once_let_go(cx: &mut TestAppContext) {
    // Bound near the corner, so the arrow is short.
    let mut follows = spoke("b", (2100, 2030), Dash::Dashed);
    if let Kind::Arrow(a) = &mut follows.kind
        && let ArrowEnd::Bound { anchor, .. } = &mut a.from
    {
        *anchor = Anchor::new(9900, 9900);
    }
    let board = with(
        Board::new(),
        [
            boxed("A", (1880, 1800), (90, 60), CROSS, 20),
            boxed("a", (-2100, -2050), (4100, 4000), CROSS, 10),
            follows,
            boxed("c", (2040, 1860), (90, 60), None, 10),
        ],
    );
    // Its corner sits near the middle, and it is large enough far in to paint as a cut.
    let mut stage = Stage::open(cx, &board, 2.0, 3.0, (1990.0, 1940.0));
    let from = stage.corner_of("a");
    stage.click((from.0 - 15.0, from.1 - 60.0));
    stage.press(from);
    for step in [10.0, 20.0, 30.0] {
        let to = (from.0 - step, from.1 - step / 2.0);
        stage.drag(to);
        // A still pointer keeps the board's outlines and cuts settled under the previews.
        stage.frame();
    }
    let held = marks(&stage.frame());
    assert!(stage.read(|e| e.tools().resizing().is_some()));
    stage.release((from.0 - 30.0, from.1 - 15.0));
    // A preview is stroked in place, as a new board is; a held outline may be cut into other curves.
    stage.read(|e| e.kept().outlines.replace(OutlineCache::default()));
    let after = marks(&stage.frame());
    assert_eq!((held.len(), after.len()), (7, 7), "every shape paints");
    // Over the other two shapes: the arrow's line and head, then the box's fill and outline.
    for (n, mark) in held[3..].iter().enumerate() {
        assert!(
            after.contains(mark),
            "path {n} over the board is not the board's"
        );
    }
}

/// Every arrow bound to a moved shape is drawn afresh; together with the board they stay within
/// what one frame may upload, and the frame says that it cut some.
#[gpui_kit::test]
fn thousands_of_following_arrows_fit_the_frame(cx: &mut TestAppContext) {
    let spokes = (0..3500).map(|i| {
        let turn = f64::from(i) / 3500.0 * std::f64::consts::TAU;
        let to = ((turn.cos() * 2000.0) as i32, (turn.sin() * 2000.0) as i32);
        spoke(&format!("A{i:05}"), to, Dash::Dotted)
    });
    let hub = boxed("a", (-150, -150), (300, 300), CROSS, 10);
    let board = with(with(Board::new(), [hub]), spokes);
    let mut stage = Stage::open(cx, &board, 2.0, 0.18, (0.0, 0.0));
    stage.click((60.0, 60.0));
    stage.press((60.0, 60.0));
    stage.drag((160.0, 110.0));
    let frame = stage.frame();
    let hub = placemat_core::board::ElementId::new("a").unwrap();
    let held = |e: &BoardEditor| e.document().selection().contains(&hub);
    let moved = stage.read(|e| e.tools().preview().is_some() && held(e));
    assert!(moved, "the hub is on the move");
    let (bytes, evals) = uploaded(frame, 2.0);
    assert!(bytes <= PATH_BYTES_MAX, "{bytes} bytes");
    let most = (SHADE_MAX + SHADE_SOLO_MAX) as f64;
    assert!((1.0..=most).contains(&evals), "{evals} evaluations");
    assert!(
        stage.read(|e| e.kept().budget_hit.get()),
        "a frame that cuts its previews says so"
    );
}

/// How many label lines a frame paints.
fn lines(frame: &Frame) -> usize {
    let text = |d: &&Draw| matches!(d, Draw::Text(_));
    frame.draws.iter().filter(text).count()
}

#[gpui_kit::test]
fn labels_stay_on_what_a_gesture_pulls_about(cx: &mut TestAppContext) {
    let mut hub = boxed("a", (0, 0), (300, 200), CROSS, 10);
    if let Kind::Rect(b) = &mut hub.kind {
        b.label = Some("Orders".to_owned());
    }
    let mut follows = spoke("b", (800, 100), Dash::Solid);
    if let Kind::Arrow(a) = &mut follows.kind {
        a.label = Some("places".to_owned());
    }
    let board = with(Board::new(), [hub, follows]);
    let mut stage = Stage::open(cx, &board, 2.0, 1.0, (400.0, 100.0));
    assert_eq!(lines(&stage.frame()), 2, "both at rest");
    stage.click((40.0, 40.0));
    let from = stage.corner_of("a");
    stage.press(from);
    stage.drag((from.0 + 50.0, from.1 + 30.0));
    assert_eq!(lines(&stage.frame()), 2, "both during a resize");
    stage.release((from.0 + 50.0, from.1 + 30.0));
    stage.press((40.0, 40.0));
    stage.drag((90.0, 90.0));
    assert!(stage.read(|e| e.tools().preview().is_some()));
    assert_eq!(lines(&stage.frame()), 2, "both during a move");
}

/// The test window's text system paints an emoji 1.2 em wide while the scene lays it out 0.6 em
/// wide, so the two widths differ as they do for a script painted in a fallback font. Far in,
/// the painted size stops at its cap while the shape goes on growing.
#[gpui_kit::test]
fn a_label_painted_at_another_width_sits_on_its_shapes_centre(cx: &mut TestAppContext) {
    let mut e = boxed("a", (0, 0), (200, 100), None, 10);
    if let Kind::Rect(b) = &mut e.kind {
        b.label = Some("\u{1F600}\u{1F600}\u{1F600}\nab".to_owned());
    }
    let board = with(Board::new(), [e]);
    for zoom in [1.0, 20.0] {
        let mut stage = Stage::open(cx, &board, 1.0, zoom, (100.0, 50.0));
        let frame = stage.frame();
        let middles: Vec<f32> = frame
            .draws
            .iter()
            .filter_map(|d| match d {
                Draw::Text(t) => Some(f32::from(t.origin.x + t.layout.width / 2.0)),
                Draw::Path(..) | Draw::Dot(..) => None,
            })
            .collect();
        assert_eq!(middles.len(), 2, "both lines paint at zoom {zoom}");
        let centre = super::stage::STAGE.0 as f32 / 2.0;
        for x in middles {
            assert!(
                (x - centre).abs() < 0.01,
                "a line's middle at {x}, the shape's at {centre}, zoom {zoom}"
            );
        }
    }
}

#[gpui_kit::test]
fn a_row_of_blanks_paints_nothing_and_keeps_its_place(cx: &mut TestAppContext) {
    // The tops of the painted lines of a label in a box it fits, at 25 px a line.
    let mut tops = |label: &str| -> Vec<f32> {
        let mut e = boxed("a", (0, 0), (200, 200), None, 10);
        if let Kind::Rect(b) = &mut e.kind {
            b.label = Some(label.to_owned());
        }
        let mut stage = Stage::open(cx, &with(Board::new(), [e]), 1.0, 1.0, (100.0, 100.0));
        let frame = stage.frame();
        let top = |d: &Draw| match d {
            Draw::Text(t) => Some(f32::from(t.origin.y)),
            Draw::Path(..) | Draw::Dot(..) => None,
        };
        frame.draws.iter().filter_map(top).collect()
    };
    for blank in ["", " ", " \u{A0}\u{3000}"] {
        let got = tops(&format!("ab\n{blank}\ncd"));
        assert_eq!(got.len(), 2, "{blank:?} shapes nothing");
        assert!((got[1] - got[0] - 50.0).abs() < 0.01, "{blank:?}: {got:?}");
    }
    assert_eq!(
        tops("ab\n\u{1680}\ncd").len(),
        3,
        "an ogham space has a glyph"
    );
}

/// A row of a left-to-right label reaches the text system as its own text and nothing else, so
/// it is laid out as that text is.
#[gpui_kit::test]
fn a_left_to_right_label_is_shaped_from_its_rows_alone(cx: &mut TestAppContext) {
    let mut e = boxed("a", (0, 0), (100, 200), None, 10);
    if let Kind::Rect(b) = &mut e.kind {
        b.label = Some("Payment gateway\n12 + 30".to_owned());
    }
    let board = with(Board::new(), [e]);
    let frame = Stage::open(cx, &board, 1.0, 1.0, (50.0, 100.0)).frame();
    let drawn: Vec<&TextLine> = frame
        .draws
        .iter()
        .filter_map(|d| match d {
            Draw::Text(t) => Some(&**t),
            Draw::Path(..) | Draw::Dot(..) => None,
        })
        .collect();
    let rows = ["Payment", "gateway", "12 + 30"];
    assert_eq!(drawn.len(), rows.len(), "each row is drawn");
    let system = cx.update(|cx| gpui_kit::WindowTextSystem::new(Arc::clone(cx.text_system())));
    for (line, row) in drawn.into_iter().zip(rows) {
        let run = TextRun {
            len: row.len(),
            font: font(HAND_FACE),
            ..TextRun::default()
        };
        let raster = line.layout.font_size;
        let shaped = system.shape_line(row.into(), raster, &[run], None);
        let same = glyphs::scaled(&shaped, 20.0);
        assert_eq!(
            (line.layout.len, line.layout.width),
            (row.len(), same.width),
            "{row}"
        );
        let glyphs = |l: &LineLayout| -> Vec<_> {
            let all = l.runs.iter().flat_map(|r| &r.glyphs);
            all.map(|g| (g.id, g.index, g.position)).collect()
        };
        assert_eq!(glyphs(&line.layout), glyphs(&same), "{row}");
    }
}
