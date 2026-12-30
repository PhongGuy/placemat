//! Looking into the recovery folder: what each kind of copy is offered as, and the order offers
//! are answered in.

use std::io::{Error, ErrorKind};

use gpui_kit::TestAppContext;
use placemat_app::recovery::{
    self, Kind, Look, Offers, Recovery, copy_name, kind_of, look, offer_of,
};
use placemat_core::board::{LoadError, OpenError, write};
use placemat_core::recovery::{Origin, scan};

use crate::recovery_util::{boxes, free_names, leave, leave_at, named, put, until};

fn kinds(look: &Look) -> Vec<(String, Kind)> {
    let offer = |o: &recovery::Offer| (copy_name(&o.found), o.kind);
    look.offers.iter().map(offer).collect()
}

#[test]
fn each_copy_is_offered_as_what_can_be_done_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let good = leave_at(&folder, 'a', "good.board", 40);
    let broken = leave_at(&folder, 'b', "broken.board", 30);
    let text = std::fs::read_to_string(&broken).unwrap();
    put(&broken, &text.replacen("placemat-board", "not a board", 1));
    let newer = leave_at(&folder, 'c', "newer.board", 20);
    let text = std::fs::read_to_string(&newer).unwrap();
    put(&newer, &text.replacen("\"version\":1", "\"version\":2", 1));
    let before = [&good, &broken, &newer].map(|copy| std::fs::read(copy).unwrap());

    let found = look(&folder);
    assert_eq!(
        kinds(&found),
        [
            ("good.board".to_owned(), Kind::Ready),
            ("broken.board".to_owned(), Kind::Damaged),
            ("newer.board".to_owned(), Kind::Newer),
        ]
    );
    assert_eq!(found.unread, None);
    assert!(free_names(&folder).is_empty(), "another window got one too");
    let after = [&good, &broken, &newer].map(|copy| std::fs::read(copy).unwrap());
    assert!(before == after, "looking changed a copy");
    drop(found);
    // A child that another test is just starting may hold the locks a moment longer.
    until("all three are free again", || {
        free_names(&folder).len() == 3
    });
}

#[test]
fn a_copy_is_named_by_what_its_last_line_says() {
    let dir = tempfile::tempdir().unwrap();
    let hostile = "a\u{202e}b\nDiscard me.board";
    let cases = [
        (Some(hostile), "a<U+202E>b Discard me.board"),
        (None, "an untitled board"),
        (Some(""), "an untitled board"),
    ];
    for (i, (name, want)) in cases.into_iter().enumerate() {
        let folder = dir.path().join(i.to_string());
        let origin = name.map_or_else(Origin::default, named);
        leave(&folder, boxes(1), origin);
        assert_eq!(kinds(&look(&folder)), [(want.to_owned(), Kind::Ready)]);
    }
    // Saved by hand, so its last line is gone.
    let folder = dir.path().join("bare");
    let copy = leave_at(&folder, 'a', "x", 1);
    put(&copy, &write(&boxes(1)).unwrap());
    assert_eq!(kinds(&look(&folder)), [("a board".to_owned(), Kind::Ready)]);
}

// Only a copy that was read, or never can be, is damaged. Any other error may pass.
#[test]
fn an_error_that_may_pass_does_not_make_a_copy_damaged() {
    let newer = LoadError::Newer { found: 2 };
    assert_eq!(kind_of(&OpenError::Load(newer)), Kind::Newer);
    let syntax = LoadError::Syntax {
        line: 1,
        col: 1,
        msg: "x".to_owned(),
    };
    let invalid = LoadError::Invalid {
        id: None,
        line: 1,
        col: 1,
        msg: "x".to_owned(),
    };
    let over = LoadError::OverLimit {
        limit: "nodes",
        id: None,
    };
    for error in [
        OpenError::Load(LoadError::TooLarge),
        OpenError::Load(LoadError::NotUtf8),
        OpenError::Load(LoadError::NotABoard),
        OpenError::Load(syntax),
        OpenError::Load(invalid),
        OpenError::Load(over),
        OpenError::TooLarge,
        OpenError::NotAFile,
        OpenError::Io(ErrorKind::UnexpectedEof.into()),
    ] {
        assert_eq!(kind_of(&error), Kind::Damaged, "{error:?}");
    }
    for error in [
        ErrorKind::PermissionDenied.into(),
        ErrorKind::TimedOut.into(),
        ErrorKind::ResourceBusy.into(),
        Error::from_raw_os_error(5),
        Error::other("x"),
    ] {
        let error = OpenError::Io(error);
        assert_eq!(kind_of(&error), Kind::Ready, "{error:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_copy_that_cannot_be_read_just_now_is_offered_with_restore() {
    use crate::recovery_util::mode;
    let dir = tempfile::tempdir().unwrap();
    let copy = leave_at(dir.path(), 'a', "a.board", 1);
    let before = std::fs::read(&copy).unwrap();
    mode(&copy, 0o0);
    let found = look(dir.path());
    let kinds = kinds(&found);
    mode(&copy, 0o600);
    // Its last line could not be read either, so nothing names the board.
    assert_eq!(kinds, [("a board".to_owned(), Kind::Ready)]);
    assert_eq!(found.unread, None);
    assert!(free_names(dir.path()).is_empty(), "let go of the lock");
    assert_eq!(std::fs::read(&copy).unwrap(), before);
}

#[test]
fn a_copy_that_is_gone_before_it_was_read_is_not_offered() {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave_at(dir.path(), 'a', "a.board", 1);
    let found = scan(dir.path()).unwrap().offers.remove(0);
    std::fs::remove_file(copy).unwrap();
    assert!(offer_of(found).is_none());
}

#[test]
fn a_missing_folder_is_neither_made_nor_mentioned() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let found = look(&folder);
    assert!(found.offers.is_empty() && found.unread.is_none());
    assert!(!folder.exists());
}

#[test]
fn a_folder_that_cannot_be_looked_into_is_said_so() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    std::fs::write(&folder, "in its place").unwrap();
    let text = look(&folder).unread.unwrap();
    assert_eq!(
        text,
        "Placemat could not look for recovery copies: the recovery folder's place is taken by a \
         file or a link."
    );
}

