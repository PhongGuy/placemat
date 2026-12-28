//! The pure parts of the file lifecycle: the title, the extension, the decisions and the texts.

use placemat_app::lifecycle::{
    Expected, Landing, Reaction, SavePrompt, SaveQuestion, SaveStep, UNCONFIRMED_TEXT, before_save,
    before_unchecked_save, decide, over_cap_text, refusal_question, reload_landing,
    save_error_text, save_prompt, save_warning_text, title, unchosen_question,
    with_board_extension,
};
use placemat_core::board::{Board, DiskCheck, DiskStamp, SaveError, WriteError, save};
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

#[test]
fn the_title_names_the_board_and_marks_unsaved_changes() {
    assert_eq!(title(None, false, false), "Placemat");
    assert_eq!(title(None, false, true), "Untitled - Placemat");
    assert_eq!(title(None, true, true), "*Untitled - Placemat");
    assert_eq!(title(Some("a.board"), false, true), "a.board - Placemat");
    assert_eq!(title(Some("a.board"), true, true), "*a.board - Placemat");
}

#[test]
fn a_hostile_name_is_cleaned_in_the_title() {
    assert_eq!(
        title(Some("a\u{202e}b.board"), false, true),
        "a<U+202E>b.board - Placemat"
    );
    assert_eq!(
        title(Some("a\nb.board"), false, true),
        "a b.board - Placemat"
    );
}

#[test]
fn a_saved_name_gets_the_board_extension_once() {
    let d = std::path::Path::new("/r");
    assert_eq!(with_board_extension(&d.join("plan")), d.join("plan.board"));
    assert_eq!(
        with_board_extension(&d.join("plan.board")),
        d.join("plan.board")
    );
    assert_eq!(
        with_board_extension(&d.join("Plan.BOARD")),
        d.join("Plan.BOARD")
    );
    assert_eq!(
        with_board_extension(&d.join("notes.txt")),
        d.join("notes.txt.board")
    );
}

fn stamp(name: &str) -> (tempfile::TempDir, DiskStamp) {
    let dir = tempfile::tempdir().unwrap();
    let disk = save(&dir.path().join(name), &Board::new()).unwrap().disk;
    (dir, disk)
}

#[test]
fn an_unchanged_file_does_nothing_and_a_touched_one_is_adopted_in_any_state() {
    let (_d, s) = stamp("t.board");
    for (dirty, pending, idle) in [
        (false, false, true),
        (true, true, false),
        (true, false, true),
    ] {
        assert_eq!(
            decide(dirty, DiskCheck::Same, pending, idle),
            Reaction::Nothing
        );
        assert_eq!(
            decide(dirty, DiskCheck::Touched(s.clone()), pending, idle),
            Reaction::Adopt(s.clone())
        );
    }
}

#[test]
fn a_change_reloads_a_clean_board_and_asks_for_a_dirty_one() {
    let (_d, s) = stamp("c.board");
    assert_eq!(
        decide(false, DiskCheck::Changed(s.clone()), false, true),
        Reaction::Reload(s.clone())
    );
    assert_eq!(
        decide(true, DiskCheck::Changed(s.clone()), false, true),
        Reaction::AskReload(s)
    );
}

#[test]
fn a_change_waits_while_a_prompt_is_open_or_a_drag_is_running() {
    let (_d, s) = stamp("w.board");
    assert_eq!(
        decide(false, DiskCheck::Changed(s.clone()), true, true),
        Reaction::Later
    );
    assert_eq!(
        decide(true, DiskCheck::Changed(s), false, false),
        Reaction::Later
    );
    assert_eq!(
        decide(false, DiskCheck::Missing, true, true),
        Reaction::Later
    );
}

#[test]
fn a_missing_file_is_reported() {
    assert_eq!(
        decide(false, DiskCheck::Missing, false, true),
        Reaction::Missing
    );
    assert_eq!(
        decide(true, DiskCheck::Missing, false, true),
        Reaction::Missing
    );
}

