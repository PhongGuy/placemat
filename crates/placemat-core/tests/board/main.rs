//! The board integration suite.
//!
//! Each file beside this one is a module of this single binary, so the
//! suite links once. A new test file must be declared below, or it never runs.
// Test helpers may panic on a broken fixture too; clippy's in-tests exemption covers only
// #[test] functions, not the helpers they call.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod boardgen;
#[cfg(unix)]
mod crash;
mod disk;
mod edit;
mod ends;
mod fixtures;
mod guarded;
mod load;
mod merge_lab;
mod model;
mod newer;
mod next_z;
mod open;
mod order;
mod precedence;
mod read_bytes;
mod repair;
mod reserved;
mod revision;
mod rng;
mod rules;
mod save;
mod shown;
mod sniff;
mod text_caps;
mod unknown;
mod util;
mod v0;
mod words;
mod write;
