//! The text the window shows for a board that failed to open, was repaired, or is read-only.

use std::path::Path;

use placemat_app::export::{Failure, Format};
use placemat_app::viewer::notice::{
    NOTICE_CHARS, NoteKind, Tickets, WARNING_LINES, clean, error_text, export_kind, export_note,
    export_text, progress_text, readonly_text, warning_list,
};
use placemat_core::board::{ElementId, End, LoadError, OpenError, SaveError, Warning, save_bytes};
use placemat_core::export::{Cap, ExportError};

fn id(s: &str) -> ElementId {
    ElementId::new(s).unwrap()
}

#[test]
fn a_syntax_error_names_the_file_line_and_column() {
    let e = OpenError::Load(LoadError::Syntax {
        line: 3,
        col: 7,
        msg: "unexpected end of input".into(),
    });
    let text = error_text(Path::new("/repo/boards/plan.board"), &e);
    assert!(text.starts_with("Could not open plan.board: "), "{text}");
    assert!(text.contains("line 3, column 7"), "{text}");
}

#[test]
fn an_invalid_value_names_its_line_and_column() {
    let e = OpenError::Load(LoadError::Invalid {
        id: None,
        line: 12,
        col: 5,
        msg: "expected a colour".into(),
    });
    let text = error_text(Path::new("x.board"), &e);
    assert!(text.contains("line 12, column 5"), "{text}");
}

#[test]
fn file_errors_say_what_is_wrong_with_the_path() {
    let missing = OpenError::Io(std::io::Error::from(std::io::ErrorKind::NotFound));
    assert!(error_text(Path::new("gone.board"), &missing).contains("cannot read the board"));
    assert!(error_text(Path::new("dir"), &OpenError::NotAFile).contains("not a regular file"));
    assert!(error_text(Path::new("big.board"), &OpenError::TooLarge).contains("16 MiB"));
}

#[test]
fn clean_tags_hidden_characters_and_flattens_newlines_and_tabs() {
    assert_eq!(clean("report\u{202E}txt.exe"), "report<U+202E>txt.exe");
    assert_eq!(
        clean("a\u{2066}b\u{2069}c\u{200F}d\u{061C}e\u{200E}"),
        "a<U+2066>b<U+2069>c\u{200F}d\u{061C}e\u{200E}"
    );
    assert_eq!(
        clean("one\ntwo\tthree\u{7}\u{85}"),
        "one two three<U+0007><U+0085>"
    );
}

#[test]
fn clean_caps_the_text_at_notice_chars_with_an_ellipsis() {
    let exact = "é".repeat(NOTICE_CHARS);
    assert_eq!(clean(&exact), exact);
    let cut = clean(&"é".repeat(NOTICE_CHARS + 1));
    assert_eq!(cut.chars().count(), NOTICE_CHARS);
    assert!(cut.ends_with('\u{2026}'), "{cut}");
}

#[test]
fn error_text_is_cleaned() {
    let e = OpenError::Load(LoadError::Invalid {
        id: None,
        line: 1,
        col: 1,
        msg: format!("unknown value `{}`", "\u{202E}x".repeat(500)),
    });
    let text = error_text(Path::new("x.board"), &e);
    assert!(!text.contains('\u{202E}'), "{text}");
    assert!(
        text.chars().count() <= NOTICE_CHARS,
        "{}",
        text.chars().count()
    );
}

#[test]
fn a_file_name_is_cleaned() {
    let text = error_text(Path::new("plan\u{202E}draob.exe"), &OpenError::NotAFile);
    assert!(!text.contains('\u{202E}'), "{text}");
    assert!(text.contains("plan<U+202E>draob.exe"), "{text}");
}

#[test]
fn a_banner_cut_never_splits_a_tag() {
    let tag = "<U+202E>";
    assert_eq!(
        clean(&"\u{202E}".repeat(30)),
        tag.repeat(30),
        "exactly 240: no ellipsis"
    );
    let room = (NOTICE_CHARS - 1) / tag.len();
    assert_eq!(
        clean(&"\u{202E}".repeat(31)),
        format!("{}\u{2026}", tag.repeat(room))
    );
    let shifted = clean(&format!("ab{}", "\u{202E}".repeat(100)));
    assert_eq!(shifted, format!("ab{}\u{2026}", tag.repeat(29)));
    assert!(shifted.chars().count() <= NOTICE_CHARS, "{shifted}");
}

