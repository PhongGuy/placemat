//! The rule set's fixed answers: kind, contract version, formats, the paths it reads, the seed.

use placemat_rules::{MAX_BOARD_BYTES, RULE_SET};
use potluck_kind::{Blob, Change, RULES_ABI, Role};

#[test]
fn placemat_states_its_contract() {
    assert_eq!(
        (
            RULE_SET.kind(),
            RULE_SET.abi(),
            RULE_SET.formats(),
            RULE_SET.format_file()
        ),
        ("placemat", 1, &["1"] as &[&str], "placemat.kdl")
    );
    assert_eq!(MAX_BOARD_BYTES, 1 << 20);
}

#[test]
fn the_abi_literal_is_the_pinned_contract_version() {
    assert_eq!(RULE_SET.abi(), RULES_ABI);
}

#[test]
fn no_path_is_refused_by_name() {
    for path in ["a.board", ".env", "placemat.kdl", "", "/", "x/y.BOARD"] {
        assert_eq!(RULE_SET.path_rule(path), None, "{path:?}");
    }
}

#[test]
fn reads_only_board_basenames_in_any_case() {
    for path in [
        "a.board",
        "A.BOARD",
        "boards/x.Board",
        "deep/er/plan.board",
        ".board",
        "x.y.board",
        "weird.board/inner.board",
    ] {
        assert!(RULE_SET.reads(path), "{path:?}");
    }
    for path in [
        "",
        "/",
        "board",
        "a.boardx",
        "a.board/",
        "a.board.bak",
        "a.boar",
        "boards.board/x.kdl",
        "placemat.kdl",
        "a_board",
        "notes.md",
    ] {
        assert!(!RULE_SET.reads(path), "{path:?}");
    }
}

#[test]
fn a_path_it_does_not_read_is_never_judged() {
    let junk: &[u8] = b"\xff\x00 not a board";
    for path in ["notes.md", "placemat.kdl", "a.board.bak"] {
        let bytes = Change::history(path, Blob::Bytes(junk), Role::Write);
        assert!(RULE_SET.check(&bytes).is_empty(), "{path}");
        let large = Change::history(path, Blob::TooLarge, Role::Write);
        assert!(RULE_SET.check(&large).is_empty(), "{path}");
    }
}

#[test]
fn the_seed_is_one_marker_the_detector_accepts() {
    let seed = RULE_SET.seed();
    assert_eq!(seed.len(), 1);
    assert_eq!(seed[0].path(), "placemat.kdl");
    assert_eq!(seed[0].bytes(), b"placemat-workspace version=1\n");
    assert_eq!(
        RULE_SET.detect_format(seed[0].bytes()).as_deref(),
        Some("1")
    );
    assert!(RULE_SET.formats().contains(&"1"));
}
