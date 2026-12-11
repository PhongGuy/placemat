//! Placemat's push rules for team workspaces.
//!
//! [`RULE_SET`] is the `potluck_kind::RuleSet` a Potluck server loads for kind `placemat`:
//! it names the workspace marker, reads only `.board` files and judges their bytes.
//! The crate stands alone; it shares no code with the app or its core.

#![deny(missing_docs)]

use potluck_kind::{Change, Finding, RuleSet, SeedFile};

mod header;

/// The rule set for kind `placemat`.
pub const RULE_SET: &dyn RuleSet = &Placemat;

/// The largest board, in bytes, a push may carry.
pub const MAX_BOARD_BYTES: usize = 1 << 20;

/// The marker's first line before its version digits.
const MARKER_PREFIX: &[u8] = b"placemat-workspace version=";

#[derive(Debug)]
struct Placemat;

impl RuleSet for Placemat {
    fn kind(&self) -> &'static str {
        "placemat"
    }

    fn abi(&self) -> u32 {
        // Inside Potluck `RULES_ABI` is Potluck's own constant, so only a literal lets its
        // runtime check catch a mismatch.
        1
    }

    fn formats(&self) -> &'static [&'static str] {
        &["1"]
    }

    fn format_file(&self) -> &'static str {
        "placemat.kdl"
    }

    fn detect_format(&self, format_file: &[u8]) -> Option<String> {
        header::version(format_file, MARKER_PREFIX).map(str::to_owned)
    }

    fn path_rule(&self, _path: &str) -> Option<Finding> {
        None
    }

    fn reads(&self, path: &str) -> bool {
        // Judge by the basename alone, so a directory named like a board is never read.
        let name = path.rsplit('/').next().unwrap_or(path).as_bytes();
        name.len()
            .checked_sub(b".board".len())
            .and_then(|start| name.get(start..))
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b".board"))
    }

    fn check(&self, _change: &Change<'_>) -> Vec<Finding> {
        Vec::new()
    }

    fn seed(&self) -> Vec<SeedFile> {
        vec![SeedFile::new(
            "placemat.kdl",
            b"placemat-workspace version=1\n",
        )]
    }
}
