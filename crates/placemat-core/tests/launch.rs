//! The command-line grammar both binaries read.
// Test helpers may panic on a broken fixture too; clippy's in-tests exemption covers only
// #[test] functions, not the helpers they call.
#![allow(clippy::unwrap_used)]

use std::ffi::OsString;
use std::path::PathBuf;

use placemat_core::launch::{
    Launch, LaunchError, REOPEN_VAR, board_to_open, has_display, parse, usage,
};
use placemat_core::update::Os;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn no_arguments_open_the_window_with_no_board() {
    assert_eq!(parse(args(&[])), Ok(Launch::Open { path: None }));
}

#[test]
fn one_positional_argument_is_the_board_to_open() {
    assert_eq!(
        parse(args(&["boards/x.board"])),
        Ok(Launch::Open {
            path: Some("boards/x.board".into())
        })
    );
}

#[test]
fn help_flags_ask_for_usage() {
    assert_eq!(parse(args(&["--help"])), Ok(Launch::Help));
    assert_eq!(parse(args(&["-h"])), Ok(Launch::Help));
}

#[test]
fn version_flags_ask_for_the_version_and_win_over_a_bad_flag() {
    assert_eq!(parse(args(&["--version"])), Ok(Launch::Version));
    assert_eq!(parse(args(&["-V"])), Ok(Launch::Version));
    assert_eq!(parse(args(&["-V", "--bogus"])), Ok(Launch::Version));
}

#[test]
fn an_unknown_flag_is_refused() {
    assert_eq!(
        parse(args(&["--bogus"])),
        Err(LaunchError::UnknownFlag("--bogus".into()))
    );
}

#[test]
fn a_second_path_is_refused() {
    assert_eq!(
        parse(args(&["a.board", "b.board"])),
        Err(LaunchError::UnexpectedArgument("b.board".into()))
    );
}

#[test]
fn an_unknown_flag_beside_a_path_is_refused() {
    assert_eq!(
        parse(args(&["a.board", "--bogus"])),
        Err(LaunchError::UnknownFlag("--bogus".into()))
    );
}

fn open(path: &str) -> Result<Launch, LaunchError> {
    Ok(Launch::Open {
        path: Some(path.into()),
    })
}

#[test]
fn a_dash_leading_path_without_the_separator_is_refused_with_a_hint() {
    let refused = parse(args(&["-notes.board"]));
    assert_eq!(
        refused,
        Err(LaunchError::UnknownFlag("-notes.board".into()))
    );
    let message = refused.unwrap_err().to_string();
    assert!(message.contains("placemat -- -notes.board"), "{message}");
}

#[test]
fn the_separator_lets_a_path_start_with_a_dash() {
    assert_eq!(parse(args(&["--", "-notes.board"])), open("-notes.board"));
    assert_eq!(parse(args(&["--", "-"])), open("-"));
}

#[test]
fn a_lone_separator_opens_no_board() {
    assert_eq!(parse(args(&["--"])), Ok(Launch::Open { path: None }));
}

#[test]
fn after_the_separator_every_argument_is_a_path() {
    assert_eq!(parse(args(&["--", "--"])), open("--"));
    assert_eq!(parse(args(&["--", "--help"])), open("--help"));
    assert_eq!(parse(args(&["--", "-V"])), open("-V"));
}

#[test]
fn help_and_version_before_the_separator_still_win() {
    assert_eq!(parse(args(&["--help", "--", "x"])), Ok(Launch::Help));
    assert_eq!(parse(args(&["-V", "--", "--bogus"])), Ok(Launch::Version));
}

#[test]
fn an_unknown_flag_before_the_separator_is_refused() {
    assert_eq!(
        parse(args(&["--bogus", "--", "--help"])),
        Err(LaunchError::UnknownFlag("--bogus".into()))
    );
}

#[test]
fn the_separator_still_allows_only_one_path() {
    assert_eq!(
        parse(args(&["a", "--", "b"])),
        Err(LaunchError::UnexpectedArgument("b".into()))
    );
    assert_eq!(
        parse(args(&["--", "a", "b"])),
        Err(LaunchError::UnexpectedArgument("b".into()))
    );
}