#[test]
fn a_huge_input_is_cut_at_the_output_bound() {
    // Several MiB in one shown span and in one run of hidden code points: the bound is on
    // output, so both come back at most NOTICE_CHARS chars.
    let plain = clean(&"x".repeat(8 << 20));
    assert_eq!(plain, format!("{}\u{2026}", "x".repeat(NOTICE_CHARS - 1)));
    let hidden = clean(&"\u{202E}".repeat(2 << 20));
    assert_eq!(hidden, format!("{}\u{2026}", "<U+202E>".repeat(29)));
    let mixed = clean(&format!("{}\u{202E}", "\u{a}".repeat(4 << 20)));
    assert_eq!(mixed, format!("{}\u{2026}", " ".repeat(NOTICE_CHARS - 1)));
}

#[test]
fn each_warning_names_what_was_repaired() {
    let text = warning_list(&[
        Warning::DuplicateId {
            original: id("a1Xq"),
            renamed: id("a1Xq-2"),
        },
        Warning::DanglingBinding {
            arrow: id("k4Ar"),
            end: End::To,
            target: id("zz9"),
        },
        Warning::DanglingBinding {
            arrow: id("m2Zz"),
            end: End::From,
            target: id("b7Kp"),
        },
        Warning::SeedClamped { id: id("s1") },
        Warning::InvalidZ { id: id("z1") },
    ])
    .map(|l| l.label())
    .unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 5, "{lines:?}");
    assert!(
        lines[0].contains("a1Xq") && lines[0].contains("a1Xq-2"),
        "{}",
        lines[0]
    );
    assert!(lines[0].contains("renamed"), "{}", lines[0]);
    assert!(
        lines[1].contains("k4Ar") && lines[1].contains("zz9"),
        "{}",
        lines[1]
    );
    assert!(lines[1].contains("its end"), "{}", lines[1]);
    assert!(
        lines[2].contains("its start") && lines[2].contains("b7Kp"),
        "{}",
        lines[2]
    );
    assert!(lines[3].contains("seed of s1"), "{}", lines[3]);
    assert!(lines[4].contains("z1"), "{}", lines[4]);
}

#[test]
fn the_team_limit_warning_gives_the_size_in_kib() {
    let text = warning_list(&[Warning::OverTeamLimit { bytes: 3 << 20 }])
        .map(|l| l.label())
        .unwrap();
    assert!(
        text.contains("3072 KiB") && text.contains("1024 KiB"),
        "{text}"
    );
}

#[test]
fn a_long_warning_list_shows_the_first_lines_and_a_count() {
    let many: Vec<Warning> = (0..WARNING_LINES + 2)
        .map(|i| Warning::SeedClamped {
            id: id(&format!("e{i}")),
        })
        .collect();
    let text = warning_list(&many).map(|l| l.label()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), WARNING_LINES + 1, "{lines:?}");
    assert_eq!(lines[WARNING_LINES], "and 2 more");
    assert!(warning_list(&[]).map(|l| l.label()).is_none());
}

fn seeds(n: usize) -> Vec<Warning> {
    (0..n)
        .map(|i| Warning::SeedClamped {
            id: id(&format!("e{i}")),
        })
        .collect()
}

#[test]
fn an_over_cap_list_keeps_the_first_items_and_counts_the_rest() {
    let list = warning_list(&seeds(WARNING_LINES + 3)).unwrap();
    assert_eq!(list.items.len(), WARNING_LINES);
    assert_eq!(list.more, 3);
    assert!(list.items[0].contains("e0"), "{}", list.items[0]);
    assert!(list.label().ends_with("\nand 3 more"), "{}", list.label());
}

