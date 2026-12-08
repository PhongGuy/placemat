//! The wheel (zoom by notches, Shift to pan) and the pointer mapping into the select tool.

use gpui_kit::{AssetSource, Modifiers, MouseButton, MouseMoveEvent, ScrollDelta, point, px};
use placemat_app::ui::AppAssets;
use placemat_app::viewer::input::{Wheel, move_pointer, no_bind, tool_button, wheel, world_at};
use placemat_app::viewer::{TOOLS, board_bindings, main_bindings, tool_bindings, tool_label};
use placemat_core::edit::{Button, Pointer, ToolKind};
use placemat_core::scene::Camera;

fn zoom(w: Wheel) -> f64 {
    let Wheel::Zoom(f) = w else {
        panic!("not a zoom: {w:?}")
    };
    f
}

#[test]
fn a_notch_up_zooms_in_by_a_tenth_and_down_zooms_out() {
    assert!((zoom(wheel(ScrollDelta::Lines(point(0.0, 3.0)), false)) - 1.1).abs() < 1e-9);
    assert!((zoom(wheel(ScrollDelta::Lines(point(0.0, -3.0)), false)) - 1.0 / 1.1).abs() < 1e-9);
    assert!((zoom(wheel(ScrollDelta::Lines(point(0.0, 6.0)), false)) - 1.21).abs() < 1e-9);
}

#[test]
fn pixel_scrolls_count_sixty_pixels_a_notch() {
    assert!((zoom(wheel(ScrollDelta::Pixels(point(px(0.0), px(60.0))), false)) - 1.1).abs() < 1e-9);
    assert!((zoom(wheel(ScrollDelta::Pixels(point(px(0.0), px(0.0))), false)) - 1.0).abs() < 1e-9);
}

#[test]
fn shift_pans_by_the_pixel_delta() {
    assert_eq!(
        wheel(ScrollDelta::Lines(point(-3.0, 0.0)), true),
        Wheel::Pan(-60.0, 0.0)
    );
    assert_eq!(
        wheel(ScrollDelta::Pixels(point(px(5.0), px(7.0))), true),
        Wheel::Pan(5.0, 7.0)
    );
}

#[test]
fn world_at_undoes_the_canvas_offset_and_the_camera() {
    let camera = Camera::new((100.0, 50.0), 2.0);
    assert_eq!(world_at((30.0, 40.0), (10.0, 20.0), camera), (110.0, 60.0));
    assert_eq!(world_at((10.0, 20.0), (10.0, 20.0), camera), (100.0, 50.0));
}

#[test]
fn only_left_and_middle_reach_the_tool() {
    assert_eq!(tool_button(MouseButton::Left), Some(Button::Left));
    assert_eq!(tool_button(MouseButton::Middle), Some(Button::Middle));
    assert_eq!(tool_button(MouseButton::Right), None);
}

/// The tool's move for a pointer at window (30, 40) over a canvas at (10, 20).
fn moved_with(pressed: Option<MouseButton>) -> ((f64, f64), bool) {
    let event = MouseMoveEvent {
        position: point(px(30.0), px(40.0)),
        pressed_button: pressed,
        ..Default::default()
    };
    let Pointer::Move { at, held, .. } =
        move_pointer(&event, (10.0, 20.0), Camera::new((100.0, 50.0), 2.0))
    else {
        panic!("not a move")
    };
    (at, held)
}

#[test]
fn a_move_is_held_while_any_button_is_down_so_a_middle_pan_survives_it() {
    assert_eq!(moved_with(Some(MouseButton::Middle)), ((110.0, 60.0), true));
    assert_eq!(moved_with(Some(MouseButton::Left)), ((110.0, 60.0), true));
    assert_eq!(moved_with(None), ((110.0, 60.0), false));
}

#[test]
fn the_board_keys_dispatch_the_edit_actions() {
    let got: Vec<(&str, &str)> = board_bindings()
        .iter()
        .map(|(k, a)| (*k, a.name()))
        .collect();
    assert_eq!(
        got,
        [
            ("delete", "placemat::DeleteSelection"),
            ("backspace", "placemat::DeleteSelection"),
            ("secondary-z", "placemat::Undo"),
            ("secondary-shift-z", "placemat::Redo"),
            ("ctrl-y", "placemat::Redo"),
            ("escape", "placemat::Cancel"),
            ("enter", "placemat::EditSelection"),
            ("secondary-c", "placemat::CopySelection"),
            ("secondary-x", "placemat::CutSelection"),
            ("secondary-v", "placemat::Paste"),
            ("secondary-d", "placemat::DuplicateSelection"),
        ]
    );
}

