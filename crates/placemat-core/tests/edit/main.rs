//! The edit integration suite. A new test file must be declared below, or it never runs.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod abandon;
mod arrow_tool;
mod batch;
mod batch_equivalence;
mod bind;
mod binding;
#[allow(dead_code)]
#[path = "../board/util.rs"]
mod board_util;
mod bound_handles;
mod clip_apply;
mod clip_bind;
mod clip_copy;
mod clip_paste;
mod create;
mod defaults;
mod delete;
mod document;
mod empty_text;
mod end_entries;
mod facing;
mod fill;
mod fit;
mod flip;
mod handles;
mod history;
mod insert;
mod memory;
mod mint;
mod new_element;
mod pen;
mod pen_draft;
mod pen_limits;
mod pen_research;
mod refused;
mod resize;
mod resizing;
mod set_text;
mod shapes;
mod style;
mod summary;
mod text_target;
mod text_tool;
mod tool;
mod translate_free;
#[allow(dead_code)]
mod util;
