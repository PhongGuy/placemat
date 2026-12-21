//! Which paths the command line agrees to hand to the app, and what it says otherwise.

use std::ffi::OsStr;
use std::path::Path;

use placemat_cli::{Form, TargetError, describe, nearest_subcommand, resolve_target};

#[test]
fn an_existing_file_resolves_to_itself() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("a.board");
    std::fs::write(&board, "").unwrap();
    assert_eq!(resolve_target(&board).unwrap(), board);
    // Not a .board and not a board inside: the app reports that, not the command line.
    let other = dir.path().join("notes.txt");
    std::fs::write(&other, "x").unwrap();
    assert_eq!(resolve_target(&other).unwrap(), other);
}

#[test]
fn a_relative_path_is_made_absolute() {
    // Cargo runs tests in the package directory, where the manifest is a regular file.
    let resolved = resolve_target(Path::new("Cargo.toml")).unwrap();
    assert!(resolved.is_absolute(), "{resolved:?}");
    assert!(
        resolved.ends_with("placemat-cli/Cargo.toml"),
        "{resolved:?}"
    );
}

#[test]
fn missing_empty_and_folder_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("gone.board");
    assert!(matches!(resolve_target(&gone), Err(TargetError::Missing(p)) if p == gone));
    assert!(matches!(
        resolve_target(Path::new("")),
        Err(TargetError::Missing(_))
    ));
    assert!(matches!(
        resolve_target(dir.path()),
        Err(TargetError::Folder(p)) if p == dir.path()
    ));
    assert!(matches!(
        resolve_target(Path::new(".")),
        Err(TargetError::Folder(_))
    ));
}

#[cfg(unix)]
#[test]
fn links_are_followed_for_the_check_but_not_resolved() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("a.board");
    std::fs::write(&board, "").unwrap();
    let link = dir.path().join("link.board");
    std::os::unix::fs::symlink(&board, &link).unwrap();
    assert_eq!(resolve_target(&link).unwrap(), link);
    let dangling = dir.path().join("dangling.board");
    std::os::unix::fs::symlink(dir.path().join("nowhere"), &dangling).unwrap();
    assert!(matches!(
        resolve_target(&dangling),
        Err(TargetError::Missing(_))
    ));
}

#[cfg(unix)]
#[test]
fn a_fifo_is_not_a_regular_file() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    assert!(matches!(
        resolve_target(&fifo),
        Err(TargetError::NotAFile(p)) if p == fifo
    ));
}

#[test]
fn only_a_near_miss_of_a_visible_subcommand_gets_a_hint() {
    let rows = [
        ("opn", Some("open")),
        ("oepn", Some("open")),
        ("op", Some("open")),
        ("hlp", Some("help")),
        ("completion", Some("completions")),
        ("compltions", Some("completions")),
        ("board", None),
        ("a.board", None),
        ("exprt", Some("export")),
        ("updat", None),
        ("./opn", None),
        ("dir/opn", None),
        ("mpc", Some("mcp")),
        ("mc", Some("mcp")),
        ("", None),
    ];
    for (word, want) in rows {
        assert_eq!(nearest_subcommand(OsStr::new(word)), want, "{word:?}");
    }
}

#[test]
fn each_refusal_reads_as_the_table_says() {
    let p = || Path::new("/x").to_path_buf();
    let arg = OsStr::new("nope.board");
    assert_eq!(
        describe(&TargetError::Missing(p()), arg, Form::Bare),
        r#"no such file or command "nope.board""#
    );
    assert_eq!(
        describe(&TargetError::Missing(p()), OsStr::new("opn"), Form::Bare),
        r#"no such file or command "opn"; did you mean 'open'?"#
    );
    assert_eq!(
        describe(&TargetError::Missing(p()), OsStr::new("opn"), Form::Open),
        r#"no such file "opn""#
    );
    assert_eq!(
        describe(&TargetError::Missing(p()), OsStr::new(""), Form::Bare),
        r#"no such file or command """#
    );
    assert_eq!(
        describe(&TargetError::Folder(p()), OsStr::new("."), Form::Bare),
        r#""." is a folder; folders open with pages, name a .board file"#
    );
    assert_eq!(
        describe(&TargetError::NotAFile(p()), OsStr::new("pipe"), Form::Open),
        r#""pipe" is not a regular file"#
    );
    let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
    assert_eq!(
        describe(
            &TargetError::Unreadable(p(), denied),
            OsStr::new("a"),
            Form::Bare
        ),
        r#"cannot read "a": denied"#
    );
    // A terminal escape in a name is printed escaped, never raw.
    let shown = describe(
        &TargetError::Missing(p()),
        OsStr::new("a\u{1b}[31m.board"),
        Form::Open,
    );
    assert!(!shown.contains('\u{1b}'), "{shown:?}");
    assert!(shown.contains("\\u{1b}"), "{shown:?}");
}
