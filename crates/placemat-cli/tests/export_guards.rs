//! The output path guards: alone, in `decide`'s order, and through the binary.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use placemat_cli::export::{Refusal, check_output, decide, plan_output};
use placemat_core::export::Format;

use crate::export_bin::{BOX, folder, names, run, stderr};

/// What a guard said, as the text after `placemat: ` and the exit code; `None` when it passed.
fn said(result: Result<(), Refusal>) -> Option<(String, u8)> {
    result.err().map(|r| (r.to_string(), r.exit_code()))
}

/// The judgement of the file a write to `out` would replace, without the path it settles.
fn check_existing(out: &Path, board: &Path) -> Result<(), Refusal> {
    plan_output(out, board).map(drop)
}

fn usage(text: String) -> Option<(String, u8)> {
    Some((text, 2))
}

fn itself(out: &Path) -> Option<(String, u8)> {
    usage(format!("{out:?} is the board itself; name another file"))
}

/// `sub/`, two boards, a board stored as `plan.txt`, and an old image.
fn files() -> tempfile::TempDir {
    folder(&[
        ("plan.board", BOX),
        ("other.board", BOX),
        ("plan.txt", BOX),
        ("old.svg", "old"),
    ])
}

/// `path` with `tail` added to its text, the way a closing separator is typed.
fn with_tail(path: &Path, tail: &str) -> PathBuf {
    let mut text = path.as_os_str().to_owned();
    text.push(tail);
    PathBuf::from(text)
}

#[test]
fn an_output_that_can_be_written_passes() {
    let dir = files();
    let d = dir.path();
    for out in [
        d.join("new.svg"),
        d.join("old.svg"),
        d.join("sub").join("x.png"),
        PathBuf::from("a-bare-name.svg"),
    ] {
        assert_eq!(said(check_output(&out)), None, "{out:?}");
    }
}

#[test]
fn an_output_is_refused_in_the_table_s_order() {
    let dir = files();
    let d = dir.path();
    let empty = usage("-o needs a file name, or - for standard output".to_owned());
    assert_eq!(said(check_output(Path::new(""))), empty);
    let separator = std::path::MAIN_SEPARATOR.to_string();
    let folders = [
        d.join("sub"),
        with_tail(&d.join("sub"), "/"),
        with_tail(&d.join("sub"), &separator),
    ];
    for out in folders {
        let want = usage(format!("{out:?} is a folder; name the file to write"));
        assert_eq!(said(check_output(&out)), want, "{out:?}");
    }
    // A closing separator names a folder; one that is not there is said to be missing.
    let missing = [
        with_tail(&d.join("new"), "/"),
        with_tail(&d.join("new"), &separator),
        with_tail(&d.join("x.board"), "/"),
        with_tail(&d.join("old.svg"), "/"),
    ];
    for out in missing {
        let want = usage(format!("no folder {out:?}; name the file to write"));
        assert_eq!(said(check_output(&out)), want, "{out:?}");
    }
    let boards = [
        d.join("x.board"),
        d.join("x.BOARD"),
        d.join("missing").join("x.Board"),
        d.join(".board"),
        d.join(".BOARD"),
    ];
    for out in boards {
        let want = usage(format!("{out:?} is a board; an export never replaces one"));
        assert_eq!(said(check_output(&out)), want, "{out:?}");
    }
    for out in [
        d.join("missing").join("x.svg"),
        d.join("old.svg").join("x.svg"),
    ] {
        let want = usage(format!("no folder to write {out:?} in"));
        assert_eq!(said(check_output(&out)), want, "{out:?}");
    }
}

#[test]
fn among_real_files_only_the_board_itself_is_refused() {
    let dir = files();
    let d = dir.path();
    let board = d.join("plan.txt");
    for out in [d.join("new.svg"), d.join("old.svg")] {
        assert_eq!(said(check_existing(&out, &board)), None, "{out:?}");
    }
    // The same file under another spelling of its path; on Windows the resolved paths decide.
    for out in [board.clone(), d.join("sub").join("..").join("plan.txt")] {
        assert_eq!(said(check_existing(&out, &board)), itself(&out), "{out:?}");
    }
    // Another case of the name is the board only where the folder ignores case.
    let shouted = d.join("PLAN.TXT");
    let want = if shouted.exists() {
        itself(&shouted)
    } else {
        None
    };
    assert_eq!(said(check_existing(&shouted, &board)), want);
}

