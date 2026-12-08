//! One `NewerData` warning per load whenever unknown data was kept, counted after repair.

use placemat_core::board::{End, Warning, load};

use crate::ends::DANGLING_QUALIFIED;
use crate::util::{fixture, id};

fn warnings(text: &str) -> Vec<Warning> {
    load(text.as_bytes()).unwrap().warnings
}

fn dangling() -> Warning {
    Warning::DanglingBinding {
        arrow: id("x"),
        end: End::To,
        target: id("gone"),
    }
}

#[test]
fn qualified_ends_give_one_warning_counting_their_arrows() {
    assert_eq!(
        warnings(&fixture("ends/qualifiers.board")),
        [Warning::NewerData { elements: 3 }]
    );
}

#[test]
fn every_kind_of_unknown_data_is_counted_in_one_warning() {
    // Elements c and d, keyed nodes a and b, the unkeyed loose node; the header is not counted.
    assert_eq!(
        warnings(&fixture("canonical/unknown.board")),
        [Warning::NewerData { elements: 5 }]
    );
}

#[test]
fn header_data_alone_warns_with_no_elements() {
    assert_eq!(
        warnings("placemat-board version=1 future=1\n"),
        [Warning::NewerData { elements: 0 }]
    );
}

#[test]
fn a_board_without_unknown_data_does_not_warn() {
    assert_eq!(warnings(&fixture("canonical/arrow.board")), []);
}

#[test]
fn newer_data_comes_before_the_repairs() {
    assert_eq!(
        warnings(DANGLING_QUALIFIED),
        [Warning::NewerData { elements: 1 }, dangling()]
    );
}

#[test]
fn a_qualifier_dropped_by_repair_is_not_newer_data() {
    let text = DANGLING_QUALIFIED.replace(" port=\"id\"", "");
    assert_eq!(warnings(&text), [dangling()]);
}

#[test]
fn a_read_only_board_reports_its_newer_data_too() {
    // The rect's `glow` line and the hologram node; `shiny` is a header entry.
    assert_eq!(
        warnings(&fixture("readonly/newer.board")),
        [Warning::NewerData { elements: 2 }]
    );
}
