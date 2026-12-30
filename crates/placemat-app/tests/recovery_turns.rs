//! What one turn of the recovery timer, and the quit, do about the shown board's copy.

use placemat_app::recovery::Act::{Clear, Copy, Nothing};
use placemat_app::recovery::Shown::{LeaveAlone, Settled, Unsaved};
use placemat_app::recovery::Turns;
use placemat_core::recovery::Status::{self, Idle, Working};

fn failed() -> Status {
    Status::Failed("the disk is full".to_owned())
}

/// Turns whose last copy, of the state `key`, was made.
fn copied(key: u8) -> Turns<u8> {
    let mut turns = Turns::default();
    assert_eq!(turns.turn(&Idle, &Unsaved(key)), Copy, "not copied");
    assert_eq!(turns.turn(&Idle, &Unsaved(key)), Nothing, "copied twice");
    turns
}

#[test]
fn a_state_is_copied_once_and_the_next_one_again() {
    let mut turns = copied(1);
    for _ in 0..3 {
        assert_eq!(turns.turn(&Idle, &Unsaved(1)), Nothing);
    }
    assert_eq!(turns.turn(&Idle, &Unsaved(2)), Copy);
    assert_eq!(turns.turn(&Idle, &Unsaved(2)), Nothing);
    // An undo comes back to a state that an older copy held.
    assert_eq!(turns.turn(&Idle, &Unsaved(1)), Copy);
}

#[test]
fn a_running_copy_is_waited_for_and_then_the_newer_state_is_copied() {
    let mut turns = Turns::default();
    assert_eq!(turns.turn(&Idle, &Unsaved(1)), Copy);
    assert_eq!(turns.turn(&Working, &Unsaved(1)), Nothing);
    assert_eq!(turns.turn(&Working, &Unsaved(2)), Nothing);
    assert_eq!(turns.turn(&Idle, &Unsaved(2)), Copy);
    assert_eq!(turns.turn(&Idle, &Unsaved(2)), Nothing);
}

// A copy that was only asked for is not one that was made.
#[test]
fn a_copy_that_fails_is_tried_again_every_turn() {
    let mut turns = Turns::default();
    assert_eq!(turns.turn(&Idle, &Unsaved(1)), Copy);
    for _ in 0..3 {
        assert_eq!(turns.turn(&failed(), &Unsaved(1)), Copy);
    }
    assert_eq!(turns.turn(&Idle, &Unsaved(1)), Nothing);
}

#[test]
fn there_is_a_copy_from_the_turn_that_finds_it_made_until_a_failure_or_a_forget() {
    let mut turns = Turns::default();
    assert!(!turns.has_copy(), "nothing was copied");
    assert_eq!(turns.turn(&Idle, &Unsaved(1)), Copy);
    assert!(!turns.has_copy(), "only asked for");
    turns.turn(&Idle, &Unsaved(1));
    assert!(turns.has_copy(), "made");
    assert_eq!(turns.turn(&Idle, &Unsaved(2)), Copy);
    turns.turn(&Working, &Unsaved(2));
    assert!(turns.has_copy(), "the one before is still there");
    turns.turn(&failed(), &Unsaved(2));
    assert!(!turns.has_copy(), "failed");
    let mut turns = copied(1);
    turns.forget();
    turns.turn(&Idle, &LeaveAlone);
    assert!(!turns.has_copy(), "idle, but let go of");
}

// The failure may be that another window took the entry, and the copy in it with it.
#[test]
fn a_failure_forgets_the_copy_before_it_too() {
    let mut turns = copied(1);
    assert_eq!(turns.turn(&Idle, &Unsaved(2)), Copy);
    assert_eq!(turns.turn(&failed(), &Unsaved(1)), Copy);
}

#[test]
fn a_settled_board_is_cleared_and_its_redone_edit_copied_again() {
    let mut turns = copied(1);
    assert_eq!(turns.turn(&Idle, &Settled), Clear);
    assert_eq!(turns.turn(&Idle, &Unsaved(1)), Copy);
    // The clear withdraws a copy that still runs, so that one does not count either.
    assert_eq!(turns.turn(&Working, &Settled), Clear);
    assert_eq!(turns.turn(&Idle, &Unsaved(1)), Copy);
}

#[test]
fn a_copy_let_go_of_elsewhere_does_not_count_whether_made_or_running() {
    let mut turns = copied(1);
    turns.forget();
    assert_eq!(turns.turn(&Idle, &Unsaved(1)), Copy);
    turns.forget();
    assert_eq!(turns.turn(&Idle, &Unsaved(1)), Copy);
}

#[test]
fn a_board_left_alone_keeps_the_copy_it_has() {
    let mut turns = copied(1);
    for status in [Idle, Working, failed()] {
        assert_eq!(turns.turn(&status, &LeaveAlone), Nothing);
    }
    let mut turns = copied(1);
    assert_eq!(turns.turn(&Idle, &LeaveAlone), Nothing);
    assert_eq!(turns.turn(&Idle, &Unsaved(1)), Nothing, "copied twice");
}

#[test]
fn a_state_given_up_is_not_copied_until_it_is_taken_back_or_changes() {
    let mut turns = copied(1);
    turns.give_up(1);
    // Letting go of the copy, which follows, does not take the answer back.
    turns.forget();
    assert_eq!(turns.turn(&Idle, &Unsaved(1)), Nothing);
    assert_eq!(turns.at_quit(&Unsaved(1)), Nothing);
    assert_eq!(turns.at_quit(&Unsaved(2)), Copy);
    turns.take_back();
    assert_eq!(turns.at_quit(&Unsaved(1)), Copy);
    assert_eq!(turns.turn(&Idle, &Unsaved(1)), Copy);
}

#[test]
fn the_quit_copies_what_is_unsaved_whatever_was_copied_before() {
    let turns = copied(1);
    assert_eq!(turns.at_quit(&Unsaved(1)), Copy);
    assert_eq!(turns.at_quit(&Unsaved(2)), Copy);
    assert_eq!(turns.at_quit(&Settled), Clear);
    assert_eq!(turns.at_quit(&LeaveAlone), Nothing);
}
