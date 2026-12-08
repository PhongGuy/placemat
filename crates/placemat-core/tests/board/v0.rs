//! Version 0, the pre-release format, reads as an alias of version 1 and saves as 1.

use placemat_core::board::{Access, load, write};

use crate::util::fixture;

#[test]
fn a_version_0_board_loads_read_write_and_writes_back_changed_only_on_line_1() {
    let old = fixture("v0/unknown.board");
    assert!(
        old.starts_with("placemat-board version=0 "),
        "the fixture stays at version 0"
    );
    let loaded = load(old.as_bytes()).unwrap();
    assert_eq!(loaded.access, Access::ReadWrite);
    let written = write(&loaded.board).unwrap();
    let (old_head, old_rest) = old.split_once('\n').unwrap();
    let (new_head, new_rest) = written.split_once('\n').unwrap();
    assert_eq!(new_head, old_head.replacen("version=0", "version=1", 1));
    assert_eq!(new_rest, old_rest, "only line 1 changes");
    assert_eq!(written, fixture("canonical/unknown.board"));
}

#[test]
fn an_empty_version_0_board_saves_as_version_1() {
    let loaded = load(b"placemat-board version=0\n").unwrap();
    assert_eq!(loaded.access, Access::ReadWrite);
    assert_eq!(write(&loaded.board).unwrap(), "placemat-board version=1\n");
}
