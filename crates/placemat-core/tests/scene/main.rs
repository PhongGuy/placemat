//! The scene integration suite: one binary, one module per concern. A new file must be declared
//! below, or it never runs.
// Helpers may panic on a broken fixture; clippy's in-tests exemption covers #[test] fns only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code)]
#[path = "../board/util.rs"]
mod board_util;
#[allow(dead_code)]
#[path = "../board/boardgen.rs"]
mod boardgen;
mod bounds;
mod cull;
mod dependents;
mod draft;
mod extreme;
mod fill;
mod golden;
mod hit;
mod layout;
mod many;
mod margin;
mod outline;
mod perf;
mod preview;
mod settle;
mod style;
mod util;
mod view;
#[allow(dead_code)]
#[path = "../export/worst.rs"]
mod worst;
mod wrap;
