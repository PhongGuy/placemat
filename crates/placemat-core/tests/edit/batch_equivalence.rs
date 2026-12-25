//! Random edits through `Batch` and through `Document` leave byte-identical boards.

use placemat_core::board::{
    Anchor, Board, Colour, Element, ElementId, FillStyle, Kind, Path, Point, Size, Text, write,
};
use placemat_core::edit::{Edit, FillSet, Geometry, LineEnd, StylePatch};
use proptest::collection::vec;
use proptest::prelude::{
    Just, ProptestConfig, Strategy, any, prop_assert_eq, prop_oneof, proptest,
};
use proptest::sample::{select, subsequence};

use crate::batch::{batch, boxed};
use crate::util::{STUB, arrow, board_of, bound, doc, el, free, id, rect};

/// Every id an edit may name: the start board's, two an insert may add, and one never there.
const POOL: [&str; 11] = ["a", "b", "c", "t", "x", "y", "z", "l", "n0", "n1", "gone"];

/// Boxes stored with positive and negative sides, a text, a line, and arrows bound to boxes,
/// to the text and at both ends, so every edit has a binding to free, keep or mirror.
fn start() -> Board {
    let mut a = boxed((0, 0), (200, 100));
    a.label = Some("Alpha".to_owned());
    let line = Path::new(
        Point::new(0, 600),
        vec![Point::new(0, 0), Point::new(900, 300)],
    );
    board_of(vec![
        el("a", "a1", Kind::Rect(a)),
        el("b", "a2", Kind::Rect(boxed((600, 100), (-200, -100)))),
        el("c", "a3", Kind::Ellipse(boxed((0, 400), (200, -100)))),
        el(
            "t",
            "a4",
            Kind::Text(Text::new(Point::new(400, 400), "note".to_owned())),
        ),
        arrow(
            "x",
            "a5",
            bound("a", 10_000, 5_000),
            bound("b", 2_500, 7_000),
        ),
        arrow("y", "a6", bound("b", 1_000, 0), free(900, 50)),
        arrow("z", "a7", bound("t", 5_000, 0), bound("c", 0, 2_000)),
        el("l", "a8", Kind::Line(line)),
    ])
}

fn pool_id() -> impl Strategy<Value = &'static str> {
    select(POOL.to_vec())
}

fn pool_ids() -> impl Strategy<Value = Vec<&'static str>> {
    subsequence(POOL.to_vec(), 0..=4)
}

fn coord() -> impl Strategy<Value = i32> {
    -300..=300i32
}

fn line_end() -> impl Strategy<Value = LineEnd> {
    prop_oneof![Just(LineEnd::Start), Just(LineEnd::End)]
}

fn anchor() -> impl Strategy<Value = Anchor> {
    (0..=10_000u16, 0..=10_000u16).prop_map(|(x, y)| Anchor::new(x, y))
}

fn ids_of(list: Vec<&str>) -> Vec<ElementId> {
    list.into_iter().map(id).collect()
}

/// A new box or a new arrow, under an id that may already be taken and bound to a target that
/// may be missing or unbindable, so refused inserts are compared too.
fn new_element() -> impl Strategy<Value = Element> {
    let name = select(vec!["n0", "n1", "a"]);
    prop_oneof![
        (name.clone(), coord(), coord()).prop_map(|(n, x, y)| rect(n, "b1", x, y)),
        (name, pool_id(), anchor(), coord(), coord()).prop_map(|(n, t, a, x, y)| arrow(
            n,
            "b2",
            bound(t, a.x, a.y),
            free(x, y)
        )),
    ]
}

fn patch() -> impl Strategy<Value = StylePatch> {
    // A width past the format's range now and then: the board refuses it part way through the
    // write, so the rollback is compared too.
    let width = prop_oneof![9 => 1..=60u16, 1 => Just(1_001u16)];
    (0..4u8, width, any::<u8>()).prop_map(|(field, width, shade)| {
        let mut p = StylePatch::default();
        match field {
            0 => p.width = Some(width),
            1 => p.stroke_colour = Some(Colour::rgb(shade, 0x71, 0xc2)),
            2 => p.fill = Some(FillSet::None),
            _ => {
                p.fill = Some(FillSet::Colour {
                    colour: Colour::rgb(0xff, 0xc9, shade),
                    style_if_unfilled: FillStyle::Hachure,
                });
            }
        }
        p
    })
}

fn geometry() -> impl Strategy<Value = Geometry> {
    prop_oneof![
        (coord(), coord(), coord(), coord()).prop_map(|(x, y, w, h)| Geometry::Box {
            at: Point::new(x, y),
            size: Size::new(w, h),
        }),
        (line_end(), coord(), coord()).prop_map(|(end, x, y)| Geometry::End {
            end,
            to: Point::new(x * 10, y * 10),
        }),
        (line_end(), pool_id(), anchor()).prop_map(|(end, t, anchor)| Geometry::Bind {
            end,
            target: id(t),
            anchor,
        }),
    ]
}

fn edit() -> impl Strategy<Value = Edit> {
    // A move past the coordinate range now and then, so a refused move is compared too.
    let offset = prop_oneof![9 => coord(), 1 => Just(1i32 << 24)];
    let typed = select(vec!["", " ", "hi", "two\r\nlines", "Alpha", "note"]);
    prop_oneof![
        (pool_ids(), offset, coord()).prop_map(|(ids, dx, dy)| Edit::Translate {
            ids: ids_of(ids),
            dx,
            dy,
        }),
        pool_ids().prop_map(|ids| Edit::Delete { ids: ids_of(ids) }),
        vec(new_element(), 1..=2).prop_map(|elements| Edit::Insert { elements }),
        (pool_id(), geometry()).prop_map(|(i, geometry)| Edit::Resize {
            id: id(i),
            geometry,
        }),
        (pool_ids(), patch()).prop_map(|(ids, patch)| Edit::Style {
            ids: ids_of(ids),
            patch,
        }),
        (pool_id(), typed).prop_map(|(i, text)| Edit::SetText {
            id: id(i),
            text: text.to_owned(),
        }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn a_batch_and_a_document_write_the_same_board_after_every_edit(
        edits in vec(edit(), 1..=24),
    ) {
        let board = start();
        let (mut b, mut d) = (batch(&board), doc(&board));
        for e in edits {
            let (from_batch, from_doc) = (b.apply(e.clone(), &STUB), d.apply(e.clone(), &STUB));
            // The same verdict: changed, unchanged, or refused for the same reason.
            prop_assert_eq!(format!("{from_batch:?}"), format!("{from_doc:?}"), "{:?}", e);
            prop_assert_eq!(write(b.board()).unwrap(), write(d.board()).unwrap(), "{:?}", e);
        }
        prop_assert_eq!(write(&b.into_board()).unwrap(), write(d.board()).unwrap());
    }
}
