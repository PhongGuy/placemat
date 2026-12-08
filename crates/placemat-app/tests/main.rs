//! The placemat-app integration suite.
//!
//! Each file beside this one is a module of this single binary, so the
//! suite links once. A new test file must be declared below, or it never runs.
// Test helpers may panic on a broken fixture too; clippy's in-tests exemption covers only
// #[test] functions, not the helpers they call.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod clipboard;
mod clipboard_editor;
mod export;
mod faces;
mod frame;
mod glyphs;
mod input;
mod launch_args;
mod lifecycle;
mod notice;
mod open;
mod paint;
mod repaint;
mod text_edit;
mod text_session;
mod update_launch;
mod update_model;
mod update_quit;
mod update_text;
mod window;