#[test]
fn the_window_keys_dispatch_the_file_actions() {
    let got: Vec<(&str, &str)> = main_bindings()
        .iter()
        .map(|(k, a)| (*k, a.name()))
        .collect();
    assert_eq!(
        got,
        [
            ("secondary-0", "placemat::FitBoard"),
            ("secondary-o", "placemat::OpenBoard"),
            ("secondary-s", "placemat::SaveBoard"),
            ("secondary-n", "placemat::NewBoard"),
            ("secondary-shift-s", "placemat::SaveBoardAs"),
            ("secondary-q", "placemat::Quit"),
            ("secondary-e", "placemat::ExportSvg"),
            ("secondary-shift-e", "placemat::ExportPng"),
        ]
    );
}

#[test]
fn each_tool_is_bound_to_its_letter_and_digit() {
    let got: Vec<(&str, &str)> = tool_bindings()
        .iter()
        .map(|(k, a)| (*k, a.name()))
        .collect();
    assert_eq!(
        got,
        [
            ("v", "placemat::PickSelect"),
            ("1", "placemat::PickSelect"),
            ("r", "placemat::PickRect"),
            ("2", "placemat::PickRect"),
            ("d", "placemat::PickDiamond"),
            ("3", "placemat::PickDiamond"),
            ("o", "placemat::PickEllipse"),
            ("4", "placemat::PickEllipse"),
            ("a", "placemat::PickArrow"),
            ("5", "placemat::PickArrow"),
            ("l", "placemat::PickLine"),
            ("6", "placemat::PickLine"),
            ("t", "placemat::PickText"),
            ("7", "placemat::PickText"),
            ("p", "placemat::PickPen"),
            ("8", "placemat::PickPen"),
        ]
    );
}

#[test]
fn each_tooltip_names_the_keys_that_are_bound() {
    assert_eq!(tool_label(ToolKind::Select), "Select (V or 1)");
    assert_eq!(tool_label(ToolKind::Rect), "Rectangle (R or 2)");
    assert_eq!(tool_label(ToolKind::Diamond), "Diamond (D or 3)");
    assert_eq!(tool_label(ToolKind::Ellipse), "Ellipse (O or 4)");
    assert_eq!(tool_label(ToolKind::Arrow), "Arrow (A or 5)");
    assert_eq!(tool_label(ToolKind::Line), "Line (L or 6)");
    assert_eq!(tool_label(ToolKind::Text), "Text (T or 7)");
    assert_eq!(tool_label(ToolKind::Pen), "Pen (P or 8)");
}

#[test]
fn tool_keys_never_collide_with_the_board_keys() {
    let taken: Vec<&str> = main_bindings()
        .into_iter()
        .chain(board_bindings())
        .map(|(k, _)| k)
        .collect();
    for (key, _) in tool_bindings() {
        assert!(!taken.contains(&key), "{key} is bound twice");
    }
}

/// The modifiers with only the no-bind key of this platform held.
fn secondary() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers {
            platform: true,
            ..Default::default()
        }
    } else {
        Modifiers {
            control: true,
            ..Default::default()
        }
    }
}

#[test]
fn the_no_bind_key_is_cmd_on_macos_and_ctrl_elsewhere() {
    let ctrl = Modifiers {
        control: true,
        ..Default::default()
    };
    let cmd = Modifiers {
        platform: true,
        ..Default::default()
    };
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    assert_eq!(no_bind(ctrl), !cfg!(target_os = "macos"));
    assert_eq!(no_bind(cmd), cfg!(target_os = "macos"));
    assert!(!no_bind(shift));
    assert!(!no_bind(Modifiers::default()));
}

#[test]
fn a_move_carries_the_no_bind_key() {
    let at = |modifiers| MouseMoveEvent {
        position: point(px(30.0), px(40.0)),
        pressed_button: Some(MouseButton::Left),
        modifiers,
    };
    let camera = Camera::new((100.0, 50.0), 2.0);
    let flag = |e: &MouseMoveEvent| {
        let p = move_pointer(e, (10.0, 20.0), camera);
        let Pointer::Move { no_bind, .. } = p else {
            panic!("not a move: {p:?}")
        };
        no_bind
    };
    assert!(flag(&at(secondary())));
    assert!(!flag(&at(Modifiers::default())));
}

#[test]
fn every_tool_icon_loads_from_the_app_assets() {
    for tool in TOOLS {
        let path = tool.icon.path();
        assert!(
            matches!(AppAssets.load(&path), Ok(Some(_))),
            "{} has no icon at {path}",
            tool.id
        );
    }
}
