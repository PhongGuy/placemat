//! The `placemat` command line: reads the line with clap, checks the board's path itself, and
//! starts the `placemat-app` beside it with that one absolute path. A console program in every
//! profile.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::{Command, ExitCode};

use clap::Parser as _;
use placemat_cli::{Cli, Form, app_args, describe, resolve_target, sibling_app};

fn main() -> ExitCode {
    // Help, the version and usage errors are clap's: it prints them and exits with its codes.
    let cli = Cli::parse();
    let (arg, form) = match (cli.command, cli.path) {
        (Some(placemat_cli::Command::Open { path }), _) => (Some(path), Form::Open),
        (Some(other), _) => {
            // A word kept for a later version, whatever followed it.
            if let Some(word) = other.unavailable() {
                eprintln!("placemat: '{word}' is not available in this version");
            }
            return ExitCode::from(2);
        }
        (None, path) => (path, Form::Bare),
    };
    // The path is checked here, before any window, so a typo is answered at the prompt.
    let target = match arg
        .as_deref()
        .map(|arg| (arg, resolve_target(Path::new(arg))))
    {
        None => None,
        Some((_, Ok(path))) => Some(path),
        Some((arg, Err(refusal))) => {
            eprintln!("placemat: {}", describe(&refusal, arg, form));
            return ExitCode::from(2);
        }
    };
    forward(&app_args(target.as_deref()))
}

/// Starts the app beside this executable with `args`. Returns only when the app could not be
/// started (exit 1) or, on Windows, once it has been started (exit 0).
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
