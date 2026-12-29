//! The recovery suite: copies of unsaved boards. A new test file must be declared below, or it
//! never runs.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod adopt;
#[allow(dead_code)]
#[path = "../board/util.rs"]
mod board_util;
mod clear;
mod copy;
mod finish;
mod folder;
mod kill;
mod leftovers;
mod replace;
mod restore;
mod scan;
mod times;
mod util;
