//! `decide` and `sibling_app`: pure tables.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use placemat_cli::{Action, RESERVED, decide, sibling_app};
use placemat_core::launch::LaunchError;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn each_reserved_word_is_refused_as_the_first_word() {
    assert_eq!(
        RESERVED,
        ["open", "export", "completions", "mcp", "help", "update"]
    );
    for word in RESERVED {
        assert_eq!(decide(&args(&[word])), Action::Reserved(word), "{word}");
        assert_eq!(
            decide(&args(&[word, "--"])),
            Action::Reserved(word),
            "{word} --"
        );
    }
}

#[test]
fn a_reserved_word_after_the_separator_or_inside_a_name_is_a_path() {
    let rows: [&[&str]; 5] = [
        &["--", "open"],
        &["./open"],
        &["Open"],
        &["open.board"],
        &["reopen"],
    ];
    for row in rows {
        assert_eq!(decide(&args(row)), Action::Forward, "{row:?}");
    }
}

#[test]
fn the_shared_grammar_answers_before_the_reserved_words() {
    assert_eq!(decide(&args(&["open", "--help"])), Action::Help);
    assert_eq!(decide(&args(&["-V", "open"])), Action::Version);
    assert_eq!(
        decide(&args(&["open", "extra"])),
        Action::Refuse(LaunchError::UnexpectedArgument("extra".into()))
    );
    assert_eq!(
        decide(&args(&["a.board", "open"])),
        Action::Refuse(LaunchError::UnexpectedArgument("open".into()))
    );
    assert_eq!(
        decide(&args(&["--bogus", "open"])),
        Action::Refuse(LaunchError::UnknownFlag("--bogus".into()))
    );
}

#[test]
fn every_other_accepted_command_line_is_forwarded() {
    let rows: [&[&str]; 4] = [&[], &["x.board"], &["--"], &["--", "-notes.board"]];
    for row in rows {
        assert_eq!(decide(&args(row)), Action::Forward, "{row:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_non_utf8_path_is_forwarded() {
    use std::os::unix::ffi::OsStringExt as _;
    let raw = OsString::from_vec(vec![b'o', 0xff]);
    assert_eq!(decide(&[raw]), Action::Forward);
}

#[test]
fn the_app_is_the_one_file_beside_the_command_line() {
    let cli = Path::new("/opt/placemat/bin/placemat");
    assert_eq!(
        sibling_app(cli, false),
        Some(PathBuf::from("/opt/placemat/bin/placemat-app"))
    );
    assert_eq!(
        sibling_app(cli, true),
        Some(PathBuf::from("/opt/placemat/bin/placemat-app.exe"))
    );
    assert_eq!(sibling_app(Path::new("/"), false), None);
    assert_eq!(sibling_app(Path::new(""), false), None);
    // A bare name has an empty parent; an answer here would be a name a spawn finds on PATH.
    assert_eq!(sibling_app(Path::new("placemat"), false), None);
    assert_eq!(sibling_app(Path::new("placemat"), true), None);
}
