//! The command line's grammar, as tables over the clap definition.

use std::ffi::OsString;

use clap::Parser as _;
use clap::error::ErrorKind;
use placemat_cli::{Cli, Command, Shell};
use placemat_core::export::Format;

const HIDDEN: [&str; 1] = ["update"];

fn parse(list: &[&str]) -> Result<Cli, clap::Error> {
    Cli::try_parse_from(std::iter::once("placemat").chain(list.iter().copied()))
}

fn open(path: &str) -> Option<Command> {
    Some(Command::Open { path: path.into() })
}

#[test]
fn no_arguments_name_no_board() {
    let cli = parse(&[]).unwrap();
    assert_eq!((cli.path, cli.command), (None, None));
}

#[test]
fn a_bare_word_is_a_path_unless_it_is_a_subcommand() {
    let rows: [(&[&str], &str); 5] = [
        (&["a.board"], "a.board"),
        (&["./open"], "./open"),
        (&["--", "open"], "open"),
        (&["--", "-notes.board"], "-notes.board"),
        (&["opened.board"], "opened.board"),
    ];
    for (row, path) in rows {
        let cli = parse(row).unwrap();
        assert_eq!(cli.path, Some(OsString::from(path)), "{row:?}");
        assert_eq!(cli.command, None, "{row:?}");
    }
}

#[test]
fn open_takes_exactly_one_path() {
    let rows: [(&[&str], &str); 3] = [
        (&["open", "a.board"], "a.board"),
        (&["open", "--", "-x.board"], "-x.board"),
        (&["open", "open"], "open"),
    ];
    for (row, path) in rows {
        let cli = parse(row).unwrap();
        assert_eq!(cli.command, open(path), "{row:?}");
        assert_eq!(cli.path, None, "{row:?}");
    }
    let missing = parse(&["open"]).unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::MissingRequiredArgument);
    assert_eq!(missing.exit_code(), 2);
}

#[test]
fn usage_errors_exit_2() {
    let rows: [&[&str]; 4] = [
        &["--bogus"],
        &["a.board", "b.board"],
        &["open", "a.board", "b.board"],
        &["open", "--bogus"],
    ];
    for row in rows {
        let error = parse(row).unwrap_err();
        assert_eq!(error.exit_code(), 2, "{row:?}");
        assert!(error.use_stderr(), "{row:?}");
    }
}

#[test]
fn a_hidden_word_swallows_everything_after_it() {
    for word in HIDDEN {
        let rows: [&[&str]; 5] = [
            &[],
            &["x"],
            &["--help"],
            &["-h"],
            &["a", "--flag", "--", "-b"],
        ];
        for rest in rows {
            let mut line = vec![word];
            line.extend_from_slice(rest);
            let cli = parse(&line).unwrap_or_else(|e| panic!("{line:?}: {e}"));
            let command = cli.command.unwrap();
            assert_eq!(command.unavailable(), Some(word), "{line:?}");
        }
    }
    assert_eq!(open("a").unwrap().unavailable(), None);
}

#[test]
fn completions_takes_one_of_four_shells() {
    let rows = [
        ("bash", Shell::Bash),
        ("fish", Shell::Fish),
        ("powershell", Shell::Powershell),
        ("zsh", Shell::Zsh),
    ];
    for (name, shell) in rows {
        let cli = parse(&["completions", name]).unwrap();
        let command = cli.command.unwrap();
        assert_eq!(command, Command::Completions { shell }, "{name}");
        assert_eq!(command.unavailable(), None, "{name}");
        assert_eq!(cli.path, None, "{name}");
    }
}

