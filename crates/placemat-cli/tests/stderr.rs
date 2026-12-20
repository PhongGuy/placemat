//! Standard error that cannot be written to never changes what the command does or how it
//! exits: the std printing macros panic on a failed write, so the crate does not use them.

use std::path::Path;

/// Every `.rs` file under `dir`, with its text.
fn sources(dir: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(sources(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            found.push((path.display().to_string(), text));
        }
    }
    found
}

#[test]
fn the_crate_prints_through_no_macro_that_panics() {
    let files = sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
    assert!(files.len() >= 3, "{}", files.len());
    for (name, text) in files {
        // `print!` and `println!` are found inside the two longer names as well.
        for (number, line) in text.lines().enumerate() {
            assert!(
                !line.contains("print!") && !line.contains("println!"),
                "{name}:{}: {line}",
                number + 1
            );
        }
    }
}

#[cfg(unix)]
mod unwritable {
    use std::process::{Output, Stdio};

    use placemat_core::export::{Format, PNG_SCALE};

    use crate::export_bin::{BOX, command, folder, rendered};
    use crate::export_warnings::core_fixture;

    /// A standard error whose reader is gone, so every write to it fails.
    fn closed_pipe() -> Stdio {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        writer.into()
    }

    /// A standard error on a full device, so every write to it fails.
    #[cfg(target_os = "linux")]
    fn full_device() -> Stdio {
        std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap()
            .into()
    }

    fn sinks() -> Vec<(&'static str, Stdio)> {
        let closed = ("closed pipe", closed_pipe());
        #[cfg(target_os = "linux")]
        return vec![closed, ("/dev/full", full_device())];
        #[cfg(not(target_os = "linux"))]
        vec![closed]
    }

    fn export(dir: &std::path::Path, args: &[&str], sink: Stdio) -> Output {
        command(dir, args).stderr(sink).output().unwrap()
    }

    #[test]
    fn a_usage_error_still_exits_2() {
        let dir = folder(&[("plan.board", BOX)]);
        for args in [&["nope.board"][..], &["plan.board", "-o", "x.board"]] {
            for (name, sink) in sinks() {
                let out = export(dir.path(), args, sink);
                assert_eq!(out.status.code(), Some(2), "{args:?} on a {name}");
            }
        }
    }

    #[test]
    fn a_warned_export_still_exits_0_and_writes_the_image() {
        let repaired = core_fixture("repair/duplicate.board");
        for (name, sink) in sinks() {
            let dir = folder(&[("r.board", repaired.as_str())]);
            let out = export(dir.path(), &["r.board", "-o", "out.svg"], sink);
            assert_eq!(out.status.code(), Some(0), "{name}");
            let written = std::fs::read(dir.path().join("out.svg")).unwrap();
            assert!(
                written == rendered(&repaired, Format::Svg, PNG_SCALE),
                "{name}: the bytes differ"
            );
        }
    }

    #[test]
    fn a_failed_export_still_exits_1() {
        let dir = folder(&[("empty.board", "placemat-board version=1\n")]);
        for (name, sink) in sinks() {
            let out = export(dir.path(), &["empty.board"], sink);
            assert_eq!(out.status.code(), Some(1), "{name}");
        }
    }

    // The lines of the other forms: a missing board to open, and a word kept for later.
    #[test]
    fn the_other_forms_keep_their_exit_codes() {
        for args in [
            &["open", "nope.board"][..],
            &["nope.board"],
            &["update"],
            &["mcp", "no-such-folder"],
        ] {
            for (name, sink) in sinks() {
                let out = std::process::Command::new(env!("CARGO_BIN_EXE_placemat"))
                    .args(args)
                    .stdin(Stdio::null())
                    .stderr(sink)
                    .output()
                    .unwrap();
                assert_eq!(out.status.code(), Some(2), "{args:?} on a {name}");
            }
        }
    }
}
