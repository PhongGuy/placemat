//! The app's command line, read before GPUI starts so it works without a display.

pub use placemat_core::launch::{
    Launch, LaunchError, REOPEN_VAR, board_to_open, has_display, parse, usage,
};