#[test]
fn completions_without_a_known_shell_is_a_usage_error() {
    let rows: [(&[&str], ErrorKind); 6] = [
        (&["completions"], ErrorKind::MissingRequiredArgument),
        (&["completions", "tcsh"], ErrorKind::InvalidValue),
        (&["completions", "pwsh"], ErrorKind::InvalidValue),
        (&["completions", "elvish"], ErrorKind::InvalidValue),
        (&["completions", "Bash"], ErrorKind::InvalidValue),
        (&["completions", "bash", "zsh"], ErrorKind::UnknownArgument),
    ];
    for (row, kind) in rows {
        let error = parse(row).unwrap_err();
        assert_eq!(error.kind(), kind, "{row:?}");
        assert_eq!(error.exit_code(), 2, "{row:?}");
        assert!(error.use_stderr(), "{row:?}");
    }
}

#[test]
fn help_for_completions_names_the_shells() {
    for row in [&["help", "completions"][..], &["completions", "--help"]] {
        let help = parse(row).unwrap_err();
        assert_eq!(help.kind(), ErrorKind::DisplayHelp, "{row:?}");
        assert_eq!(help.exit_code(), 0, "{row:?}");
        let text = help.to_string();
        assert!(text.contains("Print a shell completion script"), "{text}");
        assert!(text.contains("<SHELL>"), "{text}");
        assert!(!text.contains("Not available"), "{text}");
        for shell in ["bash", "fish", "powershell", "zsh"] {
            assert!(text.contains(shell), "{shell} is not named:\n{text}");
        }
    }
}

#[test]
fn help_lists_open_and_completions_and_hides_the_rest() {
    for row in [&["--help"][..], &["-h"], &["help"]] {
        let help = parse(row).unwrap_err();
        assert_eq!(help.kind(), ErrorKind::DisplayHelp, "{row:?}");
        assert_eq!(help.exit_code(), 0, "{row:?}");
        let text = help.to_string();
        assert!(text.contains("Usage: placemat"), "{text}");
        assert!(
            text.lines().any(|l| l.trim_start().starts_with("open ")),
            "{text}"
        );
        assert!(
            text.lines()
                .any(|l| l.trim_start().starts_with("completions ")),
            "{text}"
        );
        assert!(
            text.contains("Exit status 0 means the app was started, not that the board opened."),
            "{text}"
        );
        for word in HIDDEN {
            assert!(
                !text.lines().any(|l| l.trim_start().starts_with(word)),
                "{word} is listed:\n{text}"
            );
        }
    }
}

#[test]
fn help_for_a_hidden_word_says_it_is_not_available() {
    for word in HIDDEN {
        let help = parse(&["help", word]).unwrap_err();
        assert_eq!(help.kind(), ErrorKind::DisplayHelp, "{word}");
        assert_eq!(help.exit_code(), 0, "{word}");
        assert!(
            help.to_string().contains("Not available in this version"),
            "{word}: {help}"
        );
    }
}

