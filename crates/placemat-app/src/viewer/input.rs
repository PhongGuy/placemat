//! Input mappings: what one scroll event does to the camera, and how window pointer events
//! become the select tool's world-space pointers.

use gpui_kit::{Modifiers, MouseButton, MouseMoveEvent, ScrollDelta, px};
use placemat_core::edit::{Button, Pointer};
use placemat_core::scene::Camera;

/// The zoom factor of one wheel notch.
pub const NOTCH_ZOOM: f64 = 1.1;
/// The lines one wheel notch scrolls.
pub const LINES_PER_NOTCH: f32 = 3.0;
/// The pixels one scrolled line counts for.
pub const LINE_PX: f32 = 20.0;

/// What a wheel event does to the camera.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wheel {
    /// Scale the zoom by this factor about the cursor.
    Zoom(f64),
    /// Move the content by this screen-pixel delta.
    Pan(f64, f64),
}

/// Maps a scroll to a camera change: the vertical wheel zooms, one notch up by
/// `NOTCH_ZOOM`, and with Shift held the whole delta pans the content instead.
pub fn wheel(delta: ScrollDelta, shift: bool) -> Wheel {
    if shift {
        let d = delta.pixel_delta(px(LINE_PX));
        return Wheel::Pan(f64::from(f32::from(d.x)), f64::from(f32::from(d.y)));
    }
    // A pixel scroll counts a notch per notch's worth of lines, so both sources zoom alike.
    let notches = match delta {
        ScrollDelta::Lines(d) => d.y / LINES_PER_NOTCH,
        ScrollDelta::Pixels(d) => f32::from(d.y) / (LINES_PER_NOTCH * LINE_PX),
    };
    Wheel::Zoom(NOTCH_ZOOM.powf(f64::from(notches)))
}

/// The world point under a window position, given the canvas origin in window px.
pub fn world_at(position: (f64, f64), canvas_origin: (f64, f64), camera: Camera) -> (f64, f64) {
    camera.to_world((position.0 - canvas_origin.0, position.1 - canvas_origin.1))
}

/// The tool's button for a GPUI button; right and navigation buttons are not the tool's.
pub fn tool_button(b: MouseButton) -> Option<Button> {
    match b {
        MouseButton::Left => Some(Button::Left),
        MouseButton::Middle => Some(Button::Middle),
        MouseButton::Right | MouseButton::Navigate(_) => None,
    }
}

/// Whether `m` holds the no-bind key: Cmd on macOS, where Ctrl-click is a secondary click,
/// and Ctrl elsewhere. The same rule as GPUI's `Modifiers::secondary`, without its `&App`.
pub fn no_bind(m: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        m.platform
    } else {
        m.control
    }
}

/// The tool's move for a window pointer move over a canvas at `canvas_origin`. Any held
/// button keeps the gesture alive: `dragging()` reports the left button only, so a middle
/// pan would cancel on its first step.
pub fn move_pointer(event: &MouseMoveEvent, canvas_origin: (f64, f64), camera: Camera) -> Pointer {
    Pointer::Move {
        at: world_at(window_px(event.position), canvas_origin, camera),
        held: event.pressed_button.is_some(),
        shift: event.modifiers.shift,
        no_bind: no_bind(event.modifiers),
    }
}

/// A window position in f64 pixels.
pub(crate) fn window_px(p: gpui_kit::Point<gpui_kit::Pixels>) -> (f64, f64) {
    (f64::from(f32::from(p.x)), f64::from(f32::from(p.y)))
}
