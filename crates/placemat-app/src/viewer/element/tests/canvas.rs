//! What the canvas paints while a shape is pulled about, through the window's own events.

use gpui_kit::TestAppContext;
use placemat_core::board::{Anchor, Arrow, ArrowEnd, Colour, Dash, Kind, Point as At};

use super::replay::with;
use super::slot::boxed;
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
