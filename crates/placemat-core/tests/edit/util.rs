//! Builders shared by the edit tests.

use placemat_core::board::{
    Anchor, Arrow, ArrowEnd, Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind,
    Point, Seed, Size, ZKey, load, write,
};
use placemat_core::edit::{Document, Selection};
use placemat_core::scene::{FixedAdvance, Scene};

pub const STUB: FixedAdvance = FixedAdvance::new(0.5, 1.25);

pub fn id(s: &str) -> ElementId {
    ElementId::new(s).unwrap()
}

pub fn el(i: &str, z_key: &str, kind: Kind) -> Element {
    Element::new(
        id(i),
        Seed::new(1).unwrap(),
        ZKey::new(z_key).unwrap(),
        kind,
    )
}

pub fn rect(i: &str, z_key: &str, x: i32, y: i32) -> Element {
    el(
        i,
        z_key,
        Kind::Rect(Boxed::new(Point::new(x, y), Size::new(200, 100))),
    )
}

pub fn filled(i: &str, z_key: &str, x: i32, y: i32) -> Element {
    let mut b = Boxed::new(Point::new(x, y), Size::new(200, 100));
    b.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Solid,
    };
    el(i, z_key, Kind::Rect(b))
}

pub fn bound(target: &str, ax: u16, ay: u16) -> ArrowEnd {
    ArrowEnd::Bound {
        target: id(target),
        anchor: Anchor::new(ax, ay),
    }
}

pub fn free(x: i32, y: i32) -> ArrowEnd {
    ArrowEnd::Free(Point::new(x, y))
}

pub fn arrow(i: &str, z_key: &str, from: ArrowEnd, to: ArrowEnd) -> Element {
    el(i, z_key, Kind::Arrow(Arrow::new(from, to)))
}

pub fn board_of(elements: Vec<Element>) -> Board {
    let mut b = Board::new();
    for e in elements {
        b.insert(e).unwrap();
    }
    b
}

/// A document over `board` as the loader would hand it over: written, then loaded.
pub fn doc(board: &Board) -> Document {
    doc_from_text(&write(board).unwrap())
}

pub fn doc_from_text(text: &str) -> Document {
    let loaded = load(text.as_bytes()).unwrap();
    let scene = Scene::build(&loaded.board, &STUB);
    Document::new(loaded, scene)
}

pub fn text(d: &Document) -> String {
    write(d.board()).unwrap()
}

pub fn sel(list: &[&str]) -> Selection {
    list.iter().map(|s| id(s)).collect()
}

/// `board` with the first `from` inside element `id`'s block replaced by `to`. The block starts
/// at the unindented line naming `id` and ends at the next unindented `}`.
pub fn in_block(board: &str, id: &str, from: &str, to: &str) -> String {
    let name = format!("\"{id}\"");
    let mut start = None;
    let mut offset = 0;
    for line in board.split_inclusive('\n') {
        if !line.starts_with(' ') && line.contains(&name) {
            start = Some(offset);
            break;
        }
        offset += line.len();
    }
    let start = start.unwrap_or_else(|| panic!("no block for {id}"));
    let len = board[start..]
        .find("\n}")
        .unwrap_or_else(|| panic!("the block of {id} never closes"));
    let at = start
        + board[start..start + len]
            .find(from)
            .unwrap_or_else(|| panic!("{from:?} is not in the block of {id}"));
    format!("{}{to}{}", &board[..at], &board[at + from.len()..])
}

/// The `(before, after)` line pairs that differ between two texts of equal line count.
pub fn changed_lines<'a>(before: &'a str, after: &'a str) -> Vec<(&'a str, &'a str)> {
    assert_eq!(
        before.lines().count(),
        after.lines().count(),
        "the line count changed"
    );
    before
        .lines()
        .zip(after.lines())
        .filter(|(b, a)| b != a)
        .collect()
}
