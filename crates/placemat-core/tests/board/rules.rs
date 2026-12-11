//! placemat-rules keeps its own copy of the frozen header rule and the size cap; these tests
//! hold that copy to what this crate's loader, writer and fixtures do.

use std::path::Path;

use placemat_core::board::{Board, LIMITS, LoadError, VERSION, load, write};
use placemat_rules::{MAX_BOARD_BYTES, RULE_SET};
use potluck_kind::{Blob, Change, Role};

use crate::util::all_kinds_board;

/// Rule name and detail of each finding for `bytes` pushed as a new board.
fn rules_for(bytes: &[u8]) -> Vec<(&'static str, Option<String>)> {
    RULE_SET
        .check(&Change::history(
            "plan.board",
            Blob::Bytes(bytes),
            Role::Write,
        ))
        .iter()
        .map(|f| (f.rule(), f.detail().map(str::to_owned)))
        .collect()
}

/// A fixture under `tests/fixtures/boards/`, as bytes.
fn fixture_bytes(rel: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/boards")
        .join(rel);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn the_rules_cap_is_the_team_limit() {
    assert_eq!(MAX_BOARD_BYTES, LIMITS.team_bytes);
}

#[test]
fn every_canonical_board_passes() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/boards/canonical");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let found = rules_for(&std::fs::read(&path).unwrap());
        assert!(found.is_empty(), "{}: {found:?}", path.display());
        seen += 1;
    }
    assert!(seen >= 12, "only {seen} canonical fixtures");
}

#[test]
fn the_perf_boards_fall_either_side_of_the_cap() {
    let big = fixture_bytes("perf/grid-10000.board");
    assert_eq!(big.len(), 2_005_856);
    assert_eq!(
        rules_for(&big),
        [("board_too_large", Some("2005856".to_owned()))]
    );
    let small = rules_for(&fixture_bytes("perf/grid-1000.board"));
    assert!(small.is_empty(), "{small:?}");
}

#[test]
fn boards_the_loader_reads_as_other_versions_report_their_digits() {
    assert_eq!(
        rules_for(&fixture_bytes("readonly/newer.board")),
        [("board_version", Some("2".to_owned()))]
    );
    assert_eq!(
        rules_for(&fixture_bytes("v0/unknown.board")),
        [("board_version", Some("0".to_owned()))]
    );
}

#[test]
fn what_the_writer_writes_passes() {
    for board in [Board::new(), all_kinds_board()] {
        let text = write(&board).unwrap();
        assert!(load(text.as_bytes()).is_ok(), "{text}");
        let found = rules_for(text.as_bytes());
        assert!(found.is_empty(), "{found:?}\n{text}");
    }
}

// Over a body the loader cannot read, `load` falls back to its header sniff, so `Newer`
// appears exactly when the sniff matched a version above this build's.
// The loader's sniff takes no BOM and needs a terminator byte; the rules crate accepts both by
// design.
#[test]
fn the_header_rule_agrees_with_the_loader_sniff() {
    let unreadable = "\n\nw {\n    corner 0 = 1\n}\n";
    for head in [
        "placemat-board version=1",
        "placemat-board version=0",
        "placemat-board version=2",
        "placemat-board version=3 ",
        "placemat-board version=4\t",
        "placemat-board version=5\r",
        "placemat-board version=6;",
        "placemat-board version=7 shiny=#true",
        "placemat-board version=000000008",
        "placemat-board version=999999999",
        "placemat-board version=1234567890",
        "placemat-board version=2x",
        "placemat-board version=+2",
        "placemat-board version=",
        "placemat-board  version=2",
        "placemat-board version = 2",
        "placemat-board shiny=#true version=2",
        " placemat-board version=2",
        "// c\nplacemat-board version=2",
        "placemat-board /* c */ version=2",
        "Placemat-board version=2",
        "placemat-workspace version=2",
        "plan",
    ] {
        let bytes = format!("{head}{unreadable}");
        let found = rules_for(bytes.as_bytes());
        let matched = !found.iter().any(|(rule, _)| *rule == "board_header");
        let rules_version = matched.then(|| {
            found
                .iter()
                .find(|(rule, _)| *rule == "board_version")
                .map_or(1, |(_, d)| d.as_deref().unwrap().parse::<u32>().unwrap())
        });
        let newer = match load(bytes.as_bytes()) {
            Err(LoadError::Newer { found }) => Some(found),
            _ => None,
        };
        assert_eq!(newer, rules_version.filter(|v| *v > VERSION), "{head:?}");
    }
}

#[test]
fn a_canonical_board_behind_a_bom_loads_and_passes() {
    let plain = fixture_bytes("canonical/rect.board");
    let bommed = [b"\xef\xbb\xbf".as_slice(), plain.as_slice()].concat();
    assert_eq!(
        write(&load(&bommed).unwrap().board).unwrap(),
        write(&load(&plain).unwrap().board).unwrap()
    );
    let found = rules_for(&bommed);
    assert!(found.is_empty(), "{found:?}");
}
