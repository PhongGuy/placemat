//! The app's command line, read before GPUI starts so it works without a display.

use std::ffi::OsString;

pub use placemat_core::launch::{Launch, LaunchError, parse, usage};

/// Whether a Wayland or X11 display is named, given an environment lookup.
pub fn has_display(var: impl Fn(&str) -> Option<OsString>) -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|v| var(v).is_some_and(|s| !s.is_empty()))
}