#[test]
fn a_list_at_or_under_the_cap_has_nothing_more() {
    for n in [1, WARNING_LINES] {
        let list = warning_list(&seeds(n)).unwrap();
        assert_eq!(list.items.len(), n);
        assert_eq!(list.more, 0);
        assert!(!list.label().contains("more"), "{}", list.label());
        assert_eq!(list.label().lines().count(), n);
    }
}

#[test]
fn each_item_is_the_cleaned_sentence() {
    // An id cannot hold a hidden char, so the cleaning shows as an item equal to its own
    // cleaned sentence, and the label carrying it unchanged.
    let list = warning_list(&[Warning::SeedClamped { id: id("s1") }]).unwrap();
    let sentence = "The seed of s1 was out of range and was clamped";
    assert_eq!(list.items[0].as_ref(), clean(sentence));
    assert_eq!(list.label(), sentence);
}

#[test]
fn no_warnings_make_no_list() {
    assert!(warning_list(&[]).is_none());
}

#[test]
fn read_only_says_a_newer_placemat_made_it() {
    let text = readonly_text(7);
    assert!(text.contains("made by a newer Placemat"), "{text}");
    assert!(
        text.contains("version 7") && text.contains("read-only"),
        "{text}"
    );
}

#[test]
fn only_the_latest_ticket_is_current() {
    let mut tickets = Tickets::default();
    let first = tickets.issue();
    assert!(tickets.is_latest(first));
    let second = tickets.issue();
    assert!(!tickets.is_latest(first));
    assert!(tickets.is_latest(second));
}

#[test]
fn a_dialog_failure_supersedes_an_open_still_in_flight() {
    let mut tickets = Tickets::default();
    let earlier = tickets.issue();
    let text = tickets.dialog_failed(&"no portal");
    assert_eq!(
        text, "Could not show the file dialog: no portal",
        "banner text"
    );
    assert!(
        !tickets.is_latest(earlier),
        "a stale open's success must not clear the dialog error"
    );
}

#[test]
fn a_clean_line_reads_as_the_display_text() {
    let s = "a\tb\u{202E}\tc";
    assert_eq!(clean(s), placemat_core::text::display(s));
}

#[test]
fn an_open_is_loading_until_it_settles() {
    let mut tickets = Tickets::default();
    assert!(!tickets.is_opening());
    let open = tickets.issue_open();
    assert!(tickets.is_opening());
    assert!(tickets.is_latest(open));
    tickets.settle(open);
    assert!(!tickets.is_opening());
}

#[test]
fn a_superseded_open_settles_without_clearing_the_newer_one() {
    let mut tickets = Tickets::default();
    let first = tickets.issue_open();
    let second = tickets.issue_open();
    tickets.settle(first);
    assert!(tickets.is_opening(), "the second open is still loading");
    tickets.settle(second);
    assert!(!tickets.is_opening());
}

#[test]
fn an_open_superseded_by_another_ticket_still_counts_until_it_settles() {
    let mut tickets = Tickets::default();
    let open = tickets.issue_open();
    let reload = tickets.issue();
    assert!(!tickets.is_latest(open));
    assert!(tickets.is_opening(), "the open's load has not ended");
    tickets.settle(reload);
    assert!(tickets.is_opening(), "a plain ticket settles nothing");
    tickets.settle(open);
    assert!(!tickets.is_opening());
}

#[test]
fn export_failures_name_the_file_and_what_to_do() {
    let p = Path::new("/repo/plan.png");
    let text = |e| export_text(p, Format::Png, &Err(Failure::Export(e))).unwrap();
    assert_eq!(
        text(ExportError::Empty),
        "Nothing to export: the board is empty."
    );
    let big = text(ExportError::TooLarge {
        width: 20000,
        height: 900,
        cap: Cap::Pixels,
    });
    assert!(
        big.starts_with("Could not export plan.png: 20000 x 900 px") && big.contains("SVG"),
        "{big}"
    );
    assert_eq!(
        text(ExportError::Render),
        "Could not export plan.png: the image could not be drawn."
    );
    let svg = export_text(
        Path::new("a.svg"),
        Format::Svg,
        &Err(Failure::Export(ExportError::TooLarge {
            width: 1,
            height: 1,
            cap: Cap::Detail,
        })),
    )
    .unwrap();
    assert_eq!(svg, "Could not export a.svg: the SVG would be too large.");
}

