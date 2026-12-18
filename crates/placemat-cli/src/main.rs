//! The `placemat` command line: answers help, version and usage errors itself, and hands
//! everything else to the `placemat-app` beside it. A console program in every profile.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::{Command, ExitCode};

use placemat_cli::{Action, decide, sibling_app};
use placemat_core::launch::usage;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match decide(&args) {
        Action::Help => println!("{}", usage("placemat")),
        Action::Version => println!("placemat {}", env!("CARGO_PKG_VERSION")),
        Action::Refuse(refusal) => {
            eprintln!("placemat: {refusal}\n\n{}", usage("placemat"));
            return ExitCode::from(2);
        }
        Action::Reserved(word) => {
            eprintln!("placemat: '{word}' is not available in this version");
            return ExitCode::from(2);
        }
        // Forward, and any action a later version adds: the app answers the arguments itself.
        Action::Forward | _ => return forward(&args),
    }
    ExitCode::SUCCESS
}

/// Starts the app beside this executable with `args` unchanged. Returns only when the app
/// could not be started (exit 1) or, on Windows, once it has been started (exit 0).
fn forward(args: &[OsString]) -> ExitCode {
    // Links are resolved first, so the app is the one beside the real command line and never
    // one planted beside a link to it. That one absolute path is the only one tried.
    let exe = match std::env::current_exe().and_then(std::fs::canonicalize) {
        Ok(exe) => exe,
        Err(error) => {
            eprintln!("placemat: cannot find the command line's own path: {error}");
            return ExitCode::FAILURE;
        }
    };
    let Some(app) = sibling_app(&exe, cfg!(windows)) else {
        eprintln!(
            "placemat: no directory to look for placemat-app beside {}",
            exe.display()
        );
        return ExitCode::FAILURE;
    };
    match start(&app, args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("placemat: cannot start {}: {error}", app.display());
            ExitCode::FAILURE
        }
    }
}

/// Replaces this process with the app, so the terminal sees the app's streams and exit code.
/// Returns only the error of a failed exec.
#[cfg(unix)]
fn start(app: &Path, args: &[OsString]) -> io::Result<()> {
    use std::os::unix::process::CommandExt as _;
    Err(Command::new(app).args(args).exec())
}

/// Starts the app and lets it go: a prompt must not wait for a window to close. No creation
/// flags and no redirection, so the app keeps this console's streams.
#[cfg(not(unix))]
fn start(app: &Path, args: &[OsString]) -> io::Result<()> {
    // Known gap (#348): the app inherits our streams, so a caller that captures this output
    // waits until the app exits. Fixed by CommandExt::inherit_handles(false) once
    // rust-version reaches 1.101.
    Command::new(app).args(args).spawn().map(drop)
}
