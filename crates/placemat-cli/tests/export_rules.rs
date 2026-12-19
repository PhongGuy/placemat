//! Which format and scale an export gets, how each refusal reads, and which comes first.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use placemat_cli::TargetError;
use placemat_cli::export::{Job, Refusal, Sink, decide, infer, scale_for};
use placemat_core::board::SaveError;
use placemat_core::export::{Format, PNG_SCALE};

const NO_FORMAT: &str =
    r#"cannot tell the format of "out.txt"; end it in .svg or .png, or pass -f"#;
const TERMINAL: &str = "a PNG is not written to a terminal; redirect it, or name a file with -o";

#[test]
fn the_format_is_the_flag_or_the_output_s_extension() {
    let (svg, png) = (Format::Svg, Format::Png);
    let rows = [
        (None, None, svg),
        (None, Some("-"), svg),
        (None, Some("out.svg"), svg),
        (None, Some("dir/OUT.PnG"), png),
        (Some(png), None, png),
        (Some(png), Some("-"), png),
        (Some(png), Some("out.txt"), png),
        (Some(svg), Some("out"), svg),
        (Some(png), Some("out.PNG"), png),
    ];
    for (flag, out, want) in rows {
        let got = infer(flag, out.map(OsStr::new)).unwrap_or_else(|e| panic!("{out:?}: {e}"));
        assert_eq!(got, want, "{flag:?} {out:?}");
    }
}

#[test]
fn an_output_that_hides_or_contradicts_the_format_is_refused() {
    let rows = [
        (None, "out.txt", NO_FORMAT),
        (
            None,
            "out",
            r#"cannot tell the format of "out"; end it in .svg or .png, or pass -f"#,
        ),
        (
            Some(Format::Png),
            "out.svg",
            r#"-f png does not match "out.svg""#,
        ),
        (
            Some(Format::Svg),
            "x.PNG",
            r#"-f svg does not match "x.PNG""#,
        ),
    ];
    for (flag, out, want) in rows {
        let refusal = infer(flag, Some(OsStr::new(out))).unwrap_err();
        assert_eq!(refusal.to_string(), want);
        assert_eq!(refusal.exit_code(), 2, "{out}");
    }
}

#[test]
fn a_scale_is_for_a_png_only() {
    assert_eq!(scale_for(Format::Png, None).unwrap(), PNG_SCALE);
    assert_eq!(scale_for(Format::Png, Some(1)).unwrap(), 1);
    assert_eq!(scale_for(Format::Svg, None).unwrap(), PNG_SCALE);
    let refusal = scale_for(Format::Svg, Some(2)).unwrap_err();
    assert_eq!(refusal.to_string(), "--scale applies to PNG only");
}

