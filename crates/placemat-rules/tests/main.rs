//! The placemat-rules integration suite.
//!
//! Each file beside this one is a module of this single binary, so the
//! suite links once. A new test file must be declared below, or it never runs.

// Test helpers panic by design; a failed unwrap or assert there is a failed test.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::missing_assert_message
)]

mod board;
mod common;
mod contract;
mod marker;
mod payload;
mod robust;
