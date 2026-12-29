//! What the recovery banners say, and how they show names and paths that anyone could have written.

use std::path::Path;
use std::time::Duration;

use placemat_app::recovery::{
    Kind, age_text, discard_question, gone_text, look_failed_text, moved_text, offer_text,
    read_failed_text, stuck_text,
};

const FILE: &str = "/state/recovery/0123456789abcdef.board";

fn offer(kind: Kind, age: Option<Duration>, more: usize) -> String {
    offer_text(kind, "a.board", age, Path::new(FILE), more)
}

#[test]
fn an_offer_says_what_was_lost_when_and_how_many_wait() {
    let minutes = Some(Duration::from_secs(3 * 60));
    assert_eq!(
        offer(Kind::Ready, minutes, 0),
        "Placemat closed before a.board was saved. This copy was made 3 minutes ago."
    );
    assert_eq!(
        offer(Kind::Ready, None, 2),
        "Placemat closed before a.board was saved. 2 more after this one."
    );
    assert_eq!(
        offer(Kind::Newer, minutes, 0),
        "A newer Placemat kept a copy of a.board. Open that version to restore it."
    );
    assert_eq!(
        offer(Kind::Damaged, minutes, 1),
        format!(
            "The recovery copy of a.board could not be read. It is kept at {FILE}. 1 more after \
             this one."
        )
    );
}

#[test]
fn an_age_is_one_whole_unit() {
    let hour = 3600;
    for (seconds, want) in [
        (0, "just now"),
        (59, "just now"),
        (60, "1 minute ago"),
        (hour - 1, "59 minutes ago"),
        (hour, "1 hour ago"),
        (24 * hour - 1, "23 hours ago"),
        (24 * hour, "1 day ago"),
        (400 * 24 * hour, "400 days ago"),
    ] {
        assert_eq!(age_text(Duration::from_secs(seconds)), want, "{seconds} s");
    }
}

#[test]
fn the_other_texts_name_the_board_and_the_reason() {
    assert_eq!(
        moved_text("a.board"),
        "Placemat could not confirm that a.board is unchanged since this copy was made, so it \
         opened as Untitled. Save it under a new name."
    );
    assert_eq!(
        stuck_text("a.board", "Permission denied (os error 13)"),
        "The recovery copy of a.board could not be removed: Permission denied (os error 13). It \
         may be offered again at the next start."
    );
    assert_eq!(
        look_failed_text(&std::io::Error::other("the disk is gone.")),
        "Placemat could not look for recovery copies: the disk is gone."
    );
    assert_eq!(
        gone_text("a.board"),
        "The recovery copy of a.board could not be found."
    );
    let error = std::io::Error::other("the share is busy.");
    assert_eq!(
        read_failed_text("a.board", &error, Path::new(FILE)),
        format!(
            "The recovery copy of a.board could not be read: the share is busy. It is kept at {FILE}. \
             Restore tries again."
        )
    );
    assert_eq!(
        discard_question("a.board"),
        "Discard the recovery copy of a.board?"
    );
}

// The path is the one part of these texts that is not cleaned before it gets here.
#[test]
fn a_hostile_path_stays_on_one_line_and_shows_what_it_hides() {
    let file = Path::new("/state/a\nb\u{202e}c.board");
    let text = offer_text(Kind::Damaged, "x", None, file, 0);
    assert_eq!(
        text,
        "The recovery copy of x could not be read. It is kept at /state/a b<U+202E>c.board."
    );
    let error = std::io::Error::other("no\u{202e}\nway");
    assert_eq!(
        read_failed_text("x", &error, file),
        "The recovery copy of x could not be read: no<U+202E> way. It is kept at \
         /state/a b<U+202E>c.board. Restore tries again."
    );
    let why = stuck_text("x", "no\u{202e}\nway");
    assert!(why.contains("removed: no<U+202E> way. It may"), "{why}");
}