#[test]
fn a_separator_after_the_path_is_harmless() {
    assert_eq!(parse(args(&["a", "--"])), open("a"));
}

#[test]
fn a_lone_dash_is_refused() {
    assert_eq!(
        parse(args(&["-"])),
        Err(LaunchError::UnknownFlag("-".into()))
    );
}

#[cfg(unix)]
#[test]
fn a_non_utf8_dash_leading_path_after_the_separator_keeps_its_bytes() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let raw = OsStr::from_bytes(b"-\xff").to_os_string();
    assert_eq!(
        parse(vec![OsString::from("--"), raw.clone()]),
        Ok(Launch::Open {
            path: Some(raw.into())
        })
    );
}

#[test]
fn the_usage_names_the_binary_it_is_printed_for() {
    for bin in ["placemat", "placemat-app"] {
        let text = usage(bin);
        assert!(
            text.starts_with(&format!("Usage: {bin} [PATH]\n")),
            "{text}"
        );
    }
    assert_eq!(
        usage("placemat").replacen("placemat", "placemat-app", 1),
        usage("placemat-app"),
        "the two usages differ only in the name on the first line"
    );
}

#[test]
fn the_usage_text_is_what_v0_2_0_printed() {
    assert_eq!(
        usage("placemat"),
        "Usage: placemat [PATH]\n\nOpens Placemat, a repo-native whiteboard.\n\nArguments:\n  \
         [PATH]  A .board file to open\n  --      End options, so PATH may start with '-'\n\n\
         Options:\n  -h, --help     Print this help\n  -V, --version  Print the version"
    );
}

#[test]
fn the_usage_explains_the_separator() {
    let usage = usage("placemat");
    assert!(usage.contains("--  "), "{usage}");
    assert!(usage.contains("start with '-'"), "{usage}");
}

#[test]
fn a_display_is_a_non_empty_wayland_or_x11_variable() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, val)| OsString::from(val))
        }
    };
    assert!(has_display(env(&[("WAYLAND_DISPLAY", "wayland-0")])));
    assert!(has_display(env(&[("DISPLAY", ":0")])));
    assert!(has_display(env(&[
        ("DISPLAY", ""),
        ("WAYLAND_DISPLAY", "w")
    ])));
    assert!(!has_display(env(&[("DISPLAY", "")])));
    assert!(!has_display(env(&[
        ("WAYLAND_DISPLAY", ""),
        ("DISPLAY", "")
    ])));
    assert!(!has_display(env(&[])));
}

/// An absolute path on the system the test runs on.
fn absolute(name: &str) -> PathBuf {
    std::path::absolute(name).unwrap()
}

#[test]
fn windows_reopens_the_board_the_installer_passed_on() {
    let board = absolute("my boards/100% & a.board");
    let var = |name: &str| (name == REOPEN_VAR).then(|| board.clone().into_os_string());
    let got = board_to_open(None, Some(Os::Windows), var);
    assert_eq!(got.as_ref(), Some(&board));
}

#[test]
fn a_board_on_the_command_line_wins_over_the_passed_one() {
    let var = |_: &str| Some(absolute("passed.board").into_os_string());
    let named = Some(PathBuf::from("named.board"));
    let got = board_to_open(named.clone(), Some(Os::Windows), var);
    assert_eq!(got, named);
}

#[test]
fn a_passed_board_that_is_missing_or_not_absolute_opens_nothing() {
    for value in [
        None,
        Some(""),
        Some("a.board"),
        Some("--help"),
        Some("../a.board"),
    ] {
        let got = board_to_open(None, Some(Os::Windows), |_| value.map(OsString::from));
        assert_eq!(got, None, "{value:?}");
    }
}

#[test]
fn only_windows_reads_the_passed_board() {
    let var = |_: &str| Some(absolute("passed.board").into_os_string());
    for os in [Some(Os::Linux), Some(Os::Macos), None] {
        assert_eq!(board_to_open(None, os, var), None, "{os:?}");
    }
}

// An app of one version hands the board to an app of another, so the name cannot change.
#[test]
fn the_variable_keeps_its_name() {
    assert_eq!(REOPEN_VAR, "PLACEMAT_REOPEN");
}
