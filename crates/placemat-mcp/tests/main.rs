//! The placemat-mcp integration suite: each file beside this one is a module of this binary.
// Test helpers may panic on a broken fixture too, and assert without a message; clippy's
// in-tests exemption covers only #[test] functions, not the helpers they call.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::missing_assert_message
)]

mod common;
mod confine;
#[cfg(unix)]
mod create;
#[cfg(unix)]
mod create_queue;
#[cfg(unix)]
mod edit;
#[cfg(unix)]
mod edit_commit;
#[cfg(unix)]
mod edit_limits;
#[cfg(unix)]
mod edit_warnings;
mod idle;
mod list;
mod pages;
mod queue;
mod read;
mod render;
#[cfg(windows)]
mod swap;
mod tools;
