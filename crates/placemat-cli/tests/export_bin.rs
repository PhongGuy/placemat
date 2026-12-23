//! The built `placemat export`: what it writes, where, and how it exits. It needs no window, no
//! display and no app beside it, so a run gets a working folder and nothing else.

use std::path::Path;
use std::process::{Command, Output, Stdio};

use placemat_core::board;
use placemat_core::export::{self, Format, Options, PNG_SCALE};

/// One plain box.
pub const BOX: &str = r##"placemat-board version=1

rect "a" {
    at 0 0
    seed 1
    size 200 100
    fill none
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a1"
}
"##;

/// `BOX`'s element as box `i` at `x`: 4,000 units square, thinly outlined and cross-hatched.
fn rect_node(i: usize, x: usize) -> String {
    let (_, node) = BOX.split_once("\n\n").unwrap();
    node.replace("\"a\"", &format!("\"b{i}\""))
        .replace("at 0 0", &format!("at {x} 0"))
        .replace("size 200 100", "size 4000 4000")
        .replace("fill none", "fill \"#a5d8ff\" style=cross-hatch")
        .replace("width=2", "width=0.1")
        .replace("\"a1\"", &format!("\"b{i:03}1\""))
}

/// `count` cross-hatched boxes of 4,000 units, `step` units apart; too much for an SVG as well.
fn hatched_boxes(count: usize, step: usize) -> String {
    let (head, _) = BOX.split_once('\n').unwrap();
    let mut text = format!("{head}\n");
    for i in 0..count {
        text += &rect_node(i, i * step);
    }
    text
}

/// `placemat export <args>` in `dir`, with no display named.
pub fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_placemat"));
    command
        .arg("export")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null());
    command.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
    command
}

pub fn run(dir: &Path, args: &[&str]) -> Output {
    command(dir, args).output().unwrap()
}

/// A working folder holding `sub/` and each named file with its text.
pub fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    for (name, text) in files {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    dir
}