#[test]
fn the_progress_text_names_the_picked_file() {
    assert_eq!(
        progress_text(Path::new("/repo/plan.png")),
        "Exporting plan.png\u{2026}"
    );
    assert!(progress_text(Path::new("evil\u{202e}gnp.svg")).contains("<U+202E>"));
}

#[test]
fn an_export_file_name_is_cleaned() {
    let p = Path::new("evil\u{202e}gnp.svg");
    let t = export_text(p, Format::Svg, &Err(Failure::Export(ExportError::Render))).unwrap();
    assert!(t.contains("<U+202E>"), "{t}");
}

#[test]
fn an_io_failure_shows_the_io_error_and_never_a_board_save() {
    let io = std::io::Error::other("disk full");
    let failed = Err(Failure::Save(SaveError::Io(io)));
    let t = export_text(Path::new("/repo/plan.svg"), Format::Svg, &failed).unwrap();
    assert_eq!(t, "Could not export plan.svg: disk full");
    assert_eq!(export_kind(&failed), NoteKind::Failure);
}

#[test]
fn an_unconfirmed_export_asks_for_another_and_only_warns() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plan.svg");
    let mut saved = save_bytes(&path, b"<svg/>").unwrap();
    saved.unconfirmed = Some(std::sync::Arc::new(std::io::Error::other("no sync")));
    let outcome = Ok((saved, Default::default()));
    assert_eq!(
        export_text(&path, Format::Svg, &outcome).unwrap(),
        "Exported plan.svg, but the disk did not confirm the write. Export again to be sure."
    );
    assert_eq!(export_kind(&outcome), NoteKind::Warning);
}

#[test]
fn only_a_failed_export_is_shown_as_a_failure() {
    let kind = |e| export_kind(&Err(Failure::Export(e)));
    assert_eq!(kind(ExportError::Empty), NoteKind::Warning);
    assert_eq!(kind(ExportError::Render), NoteKind::Failure);
    assert_eq!(
        kind(ExportError::TooLarge {
            width: 1,
            height: 1,
            cap: Cap::Detail,
        }),
        NoteKind::Failure
    );
}

#[test]
fn a_png_stopped_inside_the_pixel_limits_does_not_blame_its_size() {
    // 4000 x 3000 px is inside PNG_SIDE_MAX and PNG_PIXELS_MAX, so a node or byte cap stopped it.
    let p = Path::new("/repo/plan.png");
    let big = |width, height, cap| {
        let e = ExportError::TooLarge { width, height, cap };
        export_text(p, Format::Png, &Err(Failure::Export(e))).unwrap()
    };
    let detailed = big(4000, 3000, Cap::Detail);
    assert!(!detailed.contains(" px"), "{detailed}");
    assert!(
        detailed.starts_with("Could not export plan.png: ") && detailed.contains("SVG"),
        "{detailed}"
    );
    assert!(big(16385, 10, Cap::Pixels).contains("16385 x 10 px"));
    assert!(big(9000, 9000, Cap::Pixels).contains("9000 x 9000 px"));
}

#[test]
fn a_board_too_large_for_any_format_is_not_sent_to_svg() {
    let e = ExportError::TooLarge {
        width: 4000,
        height: 3000,
        cap: Cap::Detail,
    };
    let failed = Err(Failure::TooLargeForAny(e));
    assert_eq!(
        export_text(Path::new("/repo/plan.png"), Format::Png, &failed).unwrap(),
        "Could not export plan.png: the board is too large for a PNG or an SVG."
    );
    assert_eq!(export_kind(&failed), NoteKind::Failure);
}