#[cfg(unix)]
#[test]
fn a_link_is_judged_by_the_file_it_would_replace() {
    use std::os::unix::fs::symlink;
    let dir = files();
    let d = dir.path();
    let (alias, hard, dangling) = (
        d.join("alias.svg"),
        d.join("hard.svg"),
        d.join("dangling.svg"),
    );
    symlink(d.join("plan.txt"), &alias).unwrap();
    std::fs::hard_link(d.join("plan.txt"), &hard).unwrap();
    symlink(d.join("nowhere"), &dangling).unwrap();
    // A board under another extension is known only by being the input.
    for out in [&alias, &hard] {
        assert_eq!(
            said(check_existing(out, &d.join("plan.txt"))),
            itself(out),
            "{out:?}"
        );
    }
    assert_eq!(said(check_existing(&alias, &d.join("plan.board"))), None);
    // A link to nothing is not a usage error: it exits 1, as the save would have.
    let not_a_file = placemat_core::board::SaveError::NotAFile;
    let want = Some((format!("cannot write {dangling:?}: {not_a_file}"), 1));
    assert_eq!(said(check_existing(&dangling, &d.join("plan.board"))), want);
}

// `Path::extension` gives a file named exactly `.board` none, yet a link to it is a link to a board.
#[cfg(unix)]
#[test]
fn a_link_to_a_file_named_board_is_a_link_to_a_board() {
    let dir = folder(&[(".board", BOX), ("plan.board", BOX)]);
    let d = dir.path();
    let out = d.join("out.svg");
    std::os::unix::fs::symlink(d.join(".board"), &out).unwrap();
    let want = usage(format!(
        "{out:?} is a link to a board; an export never replaces one"
    ));
    assert_eq!(said(check_existing(&out, &d.join("plan.board"))), want);
}

// In the package directory: `Cargo.toml` is a regular file and `src` a folder.
#[test]
fn the_guards_come_between_the_board_and_the_format() {
    let png = Some(Format::Png);
    let rows: [(Option<Format>, &str, Option<u8>, &str); 5] = [
        (
            None,
            "",
            Some(1),
            "-o needs a file name, or - for standard output",
        ),
        (
            None,
            "src",
            Some(1),
            r#""src" is a folder; name the file to write"#,
        ),
        (
            png,
            "missing/x.board",
            None,
            r#""missing/x.board" is a board; an export never replaces one"#,
        ),
        (
            None,
            "missing/out.txt",
            None,
            r#"no folder to write "missing/out.txt" in"#,
        ),
        (
            Some(Format::Svg),
            "Cargo.toml",
            None,
            r#""Cargo.toml" is the board itself; name another file"#,
        ),
    ];
    for (format, output, scale, want) in rows {
        let refusal = decide(
            OsStr::new("Cargo.toml"),
            format,
            Some(OsStr::new(output)),
            scale,
            true,
        );
        let refusal = refusal
            .err()
            .unwrap_or_else(|| panic!("-o {output:?} passed"));
        assert_eq!(
            (refusal.to_string(), refusal.exit_code()),
            (want.to_owned(), 2),
            "-o {output:?}"
        );
    }
    let missing = decide(
        OsStr::new("nope.board"),
        None,
        Some(OsStr::new("")),
        None,
        false,
    )
    .unwrap_err();
    assert_eq!(missing.to_string(), r#"no such file "nope.board""#);
}

#[test]
fn guarded_outputs_exit_2_and_write_nothing() {
    let dir = folder(&[("plan.board", BOX), ("pic.board", BOX), ("plan.txt", BOX)]);
    // The default name of `pic.board` is taken by a folder.
    std::fs::create_dir(dir.path().join("pic.svg")).unwrap();
    let before = names(dir.path());
    let rows: [(&[&str], &str); 6] = [
        (
            &["plan.board", "-o", "sub/"],
            r#""sub/" is a folder; name the file to write"#,
        ),
        (
            &["plan.board", "-o", "nd/"],
            r#"no folder "nd/"; name the file to write"#,
        ),
        (
            &["plan.board", "-o", "x.BOARD"],
            r#""x.BOARD" is a board; an export never replaces one"#,
        ),
        (
            &["plan.board", "-o", "missing/x.svg"],
            r#"no folder to write "missing/x.svg" in"#,
        ),
        (
            &["pic.board"],
            r#""pic.svg" is a folder; name the file to write"#,
        ),
        (
            &["plan.txt", "-f", "svg", "-o", "./plan.txt"],
            r#""./plan.txt" is the board itself; name another file"#,
        ),
    ];
    for (args, message) in rows {
        let out = run(dir.path(), args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(stderr(&out), format!("placemat: {message}\n"), "{args:?}");
    }
    assert_eq!(names(dir.path()), before);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("plan.txt")).unwrap(),
        BOX
    );
}

