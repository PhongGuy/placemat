//! The placemat-cli integration suite: each file beside this one is a module of this binary.
// Test helpers may panic on a broken fixture too; clippy's in-tests exemption covers only
// #[test] functions, not the helpers they call.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod cli;
mod completions;
mod export_bin;
mod export_guards;
mod export_names;
mod export_race;
mod export_rules;
mod export_warnings;
mod mcp_bin;
mod mcp_root;
mod start;
mod stderr;
mod subsystem;
mod target;
