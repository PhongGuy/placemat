//! Placemat desktop app: a GPUI shell over `placemat-core`.

#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::print_stdout, clippy::print_stderr, clippy::dbg_macro)
)]

pub mod app;
pub mod console;
pub mod crash;
pub mod export;
pub mod launch;
pub mod lifecycle;
pub mod main_view;
pub mod question;
pub mod recovery;
pub mod theme;
pub mod ui;
pub mod updates;
pub mod viewer;