#[test]
fn version_prints_the_name_and_the_version() {
    for row in [&["--version"][..], &["-V"]] {
        let version = parse(row).unwrap_err();
        assert_eq!(version.kind(), ErrorKind::DisplayVersion);
        assert_eq!(
            version.to_string(),
            format!("placemat {}\n", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[cfg(unix)]
#[test]
fn a_non_utf8_path_is_kept_as_given() {
    use std::os::unix::ffi::OsStringExt as _;
    let raw = OsString::from_vec(b"caf\xff.board".to_vec());
    let cli = Cli::try_parse_from([OsString::from("placemat"), raw.clone()]).unwrap();
    assert_eq!(cli.path, Some(raw.clone()));
    let cli =
        Cli::try_parse_from([OsString::from("placemat"), "open".into(), raw.clone()]).unwrap();
    assert_eq!(cli.command, Some(Command::Open { path: raw }));
}

const EXIT_CODES: &str = "Exit status 0 means the image was written, 1 that the board could not \
                          be exported or the image could not be written, 2 that the command line \
                          was refused.";

fn export(
    board: &str,
    format: Option<Format>,
    output: Option<&str>,
    scale: Option<u8>,
) -> Option<Command> {
    Some(Command::Export {
        board: board.into(),
        format,
        output: output.map(OsString::from),
        scale,
    })
}

#[test]
fn export_takes_one_board_a_format_an_output_and_a_scale() {
    let (svg, png) = (Some(Format::Svg), Some(Format::Png));
    let rows: [(&[&str], Option<Command>); 10] = [
        (&["export", "a.board"], export("a.board", None, None, None)),
        (
            &["export", "-f", "png", "a.board"],
            export("a.board", png, None, None),
        ),
        (
            &["export", "a.board", "--format=svg"],
            export("a.board", svg, None, None),
        ),
        (
            &["export", "a.board", "-fpng"],
            export("a.board", png, None, None),
        ),
        (
            &["export", "a.board", "-o", "-"],
            export("a.board", None, Some("-"), None),
        ),
        (
            &["export", "a.board", "-o", ""],
            export("a.board", None, Some(""), None),
        ),
        (
            &["export", "a.board", "--output", "x.svg", "--scale", "1"],
            export("a.board", None, Some("x.svg"), Some(1)),
        ),
        (
            &["export", "--scale", "2", "--", "-odd.board"],
            export("-odd.board", None, None, Some(2)),
        ),
        (
            &["export", "--", "a.board"],
            export("a.board", None, None, None),
        ),
        (&["export", "export"], export("export", None, None, None)),
    ];
    for (row, want) in rows {
        let cli = parse(row).unwrap_or_else(|e| panic!("{row:?}: {e}"));
        assert_eq!(cli.command, want, "{row:?}");
        assert_eq!(cli.path, None, "{row:?}");
        assert_eq!(
            cli.command.as_ref().and_then(Command::unavailable),
            None,
            "{row:?}"
        );
    }
}

#[test]
fn export_s_usage_errors_are_clap_s() {
    let rows: [(&[&str], ErrorKind); 8] = [
        (&["export"], ErrorKind::MissingRequiredArgument),
        (&["export", "a.board", "-f", "pdf"], ErrorKind::InvalidValue),
        (&["export", "a.board", "-f", "PNG"], ErrorKind::InvalidValue),
        (
            &["export", "a.board", "--scale", "3"],
            ErrorKind::ValueValidation,
        ),
        (
            &["export", "a.board", "--scale", "0"],
            ErrorKind::ValueValidation,
        ),
        (
            &["export", "a.board", "b.board"],
            ErrorKind::UnknownArgument,
        ),
        (
            &["export", "a.board", "-o", "-x.svg"],
            ErrorKind::UnknownArgument,
        ),
        (
            &["export", "a.board", "--bogus"],
            ErrorKind::UnknownArgument,
        ),
    ];
    for (row, kind) in rows {
        let error = parse(row).unwrap_err();
        assert_eq!(error.kind(), kind, "{row:?}");
        assert_eq!(error.exit_code(), 2, "{row:?}");
        assert!(error.use_stderr(), "{row:?}");
    }
}

#[test]
fn help_for_export_names_the_formats_and_the_exit_codes() {
    for row in [
        &["help", "export"][..],
        &["export", "--help"],
        &["export", "-h"],
    ] {
        let help = parse(row).unwrap_err();
        assert_eq!(help.kind(), ErrorKind::DisplayHelp, "{row:?}");
        assert_eq!(help.exit_code(), 0, "{row:?}");
        let text = help.to_string();
        let parts = [
            "Usage: placemat export [OPTIONS] <BOARD>",
            "[possible values: svg, png]",
            "--output <OUT>",
            "--scale <N>",
            EXIT_CODES,
        ];
        for part in parts {
            assert!(text.contains(part), "{part}:\n{text}");
        }
        assert!(!text.contains("Not available"), "{text}");
    }
}

#[test]
fn help_for_export_states_the_defaults() {
    let help = parse(&["export", "--help"]).unwrap_err().to_string();
    // However the help is wrapped, the sentences read the same.
    let text = help.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts = [
        "or SVG with no -o or with -o -",
        "Without it: the board's name with the format's extension, in the current folder",
        "PNG only, 2 when not given",
    ];
    for part in parts {
        assert!(text.contains(part), "{part}:\n{help}");
    }
}

#[cfg(unix)]
#[test]
fn export_keeps_a_non_utf8_board_as_given() {
    use std::os::unix::ffi::OsStringExt as _;
    let raw = OsString::from_vec(b"caf\xff.board".to_vec());
    let cli =
        Cli::try_parse_from([OsString::from("placemat"), "export".into(), raw.clone()]).unwrap();
    assert!(matches!(cli.command, Some(Command::Export { board, .. }) if board == raw));
}

#[test]
fn help_lists_export() {
    let text = parse(&["--help"]).unwrap_err().to_string();
    assert!(
        text.lines().any(|l| l.trim_start().starts_with("export ")),
        "{text}"
    );
}

fn mcp(root: Option<&str>, read_only: bool) -> Option<Command> {
    Some(Command::Mcp {
        root: root.map(OsString::from),
        read_only,
    })
}

#[test]
fn mcp_takes_an_optional_root_and_a_read_only_flag() {
    let rows: [(&[&str], Option<Command>); 6] = [
        (&["mcp"], mcp(None, false)),
        (&["mcp", "repo"], mcp(Some("repo"), false)),
        (&["mcp", "--read-only"], mcp(None, true)),
        (&["mcp", "repo", "--read-only"], mcp(Some("repo"), true)),
        (
            &["mcp", "--read-only", "--", "-odd"],
            mcp(Some("-odd"), true),
        ),
        (&["mcp", "mcp"], mcp(Some("mcp"), false)),
    ];
    for (row, want) in rows {
        let cli = parse(row).unwrap_or_else(|e| panic!("{row:?}: {e}"));
        assert_eq!(cli.command, want, "{row:?}");
        assert_eq!(cli.path, None, "{row:?}");
        assert_eq!(
            cli.command.as_ref().and_then(Command::unavailable),
            None,
            "{row:?}"
        );
    }
    for row in [&["mcp", "a", "b"][..], &["mcp", "--bogus"]] {
        let error = parse(row).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::UnknownArgument, "{row:?}");
        assert_eq!(error.exit_code(), 2, "{row:?}");
    }
}

/// One line per exit status, then the signals.
const MCP_EXIT_CODES: &str = "Exit status 1 means the connection failed before the initialize reply \
                              was sent (standard input closed before initialize, or standard \
                              output closed before the reply).\n\
                              Exit status 0 means the client closed standard input at any point \
                              after the reply, including before initialized.\n\
                              Exit status 2 means the folder or the command line was refused, or \
                              the server could not start.\n\
                              On Unix, 129, 130 or 143 means that SIGHUP, SIGINT or SIGTERM \
                              stopped it.";

#[test]
fn help_lists_mcp_and_its_own_help_names_the_root_and_the_exit_codes() {
    let top = parse(&["--help"]).unwrap_err().to_string();
    assert!(
        top.lines().any(|l| l.trim_start().starts_with("mcp ")),
        "{top}"
    );
    for row in [&["help", "mcp"][..], &["mcp", "--help"], &["mcp", "-h"]] {
        let help = parse(row).unwrap_err();
        assert_eq!(help.kind(), ErrorKind::DisplayHelp, "{row:?}");
        assert_eq!(help.exit_code(), 0, "{row:?}");
        let text = help.to_string();
        for part in [
            "[ROOT]",
            "--read-only",
            "the tools that write",
            MCP_EXIT_CODES,
        ] {
            assert!(text.contains(part), "{part} is missing:\n{text}");
        }
        assert!(!text.contains("Not available"), "{text}");
    }
}