#[cfg(unix)]
#[test]
fn a_link_to_a_board_is_never_written_through() {
    use std::os::unix::fs::symlink;
    let dir = folder(&[("plan.board", BOX), ("other.board", BOX)]);
    let d = dir.path();
    symlink(d.join("plan.board"), d.join("own.svg")).unwrap();
    symlink(d.join("other.board"), d.join("foreign.png")).unwrap();
    // The default name of `plan.board`, too.
    symlink(d.join("other.board"), d.join("plan.svg")).unwrap();
    let rows: [(&[&str], &str); 3] = [
        (&["plan.board", "-o", "own.svg"], "own.svg"),
        (&["plan.board", "-o", "foreign.png"], "foreign.png"),
        (&["plan.board"], "plan.svg"),
    ];
    for (args, name) in rows {
        let out = run(d, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let want =
            format!("placemat: {name:?} is a link to a board; an export never replaces one\n");
        assert_eq!(stderr(&out), want, "{args:?}");
    }
    for board in ["plan.board", "other.board"] {
        assert_eq!(
            std::fs::read_to_string(d.join(board)).unwrap(),
            BOX,
            "{board}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_link_to_nothing_exits_1() {
    let dir = folder(&[("plan.board", BOX)]);
    std::os::unix::fs::symlink(dir.path().join("nowhere"), dir.path().join("out.svg")).unwrap();
    let out = run(dir.path(), &["plan.board", "-o", "out.svg"]);
    assert_eq!(out.status.code(), Some(1));
    let want = "placemat: cannot write \"out.svg\": not a regular file, or a link that cannot be followed\n";
    assert_eq!(stderr(&out), want);
    assert!(
        !dir.path().join("nowhere").exists(),
        "the link's target was created"
    );
}

/// Marks `path` read-only: no write bit on Unix, the read-only attribute on Windows.
pub fn make_read_only(path: &Path) {
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(path, permissions).unwrap();
}

#[test]
fn a_read_only_image_is_not_replaced() {
    let dir = files();
    let d = dir.path();
    let out = d.join("old.svg");
    make_read_only(&out);
    let want = Some((format!("{out:?} is read-only"), 1));
    assert_eq!(said(check_existing(&out, &d.join("plan.board"))), want);
    // Being the board is the graver finding, so it is the one named.
    make_read_only(&d.join("plan.txt"));
    let board = d.join("plan.txt");
    assert_eq!(said(check_existing(&board, &board)), itself(&board));
}

#[cfg(unix)]
#[test]
fn a_read_only_output_exits_1_typed_or_through_a_link() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = folder(&[("plan.board", BOX), ("locked.png", "old")]);
    let d = dir.path();
    let locked = d.join("locked.png");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o444)).unwrap();
    std::os::unix::fs::symlink(&locked, d.join("alias.png")).unwrap();
    let before = names(d);
    for name in ["locked.png", "alias.png"] {
        let out = run(d, &["plan.board", "-o", name]);
        assert_eq!(out.status.code(), Some(1), "{name}");
        assert_eq!(stderr(&out), format!("placemat: {name:?} is read-only\n"));
    }
    assert_eq!(std::fs::read(&locked).unwrap(), b"old");
    assert_eq!(names(d), before);
}