#[test]
fn a_reload_lands_only_on_an_idle_clean_board_and_keeps_it_when_the_read_fails() {
    for (loaded, edited, idle, want) in [
        (false, false, true, Landing::Keep),
        (false, true, true, Landing::Keep),
        (false, false, false, Landing::Keep),
        (false, true, false, Landing::Keep),
        (true, false, false, Landing::Retry),
        (true, true, false, Landing::Retry),
        (true, true, true, Landing::Ask),
        (true, false, true, Landing::Show),
    ] {
        assert_eq!(
            reload_landing(loaded, edited, idle),
            want,
            "loaded {loaded}, edited {edited}, idle {idle}"
        );
    }
}

#[test]
fn a_save_asks_when_the_link_moved_or_the_file_changed() {
    let (_d, s) = stamp("s.board");
    let here = std::path::Path::new("/r/a.board");
    let there = std::path::Path::new("/elsewhere/a.board");
    assert_eq!(
        before_save(here, there, &DiskCheck::Same),
        SaveStep::AskRetarget
    );
    assert_eq!(
        before_save(here, there, &DiskCheck::Changed(s.clone())),
        SaveStep::AskRetarget
    );
    assert_eq!(
        before_save(here, here, &DiskCheck::Changed(s.clone())),
        SaveStep::AskOverwrite
    );
    assert_eq!(before_save(here, here, &DiskCheck::Same), SaveStep::Write);
    assert_eq!(
        before_save(here, here, &DiskCheck::Touched(s)),
        SaveStep::Write
    );
    assert_eq!(
        before_save(here, here, &DiskCheck::Missing),
        SaveStep::Write
    );
}

#[test]
fn a_file_that_could_not_be_compared_is_never_written_without_asking() {
    let here = std::path::Path::new("/r/a.board");
    let there = std::path::Path::new("/elsewhere/a.board");
    assert_eq!(before_unchecked_save(here, here), SaveStep::AskUnchecked);
    assert_eq!(before_unchecked_save(here, there), SaveStep::AskRetarget);
}

#[test]
fn only_a_board_over_the_team_cap_warns() {
    assert_eq!(over_cap_text("a.board", 1 << 20), None);
    let text = over_cap_text("big.board", (1 << 20) + 1).unwrap();
    assert!(
        text.starts_with("big.board is 1.0 MiB, over the 1 MiB"),
        "{text}"
    );
    assert!(
        over_cap_text("big.board", 2_005_856)
            .unwrap()
            .contains("1.9 MiB")
    );
    assert!(
        over_cap_text("a\u{202e}.board", 2 << 20)
            .unwrap()
            .starts_with("a<U+202E>.board is 2.0 MiB")
    );
}

#[test]
fn an_unconfirmed_save_says_saving_again_retries() {
    assert_eq!(
        save_warning_text("a.board", 10, true).as_deref(),
        Some(UNCONFIRMED_TEXT)
    );
    assert_eq!(
        UNCONFIRMED_TEXT,
        "Saved, but the system could not confirm it reached the disk. Saving again retries."
    );
    assert_eq!(save_warning_text("a.board", 10, false), None);
}

#[test]
fn an_over_cap_save_warns_alone_or_with_the_unconfirmed_line() {
    let over = over_cap_text("big.board", 2 << 20).unwrap();
    assert_eq!(
        save_warning_text("big.board", 2 << 20, false),
        Some(over.clone())
    );
    let both = save_warning_text("big.board", 2 << 20, true).unwrap();
    let lines: Vec<&str> = both.lines().collect();
    assert_eq!(lines, [over.as_str(), UNCONFIRMED_TEXT], "{both}");
}

fn parts(p: &SavePrompt) -> (&str, &str, &str) {
    (p.message.as_str(), p.detail.as_str(), p.confirm)
}

