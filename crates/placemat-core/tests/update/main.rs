//! The updater core: config, signature, manifest rules, check, download and install.
// Test helpers may panic on a broken fixture too; clippy's in-tests exemption covers only
// #[test] functions, not the helpers they call.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod check;
mod claim;
mod config;
mod download;
mod evaluate;
mod install;
mod install_kind;
mod notes;
mod notes_fetch;
mod notes_v040;
mod pending;
#[cfg(target_os = "linux")]
mod relaunch;
mod server;
mod signature;
mod support;
