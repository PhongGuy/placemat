//! The `placemat` command line: reads the line with clap, checks the board's path itself, and
//! starts the `placemat-app` beside it with that one absolute path, or prints a shell completion
//! script. A console program in every profile.

use std::ffi::OsString;
use std::io::{self, Write as _};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use clap::Parser as _;
use placemat_cli::{
    Cli, Form, Shell, app_args, completion_script, describe, resolve_target, sibling_app,
};
use placemat_core::launch::has_display;

fn main() -> ExitCode {
    // Help, the version and usage errors are clap's: it prints them and exits with its codes.
    let cli = Cli::parse();
    let (arg, form) = match (cli.command, cli.path) {
        (Some(placemat_cli::Command::Open { path }), _) => (Some(path), Form::Open),
        // The script needs neither a display nor the app, so it is answered before both.
        (Some(placemat_cli::Command::Completions { shell }), _) => return print_script(shell),
        (Some(other), _) => {
            // A word kept for a later version, whatever followed it. A subcommand with no arm
            // above is refused aloud too, never in silence.
            match other.unavailable() {
                Some(word) => eprintln!("placemat: '{word}' is not available in this version"),
                None => eprintln!("placemat: that subcommand is not available in this version"),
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
    // A window needs a display; saying so here beats an app that dies unseen with its
    // streams closed.
    if cfg!(target_os = "linux") && !has_display(|name| std::env::var_os(name)) {
        eprintln!("placemat: no graphical display (WAYLAND_DISPLAY or DISPLAY is not set)");
        return ExitCode::FAILURE;
    }
    forward(&app_args(target.as_deref()))
}

/// Writes the completion script for `shell` to standard output. Exit 0 also when the reader
/// closed the pipe early, exit 1 when the script could not be written.
fn print_script(shell: Shell) -> ExitCode {
    let script = completion_script(shell);
    // Written by hand because `print!` panics on a failed write.
    let mut out = io::stdout().lock();
    match out.write_all(script.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("placemat: cannot write the completion script: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Starts the app beside this executable with `args`. Exit 0 means it was started, exit 1
/// that it could not be.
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

/// Starts the app and lets it go, so the prompt returns at once. Its streams are closed and
/// it leads its own process group, so Ctrl-C at the prompt does not reach it.
#[cfg(unix)]
fn start(app: &Path, args: &[OsString]) -> io::Result<()> {
    use std::os::unix::process::CommandExt as _;
    detached(app, args).process_group(0).spawn().map(drop)
}

/// Starts the app and lets it go, so the prompt returns at once: no console of its own and
/// its own process group.
#[cfg(not(unix))]
fn start(app: &Path, args: &[OsString]) -> io::Result<()> {
    use std::os::windows::process::CommandExt as _;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    // Known gap (#348): the app still inherits a caller's pipe handles, so a caller that
    // captures this output waits until the app exits. Fixed by
    // CommandExt::inherit_handles(false) once rust-version reaches 1.101.
    detached(app, args)
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map(drop)
}

/// The app's command with all three streams closed, so it holds nothing of the terminal's.
fn detached(app: &Path, args: &[OsString]) -> Command {
    let mut command = Command::new(app);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}