#[test]
fn each_refusal_reads_as_the_table_says() {
    let os = |s: &str| OsString::from(s);
    let board = |error| Refusal::Board {
        error,
        typed: os("x"),
    };
    let at = || PathBuf::from("/x");
    let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
    let rows: Vec<(Refusal, &str)> = vec![
        (board(TargetError::Missing(at())), r#"no such file "x""#),
        (
            board(TargetError::Folder(at())),
            r#""x" is a folder; export takes one .board file"#,
        ),
        (
            board(TargetError::NotAFile(at())),
            r#""x" is not a regular file"#,
        ),
        (
            board(TargetError::Unreadable(at(), denied)),
            r#"cannot read "x": denied"#,
        ),
        (
            Refusal::EmptyOutput,
            "-o needs a file name, or - for standard output",
        ),
        (
            Refusal::OutputIsFolder(os("out/")),
            r#""out/" is a folder; name the file to write"#,
        ),
        (
            Refusal::OutputIsBoard(os("x.board")),
            r#""x.board" is a board; an export never replaces one"#,
        ),
        (
            Refusal::NoFolder(os("dir/out.svg")),
            r#"no folder to write "dir/out.svg" in"#,
        ),
        (Refusal::UnknownFormat(os("out.txt")), NO_FORMAT),
        (Refusal::ScaleWithSvg, "--scale applies to PNG only"),
        (Refusal::PngToTerminal, TERMINAL),
        (
            Refusal::LinkToBoard(os("pic.svg")),
            r#""pic.svg" is a link to a board; an export never replaces one"#,
        ),
        (
            Refusal::IsTheBoard(os("out.svg")),
            r#""out.svg" is the board itself; name another file"#,
        ),
    ];
    for (refusal, want) in rows {
        assert_eq!(refusal.to_string(), want);
        assert_eq!(refusal.exit_code(), 2, "{want}");
    }
    // The one refusal that is not a usage error: the sentence a save would have given.
    let unwritable = Refusal::Unwritable(os("out.svg"));
    assert_eq!(
        unwritable.to_string(),
        format!("cannot write \"out.svg\": {}", SaveError::NotAFile)
    );
    assert_eq!(unwritable.exit_code(), 1);
    // A terminal escape in a name is printed escaped, never raw.
    let shown = Refusal::NoFolder(os("a\u{1b}[31m/x.svg")).to_string();
    assert!(
        !shown.contains('\u{1b}') && shown.contains("\\u{1b}"),
        "{shown:?}"
    );
}

/// A command line: BOARD, `-f`, `-o`, `--scale`, and whether standard output is a terminal.
type Line = (
    &'static str,
    Option<Format>,
    Option<&'static str>,
    Option<u8>,
    bool,
);

fn decided(line: Line) -> Result<Job, Refusal> {
    let (board, format, output, scale, terminal) = line;
    decide(
        OsStr::new(board),
        format,
        output.map(OsStr::new),
        scale,
        terminal,
    )
}

// Cargo runs tests in the package directory, where `Cargo.toml` is a regular file and `src` a
// folder; `tests/target.rs` leans on the same fact.
#[test]
fn a_line_that_passes_says_what_to_write_and_where() {
    let job = decided(("Cargo.toml", None, None, None, true)).unwrap();
    assert!(job.board.is_absolute(), "{:?}", job.board);
    assert!(
        job.board.ends_with("placemat-cli/Cargo.toml"),
        "{:?}",
        job.board
    );
    assert_eq!((job.format, job.scale), (Format::Svg, PNG_SCALE));
    assert!(
        matches!(&job.sink, Sink::File(out) if out.typed == Path::new("Cargo.svg")),
        "{job:?}"
    );

    let job = decided(("Cargo.toml", None, Some("-"), None, true)).unwrap();
    assert_eq!(job.format, Format::Svg, "an SVG may go to a terminal");
    assert!(matches!(job.sink, Sink::Stdout), "{job:?}");

    let job = decided(("Cargo.toml", Some(Format::Png), Some("-"), Some(1), false)).unwrap();
    assert_eq!((job.format, job.scale), (Format::Png, 1));

    let job = decided(("Cargo.toml", None, Some("no-such-out.PNG"), None, false)).unwrap();
    assert_eq!((job.format, job.scale), (Format::Png, PNG_SCALE));
    assert!(
        matches!(&job.sink, Sink::File(out) if out.typed == Path::new("no-such-out.PNG")),
        "{job:?}"
    );
}

#[test]
fn the_first_refusal_in_the_table_s_order_wins() {
    let png = Some(Format::Png);
    let rows: [(Line, &str); 8] = [
        (
            ("nope.board", None, Some("out.txt"), Some(1), true),
            r#"no such file "nope.board""#,
        ),
        (("", None, None, None, false), r#"no such file """#),
        (
            ("src", png, Some("out.svg"), None, false),
            r#""src" is a folder; export takes one .board file"#,
        ),
        (
            ("Cargo.toml", None, Some("out.txt"), Some(1), false),
            NO_FORMAT,
        ),
        (
            ("Cargo.toml", png, Some("out.svg"), None, false),
            r#"-f png does not match "out.svg""#,
        ),
        (
            ("Cargo.toml", None, Some("out.svg"), Some(1), false),
            "--scale applies to PNG only",
        ),
        (
            ("Cargo.toml", None, Some("-"), Some(1), true),
            "--scale applies to PNG only",
        ),
        (("Cargo.toml", png, Some("-"), None, true), TERMINAL),
    ];
    for (line, want) in rows {
        match decided(line) {
            Ok(job) => panic!("{line:?} passed: {job:?}"),
            Err(refusal) => {
                assert_eq!(refusal.to_string(), want, "{line:?}");
                assert_eq!(refusal.exit_code(), 2, "{line:?}");
            }
        }
    }
}