#[test]
fn a_late_success_note_is_dropped_once_another_board_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plan.svg");
    let mut saved = save_bytes(&path, b"<svg/>").unwrap();
    saved.unconfirmed = Some(std::sync::Arc::new(std::io::Error::other("no sync")));
    let outcome = Ok((saved, Default::default()));
    let (kind, text) = export_note(&path, Format::Svg, &outcome, true, false).unwrap();
    assert_eq!(kind, NoteKind::Warning);
    assert!(text.starts_with("Exported plan.svg"), "{text}");
    assert_eq!(
        export_note(&path, Format::Svg, &outcome, false, false),
        None
    );
}

#[test]
fn a_late_failure_note_still_shows_and_names_its_file() {
    let failed = Err(Failure::Save(SaveError::Io(std::io::Error::other(
        "disk full",
    ))));
    let path = Path::new("/repo/plan.svg");
    for same_board in [true, false] {
        assert_eq!(
            export_note(path, Format::Svg, &failed, same_board, false),
            Some((
                NoteKind::Failure,
                "Could not export plan.svg: disk full".to_owned()
            )),
            "same board: {same_board}"
        );
    }
}

#[test]
fn newer_data_is_one_line_naming_how_many_elements_hold_it() {
    let line = |elements| {
        warning_list(&[Warning::NewerData { elements }])
            .map(|l| l.label())
            .unwrap()
    };
    assert_eq!(
        line(3),
        "Data from a newer Placemat on 3 elements is kept as it is"
    );
    assert_eq!(
        line(1),
        "Data from a newer Placemat on 1 element is kept as it is"
    );
    assert_eq!(line(0), "Data from a newer Placemat is kept as it is");
}

#[test]
fn a_board_too_new_to_read_says_a_newer_placemat_made_it() {
    let e = OpenError::Load(LoadError::Newer { found: 2 });
    assert_eq!(
        error_text(Path::new("/repo/plan.board"), &e),
        "Could not open plan.board: board was made by a newer Placemat (version 2)"
    );
}

#[test]
fn a_cancelled_export_leaves_no_note() {
    let p = Path::new("/repo/plan.png");
    let cancelled = Err(Failure::Export(ExportError::Cancelled));
    assert_eq!(export_text(p, Format::Png, &cancelled), None, "export_text");
    for (same_board, stopping) in [(true, true), (true, false), (false, true)] {
        assert_eq!(
            export_note(p, Format::Png, &cancelled, same_board, stopping),
            None,
            "same board {same_board}, stopping {stopping}"
        );
    }
}

#[test]
fn an_export_that_finished_before_it_could_stop_warns_that_it_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plan.png");
    let saved = save_bytes(&path, b"png").unwrap();
    let outcome = Ok((saved, Default::default()));
    let warned = Some((
        NoteKind::Warning,
        "Export finished before it could stop: plan.png was written.".to_owned(),
    ));
    assert_eq!(
        export_note(&path, Format::Png, &outcome, true, true),
        warned,
        "stopping"
    );
    assert_eq!(
        export_note(&path, Format::Png, &outcome, true, false),
        None,
        "not stopping"
    );
    assert_eq!(
        export_note(&path, Format::Png, &outcome, false, true),
        None,
        "board gone"
    );
}

#[test]
fn the_stop_warning_wins_over_an_unconfirmed_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plan.png");
    let mut saved = save_bytes(&path, b"png").unwrap();
    saved.unconfirmed = Some(std::sync::Arc::new(std::io::Error::other("no sync")));
    let outcome = Ok((saved, Default::default()));
    let (kind, text) = export_note(&path, Format::Png, &outcome, true, true).unwrap();
    assert_eq!(kind, NoteKind::Warning, "{text}");
    assert_eq!(
        text, "Export finished before it could stop: plan.png was written.",
        "text"
    );
}

#[test]
fn a_failure_after_a_stop_shows_as_before() {
    let failed = Err(Failure::Save(SaveError::Io(std::io::Error::other(
        "disk full",
    ))));
    assert_eq!(
        export_note(
            Path::new("/repo/plan.png"),
            Format::Png,
            &failed,
            true,
            true
        ),
        Some((
            NoteKind::Failure,
            "Could not export plan.png: disk full".to_owned()
        )),
        "a failure after a stop"
    );
}
