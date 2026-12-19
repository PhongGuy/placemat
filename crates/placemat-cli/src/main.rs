//! The `placemat` command line: reads the line with clap, checks the board's path itself, and
//! starts the `placemat-app` beside it with that one absolute path, prints a shell completion
//! script, or exports a board as an image. A console program in every profile.

use std::ffi::{OsStr, OsString};
use std::io::{self, IsTerminal as _, Write as _};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use clap::Parser as _;
use placemat_cli::export::{Sink, decide, glyph_warning, load_warnings, unconfirmed_warning};
use placemat_cli::{
    AppStart, Cli, Form, Shell, app_args, app_start_from_env, completion_script, describe,
    resolve_target,
};
use placemat_core::export::{self, ExportError, Format, Options};
use placemat_core::launch::has_display;
use placemat_core::{board, text};

/// How much of a loader's message is printed, in characters.
const LOAD_ERROR_CHARS: usize = 240;

fn main() -> ExitCode {
    // Help, the version and usage errors are clap's: it prints them and exits with its codes.
    let cli = Cli::parse();
    let (arg, form) = match (cli.command, cli.path) {
        (Some(placemat_cli::Command::Open { path }), _) => (Some(path), Form::Open),
        // The script needs neither a display nor the app, so it is answered before both.
        (Some(placemat_cli::Command::Completions { shell }), _) => return print_script(shell),
        // An export draws off screen, so it too returns before the display check and the app.
        (
            Some(placemat_cli::Command::Export {
                board,
                format,
                output,
                scale,
            }),
            _,
        ) => return run_export(&board, format, output.as_deref(), scale),
        (Some(other), _) => {
            // A word kept for a later version, whatever followed it. A subcommand with no arm
            // above is refused aloud too, never in silence.
            match other.unavailable() {
                Some(word) => say(format_args!("'{word}' is not available in this version")),
                None => say("that subcommand is not available in this version"),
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
            say(describe(&refusal, arg, form));
            return ExitCode::from(2);
        }
    };
    // A window needs a display; saying so here beats an app that dies unseen with its
    // streams closed.
    if cfg!(target_os = "linux") && !has_display(|name| std::env::var_os(name)) {
        say("no graphical display (WAYLAND_DISPLAY or DISPLAY is not set)");
        return ExitCode::FAILURE;
    }
    forward(&app_args(target.as_deref()))
}

/// Writes `placemat: <line>` to standard error. A failed write is ignored, so a closed or
/// full standard error never changes what the command does or how it exits.
fn say(line: impl std::fmt::Display) {
    let _ = writeln!(io::stderr().lock(), "placemat: {line}");
}

/// Writes the completion script for `shell` to standard output. Exit 0 also when the reader
/// closed the pipe early, exit 1 when the script could not be written.
fn print_script(shell: Shell) -> ExitCode {
    let script = completion_script(shell);
    // Written by hand: the printing macros panic on a failed write.
    let mut out = io::stdout().lock();
    match out.write_all(script.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            say(format_args!("cannot write the completion script: {error}"));
            ExitCode::FAILURE
        }
    }
}