pub fn names(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<String> = entries
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

pub fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// What the core renders for `text` in this process: the bytes the command must write.
pub fn rendered(text: &str, format: Format, scale: u8) -> Vec<u8> {
    let loaded = board::load(text.as_bytes()).unwrap();
    export::render(&loaded.board, format, scale, &Options::default(), &|| false)
        .unwrap()
        .0
}

#[test]
fn both_formats_are_written_in_silence_typed_or_by_default() {
    let (svg, png) = (Format::Svg, Format::Png);
    let rows: [(&[&str], &str, Format, u8); 5] = [
        (&["plan.board"], "plan.svg", svg, PNG_SCALE),
        (&["plan.board", "-f", "png"], "plan.png", png, PNG_SCALE),
        (
            &["plan.board", "-o", "sub/out.svg"],
            "sub/out.svg",
            svg,
            PNG_SCALE,
        ),
        (
            &["-o", "out.PNG", "--scale", "1", "--", "plan.board"],
            "out.PNG",
            png,
            1,
        ),
        (
            &["plan.board", "-f", "png", "-o", "out.bin"],
            "out.bin",
            png,
            PNG_SCALE,
        ),
    ];
    for (args, name, format, scale) in rows {
        let dir = folder(&[("plan.board", BOX)]);
        let out = run(dir.path(), args);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {}", stderr(&out));
        assert!(
            out.stdout.is_empty() && out.stderr.is_empty(),
            "{args:?}: {out:?}"
        );
        let written = std::fs::read(dir.path().join(name)).unwrap();
        assert!(
            written == rendered(BOX, format, scale),
            "{args:?}: the bytes differ"
        );
    }
}

#[test]
fn standard_output_carries_only_the_image() {
    let rows: [(&[&str], Format); 2] = [
        (&["plan.board", "-o", "-"], Format::Svg),
        (&["plan.board", "-f", "png", "-o", "-"], Format::Png),
    ];
    for (args, format) in rows {
        let dir = folder(&[("plan.board", BOX)]);
        let out = run(dir.path(), args);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {}", stderr(&out));
        assert!(
            out.stdout == rendered(BOX, format, PNG_SCALE),
            "{args:?}: the bytes differ"
        );
        assert!(out.stderr.is_empty(), "{args:?}: {}", stderr(&out));
        assert_eq!(names(dir.path()), ["plan.board", "sub"], "{args:?}");
    }
}

#[test]
fn an_existing_output_is_replaced_and_no_temp_file_stays() {
    let dir = folder(&[("plan.board", BOX), ("out.svg", "old")]);
    let out = run(dir.path(), &["plan.board", "-o", "out.svg"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let written = std::fs::read(dir.path().join("out.svg")).unwrap();
    assert!(
        written == rendered(BOX, Format::Svg, PNG_SCALE),
        "the bytes differ"
    );
    assert_eq!(names(dir.path()), ["out.svg", "plan.board", "sub"]);
}

#[test]
fn an_empty_board_exits_1_and_creates_nothing() {
    let dir = folder(&[("empty.board", "placemat-board version=1\n")]);
    for args in [
        &["empty.board"][..],
        &["empty.board", "-f", "png", "-o", "out.png"],
    ] {
        let out = run(dir.path(), args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(
            stderr(&out),
            "placemat: cannot export \"empty.board\": the board is empty\n"
        );
        assert!(out.stdout.is_empty(), "{args:?}");
    }
    assert_eq!(names(dir.path()), ["empty.board", "sub"]);
}

#[test]
fn a_png_past_the_limits_says_to_try_svg() {
    // 9000 units wide is over 16,384 px at 2x.
    let wide = BOX.replace("size 200 100", "size 9000 100");
    let dir = folder(&[("wide.board", wide.as_str())]);
    let out = run(dir.path(), &["wide.board", "-f", "png"]);
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    let head = "placemat: cannot export \"wide.board\": the board is too large to export (";
    assert!(
        err.starts_with(head) && err.ends_with("); try -f svg\n"),
        "{err}"
    );
    assert_eq!(names(dir.path()), ["sub", "wide.board"]);
    let svg = run(dir.path(), &["wide.board"]);
    assert_eq!(svg.status.code(), Some(0), "{}", stderr(&svg));
}

#[test]
fn a_png_that_would_not_fit_as_svg_either_gets_no_hint() {
    // Stacked, the detail stops the PNG; spread out, its pixels do. The SVG is too big for both.
    for (name, step) in [("stacked", 0), ("spread", 5000)] {
        let text = hatched_boxes(300, step);
        let dir = folder(&[("big.board", text.as_str())]);
        let out = run(dir.path(), &["big.board"]);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{name}: the SVG fits: {}",
            stderr(&out)
        );
        let out = run(dir.path(), &["big.board", "-f", "png"]);
        let err = stderr(&out);
        assert_eq!(out.status.code(), Some(1), "{name}: {err}");
        assert!(
            err.contains("the board is too large to export ("),
            "{name}: {err}"
        );
        assert!(
            err.ends_with(")\n") && !err.contains("svg"),
            "{name}: {err}"
        );
        assert_eq!(names(dir.path()), ["big.board", "sub"], "{name}");
    }
}

#[test]
fn a_board_that_does_not_load_exits_1_with_its_text_made_safe() {
    // An unknown fill style is quoted back by the loader; this one holds a terminal escape.
    let bad = BOX.replace("fill none", r##"fill "#a5d8ff" style="ba\u{1b}[31md""##);
    let dir = folder(&[("bad.board", bad.as_str())]);
    let out = run(dir.path(), &["bad.board"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stderr(&out),
        "placemat: cannot export \"bad.board\": invalid board at line 7, column 20: \
         unknown value `ba<U+001B>[31md`\n"
    );
    assert_eq!(names(dir.path()), ["bad.board", "sub"]);
}

#[test]
fn usage_errors_exit_2_and_write_nothing() {
    let dir = folder(&[("plan.board", BOX), ("pic.board", BOX)]);
    let rows: [(&[&str], &str); 5] = [
        (&["nope.board"], r#"no such file "nope.board""#),
        (
            &["sub"],
            r#""sub" is a folder; export takes one .board file"#,
        ),
        (
            &["plan.board", "-o", "out.txt"],
            r#"cannot tell the format of "out.txt"; end it in .svg or .png, or pass -f"#,
        ),
        (
            &["plan.board", "-f", "png", "-o", "out.svg"],
            r#"-f png does not match "out.svg""#,
        ),
        (
            &["plan.board", "--scale", "2"],
            "--scale applies to PNG only",
        ),
    ];
    for (args, message) in rows {
        let out = run(dir.path(), args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(stderr(&out), format!("placemat: {message}\n"), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
    let claps: [&[&str]; 4] = [
        &[],
        &["plan.board", "--scale", "3"],
        &["plan.board", "-f", "pdf"],
        &["plan.board", "pic.board"],
    ];
    for args in claps {
        let out = run(dir.path(), args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(
            stderr(&out).starts_with("error:"),
            "{args:?}: {}",
            stderr(&out)
        );
    }
    assert_eq!(names(dir.path()), ["pic.board", "plan.board", "sub"]);
}

// `placemat export b.board -o - | head -c 1`: a cut image is lost data, so this is a failure.
#[cfg(unix)]
#[test]
fn a_closed_pipe_exits_1() {
    let dir = folder(&[("plan.board", BOX)]);
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let out = command(dir.path(), &["plan.board", "-o", "-"])
        .stdout(writer)
        .output()
        .unwrap();
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.starts_with("placemat: cannot write the export: "),
        "{err}"
    );
    assert_eq!(err.lines().count(), 1, "{err}");
}