#[test]
fn a_write_asks_nothing() {
    let now = std::path::Path::new("/r/a.board");
    assert_eq!(save_prompt(SaveStep::Write, "a.board", now), None);
}

#[test]
fn the_moved_link_and_changed_file_prompts_keep_their_words() {
    let now = std::path::Path::new("/elsewhere/a.board");
    let retarget = save_prompt(SaveStep::AskRetarget, "a.board", now).unwrap();
    assert_eq!(
        parts(&retarget),
        (
            "Save to /elsewhere/a.board?",
            "a.board now points to a different file.",
            "Save"
        )
    );
    let overwrite = save_prompt(SaveStep::AskOverwrite, "a.board", now).unwrap();
    assert_eq!(
        parts(&overwrite),
        (
            "a.board changed on disk since you opened it.",
            "Saving replaces those changes.",
            "Overwrite"
        )
    );
}

#[test]
fn an_unchecked_file_is_asked_about_in_its_own_words() {
    let now = std::path::Path::new("/r/a.board");
    let unchecked = save_prompt(SaveStep::AskUnchecked, "a.board", now).unwrap();
    assert_eq!(
        parts(&unchecked),
        (
            "a.board could not be checked for outside changes.",
            "Saving anyway replaces the file with this board.",
            "Save Anyway"
        )
    );
}

#[test]
fn a_hidden_character_in_a_prompt_is_shown_as_a_tag() {
    let now = std::path::Path::new("/r/a\u{202e}.board");
    let unchecked = save_prompt(SaveStep::AskUnchecked, "a\u{202e}.board", now).unwrap();
    assert_eq!(
        unchecked.message,
        "a<U+202E>.board could not be checked for outside changes."
    );
    let retarget = save_prompt(SaveStep::AskRetarget, "a\u{202e}.board", now).unwrap();
    assert_eq!(retarget.message, "Save to /r/a<U+202E>.board?");
    assert_eq!(
        retarget.detail,
        "a<U+202E>.board now points to a different file."
    );
}

fn said(q: &SaveQuestion) -> (&str, &str, &str) {
    (q.message.as_str(), q.detail.as_str(), q.confirm)
}

/// Expects `target` with no content seen there.
fn unseen(target: &str) -> Expected {
    Expected::new(PathBuf::from(target), None)
}

#[test]
fn a_changed_file_asks_to_overwrite_exactly_what_was_found() {
    let (_d, known) = stamp("a.board");
    let (_e, found) = stamp("a.board");
    let mut tried = Expected::seen(known);
    tried.unread_ok = true;
    let e = SaveError::Changed(Box::new(found.clone()));
    let q = refusal_question("a.board", &tried, &e).unwrap();
    assert_eq!(
        said(&q),
        (
            "a.board changed on disk since you opened it.",
            "Saving replaces those changes.",
            "Overwrite"
        )
    );
    assert_eq!(q.retry.target, found.target());
    assert_eq!(q.retry.stamp, Some(found));
    assert!(!q.retry.unread_ok, "Save Anyway was about the older file");
}

#[test]
fn a_moved_link_asks_about_the_new_file_and_expects_what_was_seen_there() {
    let (_d, known) = stamp("a.board");
    let (_e, there) = stamp("a.board");
    let mut tried = Expected::seen(known);
    tried.unread_ok = true;
    for seen in [Some(there), None] {
        let now = PathBuf::from("/elsewhere/a.board");
        let e = SaveError::Moved {
            now: now.clone(),
            seen: seen.clone().map(Box::new),
        };
        let q = refusal_question("a.board", &tried, &e).unwrap();
        assert_eq!(
            said(&q),
            (
                "Save to /elsewhere/a.board?",
                "a.board now points to a different file.",
                "Save"
            )
        );
        assert_eq!(q.retry.target, now);
        assert_eq!(q.retry.stamp, seen);
        assert!(!q.retry.unread_ok, "Save Anyway was about the older file");
    }
}