/// Exports `board` as the command line asked. Exit 0 means the image was written, 1 that the
/// board could not be exported or the image could not be written, 2 that the line was refused.
fn run_export(
    board: &OsStr,
    format: Option<Format>,
    output: Option<&OsStr>,
    scale: Option<u8>,
) -> ExitCode {
    let job = match decide(board, format, output, scale, io::stdout().is_terminal()) {
        Ok(job) => job,
        Err(refusal) => {
            say(&refusal);
            return ExitCode::from(refusal.exit_code());
        }
    };
    // The loader quotes the board's own text back, so its message is cleaned of hidden
    // characters; the names are already escaped by `{:?}`.
    let loaded = match board::read_file(&job.board) {
        Ok(loaded) => loaded,
        Err(error) => {
            let reason = text::clean(&error.to_string(), LOAD_ERROR_CHARS);
            say(format_args!("cannot export {board:?}: {reason}"));
            return ExitCode::FAILURE;
        }
    };
    // Repairs are said before the render, so they reach the user even when it then fails.
    for line in load_warnings(&loaded.warnings, loaded.access) {
        say(line);
    }
    let bytes = match export::render(
        &loaded.board,
        job.format,
        job.scale,
        &Options::default(),
        &|| false,
    ) {
        Ok((bytes, stats)) => {
            if let Some(line) = glyph_warning(stats.missing_glyphs) {
                say(line);
            }
            bytes
        }
        Err(error) => {
            // A PNG past the pixel limits can still be exported as an SVG, which has none.
            let too_large = matches!(error, ExportError::TooLarge { .. });
            let hint = if too_large && job.format == Format::Png {
                "; try -f svg"
            } else {
                ""
            };
            say(format_args!("cannot export {board:?}: {error}{hint}"));
            return ExitCode::FAILURE;
        }
    };
    match job.sink {
        Sink::File(output) => match output.write(&job.board, &bytes) {
            Ok(saved) => {
                if saved.unconfirmed.is_some() {
                    say(unconfirmed_warning(&output.typed));
                }
                ExitCode::SUCCESS
            }
            Err(refusal) => {
                say(&refusal);
                ExitCode::from(refusal.exit_code())
            }
        },
        // Unlike the completion script, a closed pipe fails here: a cut image is lost data.
        Sink::Stdout | _ => {
            let mut out = io::stdout().lock();
            match out.write_all(&bytes).and_then(|()| out.flush()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    say(format_args!("cannot write the export: {error}"));
                    ExitCode::FAILURE
                }
            }
        }
    }
}

/// Starts the app with `args`: the one beside this executable, or the AppImage again when
/// this executable runs from inside one. Exit 0 means it was started, exit 1 that it could
/// not be.
fn forward(args: &[OsString]) -> ExitCode {
    // Links are resolved first, so the app is the one beside the real command line and never
    // one planted beside a link to it. That one absolute path is the only one tried.
    let exe = match std::env::current_exe().and_then(std::fs::canonicalize) {
        Ok(exe) => exe,
        Err(error) => {
            say(format_args!(
                "cannot find the command line's own path: {error}"
            ));
            return ExitCode::FAILURE;
        }
    };
    // Only an AppImage's runtime sets the two variables, and AppImages are a Linux format;
    // elsewhere they are never read, so the answer is always the app beside this file.
    let (appdir, appimage) = if cfg!(target_os = "linux") {
        (std::env::var_os("APPDIR"), std::env::var_os("APPIMAGE"))
    } else {
        (None, None)
    };
    let (app, started) =
        match app_start_from_env(&exe, appdir.as_deref(), appimage.as_deref(), cfg!(windows)) {
            Some(AppStart::Sibling(app)) => {
                let started = start(&app, args);
                (app, started)
            }
            #[cfg(target_os = "linux")]
            Some(AppStart::Image(image)) => {
                let started = start_image(&image, args);
                (image, started)
            }
            // No answer at all. Off Linux this arm also covers the image, which never arrives there.
            _ => {
                say(format_args!(
                    "no directory to look for placemat-app beside {}",
                    exe.display()
                ));
                return ExitCode::FAILURE;
            }
        };
    match started {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            say(format_args!("cannot start {}: {error}", app.display()));
            ExitCode::FAILURE
        }
    }
}

/// Starts the AppImage again as the app, detached like `start`. The app inside the mount is
/// not used: the mount goes when this process does. `argv[0]` is `placemat-app`, so the
/// image starts the app whatever its file is called.
#[cfg(target_os = "linux")]
fn start_image(image: &Path, args: &[OsString]) -> io::Result<()> {
    use std::os::unix::process::CommandExt as _;
    detached(image, args)
        .arg0("placemat-app")
        .process_group(0)
        .spawn()
        .map(drop)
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
