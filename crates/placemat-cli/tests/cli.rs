//! The command line's grammar, as tables over the clap definition.

use std::ffi::OsString;

use clap::Parser as _;
use clap::error::ErrorKind;
use placemat_cli::{Cli, Command, Shell};

const HIDDEN: [&str; 3] = ["export", "mcp", "update"];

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
fn completions_takes_one_of_three_shells() {
    let rows = [
        ("bash", Shell::Bash),
        ("fish", Shell::Fish),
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
        (&["completions", "powershell"], ErrorKind::InvalidValue),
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
        for shell in ["bash", "fish", "zsh"] {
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