#[test]
fn an_unchecked_file_asks_to_save_anyway_and_still_expects_what_was_known() {
    let (_d, known) = stamp("a.board");
    let e = SaveError::Unchecked(Error::from(ErrorKind::PermissionDenied));
    for tried in [Expected::seen(known), unseen("/r/a.board")] {
        let q = refusal_question("a.board", &tried, &e).unwrap();
        assert_eq!(
            said(&q),
            (
                "a.board could not be checked for outside changes.",
                "Saving anyway replaces the file with this board.",
                "Save Anyway"
            )
        );
        let mut accepted = tried;
        accepted.unread_ok = true;
        assert_eq!(q.retry, accepted);
    }
}

#[test]
fn a_failure_is_not_a_question() {
    let tried = unseen("/r/a.board");
    for e in [
        failed(ErrorKind::PermissionDenied),
        failed(ErrorKind::NotFound),
        SaveError::NotAFile,
        SaveError::Withdrawn,
        SaveError::Write(WriteError::ReadOnly { found: 99 }),
    ] {
        assert_eq!(refusal_question("a.board", &tried, &e), None, "{e:?}");
    }
}

#[test]
fn a_stamp_of_a_file_nobody_chose_is_asked_about_and_stays_expected() {
    let (_d, s) = stamp("b.board");
    assert_eq!(unchosen_question("a.board", s.target(), &s), None);
    let q = unchosen_question("a.board", Path::new("/r/a.board"), &s).unwrap();
    assert_eq!(q.message, format!("Save to {}?", s.target().display()));
    assert_eq!(q.detail, "a.board now points to a different file.");
    assert_eq!(q.confirm, "Save");
    assert_eq!(q.retry, Expected::seen(s));
}

#[test]
fn a_hidden_character_in_a_question_is_shown_as_a_tag() {
    let tried = unseen("/r/a.board");
    let e = SaveError::Moved {
        now: PathBuf::from("/r/a\u{202e}.board"),
        seen: None,
    };
    let q = refusal_question("a\u{202e}.board", &tried, &e).unwrap();
    assert_eq!(q.message, "Save to /r/a<U+202E>.board?");
    assert_eq!(q.detail, "a<U+202E>.board now points to a different file.");
    let e = SaveError::Unchecked(Error::from(ErrorKind::PermissionDenied));
    let q = refusal_question("a\u{202e}.board", &tried, &e).unwrap();
    assert_eq!(
        q.message,
        "a<U+202E>.board could not be checked for outside changes."
    );
}

#[test]
fn an_expectation_reaches_the_core_as_it_is() {
    let (_d, s) = stamp("a.board");
    let expected = Expected::seen(s.clone());
    let expect = expected.as_expect();
    assert_eq!(expect.target, s.target());
    assert_eq!(expect.stamp, Some(&s));
    assert!(!expect.unread_ok);
    let mut accepted = unseen("/r/a.board");
    accepted.unread_ok = true;
    let expect = accepted.as_expect();
    assert_eq!(expect.target, Path::new("/r/a.board"));
    assert_eq!(expect.stamp, None);
    assert!(expect.unread_ok);
}

fn failed(kind: ErrorKind) -> SaveError {
    SaveError::Io(Error::from(kind))
}

#[test]
fn a_refused_save_says_the_file_or_its_folder_is_read_only() {
    assert_eq!(
        save_error_text("a.board", "a.board", &failed(ErrorKind::PermissionDenied)),
        "Could not save a.board: it or its folder is read-only."
    );
}

#[test]
fn a_save_to_a_read_only_drive_says_so() {
    assert_eq!(
        save_error_text("a.board", "a.board", &failed(ErrorKind::ReadOnlyFilesystem)),
        "Could not save a.board: it is on a read-only drive."
    );
}

