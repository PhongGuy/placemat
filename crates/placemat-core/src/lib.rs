//! Placemat's UI-free core: everything the desktop app does that needs no window.

#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::print_stdout, clippy::print_stderr, clippy::dbg_macro)
)]

pub mod board;
pub mod crash;
pub mod edit;
pub mod export;
pub mod font;
mod fsx;
pub mod kdl;
pub mod launch;
pub mod recovery;
pub mod scene;
mod state;
pub mod text;
pub mod update;
pub mod writes;
