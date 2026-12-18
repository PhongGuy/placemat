//! The accessibility node each shape publishes carries the full label as its description
//! when the name cannot show all of it.

use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, VisualTestContext, WindowOptions};
use placemat_app::viewer::editor::BoardEditor;
use placemat_app::viewer::frame::{leaf_description, leaf_name};
use placemat_app::viewer::open::open_board;
use placemat_core::board::{
    Board, Boxed, Element, ElementId, Kind, Point, Seed, Size, ZKey, write,
};
use placemat_core::scene::{FixedAdvance, TextMeasure};

/// Two labelled boxes side by side: "m" with a two-line label, "o" with a one-line label.
fn two_boxes() -> Board {
    let mut board = Board::new();
    for (i, (id, label)) in [("m", "first line\nsecond line"), ("o", "just one line")]
        .into_iter()
        .enumerate()
    {
        let x = i32::try_from(i).unwrap() * 300;
        let id = ElementId::new(id).unwrap();
        board
            .insert(Element::new(
                id.clone(),
                Seed::new(1).unwrap(),
                ZKey::new(&format!("a{}", i + 1)).unwrap(),
                Kind::Rect(Boxed::new(Point::new(x, 0), Size::new(200, 100))),
            ))
            .unwrap();
        board.set_label(&id, Some(label.to_owned())).unwrap();
    }
    board
}

/// The `aria` map of the synthetic node whose label is `label`; panics when there is none.
fn aria_labelled<'a>(tree: &'a serde_json::Value, label: &str) -> &'a serde_json::Value {
    tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .find(|n| n["synthetic"] == true && n["aria"]["label"] == label)
        .map(|n| &n["aria"])
        .unwrap_or_else(|| panic!("no synthetic node labelled {label:?} in {tree:#}"))
}

#[gpui_kit::test]
fn a_multi_line_shape_carries_its_description_and_a_one_line_shape_none(cx: &mut TestAppContext) {
    cx.update(|cx| {
        placemat_app::theme::init_kit(cx);
        placemat_app::theme::install(cx);
        placemat_app::viewer::init(cx);
    });
    let board = two_boxes();
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("t.board");
    std::fs::write(&path, write(&board).unwrap()).unwrap();
    let measure: Arc<dyn TextMeasure> = Arc::new(FixedAdvance::new(0.6, 1.25));
    let opened = open_board(path, Arc::clone(&measure)).unwrap();
    let opening = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(|cx| BoardEditor::new(opened, measure, cx))
        })
    });
    cx.run_until_parked();
    let (win, _editor) = crate::ready(opening).unwrap();
    let mut vcx = VisualTestContext::from_window(win, cx);
    vcx.simulate_accessibility_activation();

    // The first frame takes up the active flag; the second builds the leaves into the tree.
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update_window(win, |_, w, cx| w.render_frame(cx))
            .unwrap();
    }
    let json = cx
        .update_window(win, |_, w, _| w.debug_a11y_tree_json())
        .unwrap()
        .expect("an active window captures its a11y tree");
    let tree: serde_json::Value = serde_json::from_str(&json).unwrap();

    let multi = board.get(&ElementId::new("m").unwrap()).unwrap();
    let described = leaf_description(multi).expect("a two-line label has a description");
    assert_eq!(
        aria_labelled(&tree, &leaf_name(multi))["description"],
        described.as_str()
    );

    let one = board.get(&ElementId::new("o").unwrap()).unwrap();
    assert!(
        aria_labelled(&tree, &leaf_name(one))
            .get("description")
            .is_none(),
        "a label the name shows whole publishes no description"
    );
}