#[test]
fn a_target_that_is_not_a_file_says_so() {
    assert_eq!(
        save_error_text("a.board", "a.board", &SaveError::NotAFile),
        "Could not save a.board: it is not a regular file, or it is a link that cannot be followed."
    );
}

#[test]
fn any_other_failure_names_the_file_and_the_error() {
    let io = Error::from(ErrorKind::NotFound);
    let text = format!("Could not save a.board: {io}");
    assert_eq!(
        save_error_text("a.board", "a.board", &SaveError::Io(io)),
        text
    );
}

#[test]
fn a_save_as_refused_for_a_read_only_board_names_the_open_board_not_the_target() {
    let e = SaveError::Write(WriteError::ReadOnly { found: 99 });
    let text = save_error_text("x.board", "newer.board", &e);
    assert_eq!(
        text,
        "Could not save: newer.board was made by a newer Placemat, so it is read-only."
    );
    assert!(!text.contains("x.board"), "{text}");
}

#[test]
fn a_save_refused_for_a_read_only_board_reads_the_same_as_save_as() {
    let e = SaveError::Write(WriteError::ReadOnly { found: 99 });
    assert_eq!(
        save_error_text("newer.board", "newer.board", &e),
        "Could not save: newer.board was made by a newer Placemat, so it is read-only."
    );
}

#[test]
fn a_save_as_that_fails_at_the_target_names_the_target() {
    assert_eq!(
        save_error_text("x.board", "a.board", &failed(ErrorKind::PermissionDenied)),
        "Could not save x.board: it or its folder is read-only."
    );
}

#[test]
fn a_hidden_character_in_the_open_board_name_is_shown_as_a_tag() {
    let e = SaveError::Write(WriteError::ReadOnly { found: 99 });
    let text = save_error_text("x.board", "n\u{202e}.board", &e);
    assert!(
        text.starts_with("Could not save: n<U+202E>.board was "),
        "{text}"
    );
}

#[cfg(unix)]
#[test]
fn the_unix_codes_for_refused_and_read_only_get_their_words() {
    let refused = "Could not save a.board: it or its folder is read-only.";
    let drive = "Could not save a.board: it is on a read-only drive.";
    for (code, want) in [(13, refused), (1, refused), (30, drive)] {
        let e = SaveError::Io(Error::from_raw_os_error(code));
        assert_eq!(
            save_error_text("a.board", "a.board", &e),
            want,
            "os error {code}"
        );
    }
}

#[test]
fn a_hidden_character_in_a_failed_name_is_shown_as_a_tag() {
    let text = save_error_text("a\u{202e}.board", "a\u{202e}.board", &SaveError::NotAFile);
    assert!(
        text.starts_with("Could not save a<U+202E>.board: "),
        "{text}"
    );
}

#[test]
fn trailing_dots_are_dropped_before_the_board_extension() {
    let d = std::path::Path::new("/r");
    assert_eq!(with_board_extension(&d.join("plan.")), d.join("plan.board"));
    assert_eq!(
        with_board_extension(&d.join("plan..")),
        d.join("plan.board")
    );
    assert_eq!(
        with_board_extension(&d.join("plan.board.")),
        d.join("plan.board")
    );
    assert_eq!(
        with_board_extension(&d.join("plan.BOARD")),
        d.join("plan.BOARD")
    );
}

#[test]
fn a_name_of_only_dots_is_left_as_today() {
    let d = std::path::Path::new("/r");
    assert_eq!(with_board_extension(&d.join("...")), d.join("....board"));
}

#[cfg(unix)]
#[test]
fn a_non_utf8_name_is_left_as_today() {
    use std::os::unix::ffi::OsStrExt;
    let d = std::path::Path::new("/r");
    let name = std::ffi::OsStr::from_bytes(b"pl\xffan.");
    let mut want = d.join(name).into_os_string();
    want.push(".board");
    assert_eq!(
        with_board_extension(&d.join(name)),
        std::path::PathBuf::from(want)
    );
}