#[cfg(unix)]
#[test]
fn copies_that_cannot_be_opened_share_one_text_and_hide_no_other() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let copies = ['a', 'b', 'c'].map(|digit| leave_at(&folder, digit, "x.board", 1));
    for copy in &copies[..2] {
        let lock = copy.with_extension("lock");
        std::fs::write(&lock, "").unwrap();
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o0)).unwrap();
    }
    let found = look(&folder);
    assert_eq!(found.offers.len(), 1, "(running as root defeats this test)");
    let want = format!(
        "A recovery copy could not be opened: Permission denied (os error 13). It is kept at {}. \
         1 more could not be opened.",
        copies[0].display()
    );
    assert_eq!(found.unread.unwrap(), want);
}

#[test]
fn a_later_offer_waits_and_one_piece_of_work_runs_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let old = leave_at(dir.path(), 'a', "old.board", 1);
    let mut offers = Offers::default();
    assert!(offers.begin().is_none(), "nothing to work on");
    offers.add(look(dir.path()).offers);
    let new = leave_at(dir.path(), 'b', "new.board", 9);
    offers.add(look(dir.path()).offers);

    let (first, more) = offers.first().unwrap();
    assert_eq!((first.found.file(), more), (old.as_path(), 1));
    assert!(offers.begin().is_some());
    assert!(offers.begin().is_none(), "two at once");
    offers.end();
    offers.judge(Kind::Damaged);
    assert_eq!(offers.first().unwrap().0.kind, Kind::Damaged);

    assert!(offers.take(&old).is_some());
    assert!(offers.take(&old).is_none(), "taken twice");
    let (first, more) = offers.first().unwrap();
    assert_eq!((first.found.file(), more), (new.as_path(), 0));
    assert_eq!(first.kind, Kind::Ready);
}

#[gpui_kit::test]
fn the_folder_is_the_one_given_and_starting_touches_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    cx.update(|cx| {
        recovery::clear(cx);
        recovery::replace(cx, boxes(1));
        assert!(recovery::retry(cx).is_none(), "before it is set up");
        recovery::quit(cx);
        recovery::init_in(cx, Some(folder.clone()));
        assert_eq!(cx.global::<Recovery>().folder(), Some(folder.as_path()));
        recovery::clear(cx);
        assert!(recovery::retry(cx).is_none());
        recovery::quit(cx);
    });
    assert!(!folder.exists());
}

#[allow(dead_code, clippy::unwrap_used, clippy::panic)]
#[path = "../../placemat-core/tests/board/util.rs"]
mod board_util;

/// No offer shows before every copy is checked, so this is how late the first one can be.
#[test]
#[ignore = "prints a timing; run it in release on a quiet machine"]
fn look_times() {
    let dir = tempfile::tempdir().unwrap();
    let board = board_util::limits_board();
    for i in 0..5 {
        leave(dir.path(), board.clone(), named(&format!("{i}.board")));
    }
    let mut times: Vec<_> = (0..10)
        .map(|_| {
            let start = std::time::Instant::now();
            assert_eq!(look(dir.path()).offers.len(), 5, "not all were offered");
            start.elapsed()
        })
        .collect();
    times.sort();
    let [median, worst] = [times[5], times[9]].map(|time| time.as_millis());
    println!("five of the fullest boards: median {median} ms, worst {worst} ms");
}
