//! Placemat's push rules for team workspaces.
//!
//! [`RULE_SET`] is the `potluck_kind::RuleSet` a Potluck server loads for kind `placemat`:
//! it names the workspace marker, reads only `.board` files and judges their bytes.
//! The crate stands alone; it shares no code with the app or its core.

#![deny(missing_docs)]

use potluck_kind::{Blob, Change, Code, Finding, RuleSet, SeedFile};

mod header;
mod payload;
mod text;

/// The rule set for kind `placemat`.
pub const RULE_SET: &dyn RuleSet = &Placemat;

/// The largest board, in bytes, a push may carry.
pub const MAX_BOARD_BYTES: usize = 1 << 20;

/// The marker's first line before its version digits.
const MARKER_PREFIX: &[u8] = b"placemat-workspace version=";

/// A board's first line before its version digits.
const BOARD_PREFIX: &[u8] = b"placemat-board version=";

const BOARD_TOO_LARGE: &str = "board_too_large";
const BOARD_NOT_TEXT: &str = "board_not_text";
const BOARD_HEADER: &str = "board_header";
const BOARD_VERSION: &str = "board_version";
const ENCODED_PAYLOAD: &str = "encoded_payload";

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

    fn check(&self, change: &Change<'_>) -> Vec<Finding> {
        // Only the pushed side matters; size and text gate the header, so each ends the check.
        let path = change.path();
        if !self.reads(path) {
            return Vec::new();
        }
        let Some(new) = change.new_blob() else {
            return Vec::new();
        };
        let Blob::Bytes(bytes) = new else {
            return vec![Finding::new(Code::SecretValue, BOARD_TOO_LARGE, path)];
        };
        if bytes.len() > MAX_BOARD_BYTES {
            let finding = Finding::new(Code::SecretValue, BOARD_TOO_LARGE, path);
            return vec![finding.with_detail(&bytes.len().to_string())];
        }
        if let Some(at) = text::first_bad_byte(bytes) {
            let finding = Finding::new(Code::SecretValue, BOARD_NOT_TEXT, path);
            return vec![finding.with_detail(&at.to_string())];
        }
        // The loader parses the digits as a number, so leading zeros name the same version.
        let mut findings = match header::version(bytes, BOARD_PREFIX) {
            None => vec![Finding::new(Code::FormatUnsupported, BOARD_HEADER, path)],
            Some(digits) if digits.parse::<u32>() != Ok(1) => {
                let finding = Finding::new(Code::FormatUnsupported, BOARD_VERSION, path);
                vec![finding.with_detail(digits)]
            }
            Some(_) => Vec::new(),
        };
        // A payload is judged whatever the header says, so a bad header cannot hide one.
        if let Some(at) = payload::first(bytes) {
            let finding = Finding::new(Code::SecretValue, ENCODED_PAYLOAD, path);
            findings.push(finding.with_detail(&at.to_string()));
        }
        findings
    }

    fn seed(&self) -> Vec<SeedFile> {
        vec![SeedFile::new(
            "placemat.kdl",
            b"placemat-workspace version=1\n",
        )]
    }
}
