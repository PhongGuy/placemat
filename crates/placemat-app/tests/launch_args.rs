//! The app's side of the command line: the display check, and the shared grammar re-exported.

use std::ffi::OsString;

use placemat_app::launch::{Launch, LaunchError, has_display, parse, usage};

#[test]
fn the_app_reads_its_command_line_with_the_shared_grammar() {
    assert_eq!(
        parse([OsString::from("x.board")]),
        Ok(Launch::Open {
            path: Some("x.board".into())
        })
    );
    assert_eq!(parse([OsString::from("-V")]), Ok(Launch::Version));
    assert_eq!(
        parse([OsString::from("--bogus")]),
        Err(LaunchError::UnknownFlag("--bogus".into()))
    );
    assert!(usage("placemat-app").starts_with("Usage: placemat-app [PATH]\n"));
}

#[test]
fn a_display_is_wayland_or_x11_and_never_an_empty_value() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |v: &str| {
            pairs
                .iter()
                .find(|(k, _)| *k == v)
                .map(|(_, val)| OsString::from(val))
        }
    };
    assert!(has_display(env(&[("WAYLAND_DISPLAY", "wayland-0")])));
    assert!(has_display(env(&[("DISPLAY", ":0")])));
    assert!(!has_display(env(&[("DISPLAY", "")])));
    assert!(!has_display(env(&[])));
}

fn run(arg: &str) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_placemat-app"))
        .arg(arg)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .unwrap()
}

#[test]
fn the_binary_answers_under_its_own_name_without_a_display() {
    let version = run("--version");
    assert_eq!(
        String::from_utf8_lossy(&version.stdout),
        format!("placemat-app {}\n", env!("CARGO_PKG_VERSION"))
    );
    let help = run("--help");
    assert_eq!(
        String::from_utf8_lossy(&help.stdout),
        format!("{}\n", usage("placemat-app"))
    );
    let refused = run("--bogus");
    let err = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(2), "{err}");
    assert!(
        err.starts_with("placemat: unknown option '--bogus'"),
        "{err}"
    );
    assert!(err.contains("\n\nUsage: placemat-app [PATH]\n"), "{err}");
}

#[cfg(unix)]
mod unwritable {
    use std::process::{Command, Stdio};

    /// A stream whose reader is gone, and on Linux one on a full device: every write fails.
    fn sinks() -> Vec<(&'static str, Stdio)> {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        #[allow(unused_mut, reason = "only Linux adds a second one")]
        let mut all: Vec<(&'static str, Stdio)> = vec![("closed pipe", writer.into())];
        #[cfg(target_os = "linux")]
        all.push((
            "/dev/full",
            std::fs::OpenOptions::new()
                .write(true)
                .open("/dev/full")
                .unwrap()
                .into(),
        ));
        all
    }

    fn app(args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_placemat-app"));
        c.args(args)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY");
        c
    }

    #[test]
    fn a_refused_flag_still_exits_2() {
        for (name, sink) in sinks() {
            let out = app(&["--bogus"]).stderr(sink).output().unwrap();
            assert_eq!(out.status.code(), Some(2), "{name}");
        }
    }

    // Elsewhere a start without a display variable opens a window.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_display_still_exits_1() {
        for (name, sink) in sinks() {
            let out = app(&[]).stderr(sink).output().unwrap();
            assert_eq!(out.status.code(), Some(1), "{name}");
        }
    }

    #[test]
    fn help_and_version_still_exit_0() {
        for flag in ["--help", "--version"] {
            for (name, sink) in sinks() {
                let out = app(&[flag]).stdout(sink).output().unwrap();
                assert_eq!(out.status.code(), Some(0), "{flag} on a {name}");
            }
        }
    }
}
