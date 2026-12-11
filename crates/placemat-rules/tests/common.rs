//! Helpers shared by the board rule tests.

use placemat_rules::RULE_SET;
use potluck_kind::{Blob, Change, Code, Role};

/// The path every board test pushes to.
pub const PATH: &str = "boards/plan.board";

/// Code, rule and detail of each finding for `bytes` pushed as a new board at `PATH`.
pub fn verdicts(bytes: &[u8]) -> Vec<(Code, &'static str, Option<String>)> {
    RULE_SET
        .check(&Change::history(PATH, Blob::Bytes(bytes), Role::Write))
        .into_iter()
        .map(|f| {
            assert_eq!(f.path(), PATH);
            (f.code(), f.rule(), f.detail().map(str::to_owned))
        })
        .collect()
}

/// Fails the test unless `bytes` raises no finding.
pub fn assert_passes(bytes: &[u8]) {
    let found = verdicts(bytes);
    assert!(
        found.is_empty(),
        "{:?}: {found:?}",
        String::from_utf8_lossy(bytes.get(..80).unwrap_or(bytes))
    );
}
