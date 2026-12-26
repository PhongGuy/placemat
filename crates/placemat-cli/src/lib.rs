//! The decisions of the Placemat command line: its grammar, which paths it agrees to open and
//! what the app is handed. Kept free of process and terminal work so they can be tested as
//! tables.
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::print_stdout, clippy::print_stderr, clippy::dbg_macro)
)]

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

use clap::builder::TypedValueParser as _;
use clap::{CommandFactory as _, ValueEnum as _};
use placemat_core::export::Format;

pub mod export;
pub mod mcp;

/// Open a Placemat board in the app.
#[derive(Debug, clap::Parser)]
#[command(
    name = "placemat",
    version,
    args_conflicts_with_subcommands = true,
    after_help = "Exit status 0 means the app was started, not that the board opened."
)]
#[non_exhaustive]
pub struct Cli {
    /// The board to open.
    #[arg(value_name = "PATH", value_hint = clap::ValueHint::FilePath)]
    pub path: Option<OsString>,
    /// The subcommand, when the line names one.
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// The subcommands. `update` is kept unread, so a later version can give it meaning without a
/// line that works today changing what it does.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
#[non_exhaustive]
pub enum Command {
    /// Open a board, even one named like a subcommand.
    Open {
        /// The board to open.
        #[arg(value_name = "PATH", value_hint = clap::ValueHint::FilePath)]
        path: OsString,
    },
    /// Print a shell completion script.
    Completions {
        /// The shell the script is for.
        #[arg(value_name = "SHELL")]
        shell: Shell,
    },
    /// Export a board as an SVG or PNG image.
    #[command(
        after_help = "Exit status 0 means the image was written, 1 that the board could not be \
                      exported or the image could not be written, 2 that the command line was \
                      refused."
    )]
    Export {
        /// The board to export.
        #[arg(value_name = "BOARD", value_hint = clap::ValueHint::FilePath)]
        board: OsString,
        /// The image format. Without it: from OUT's extension, or SVG with no -o or with -o -.
        // The core's format has no clap trait, so the two words are mapped onto it here.
        #[arg(
            short,
            long,
            value_name = "FORMAT",
            value_parser = clap::builder::PossibleValuesParser::new(["svg", "png"])
                .map(|word| if word == "png" { Format::Png } else { Format::Svg })
        )]
        format: Option<Format>,
        /// Where the image is written; - writes it to standard output. Without it: the board's
        /// name with the format's extension, in the current folder.
        #[arg(short, long, value_name = "OUT", value_hint = clap::ValueHint::FilePath)]
        output: Option<OsString>,
        /// Pixels per board unit, 1 or 2; PNG only, 2 when not given.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(1..=2))]
        scale: Option<u8>,
    },
    /// Serve the boards under a folder to an AI client over MCP.
    #[command(
        after_help = "Exit status 1 means the connection failed before the initialize reply was \
                      sent (standard input closed before initialize, or standard output closed \
                      before the reply).\n\
                      Exit status 0 means the client closed standard input at any point after \
                      the reply, including before initialized.\n\
                      Exit status 2 means the folder or the command line was refused, or the \
                      server could not start.\n\
                      On Unix, 129, 130 or 143 means that SIGHUP, SIGINT or SIGTERM stopped it."
    )]
    Mcp {
        /// The folder whose boards are served; the current folder when not given.
        #[arg(value_name = "ROOT", value_hint = clap::ValueHint::DirPath)]
        root: Option<OsString>,
        /// Offer only the tools that read: without it, the tools that write are offered too.
        #[arg(long)]
        read_only: bool,
    },
    /// Kept for a later version.
    #[command(
        hide = true,
        disable_help_flag = true,
        about = "Not available in this version"
    )]
    Update {
        /// Everything after the word, unread.
        #[arg(hide = true, trailing_var_arg = true, allow_hyphen_values = true)]
        rest: Vec<OsString>,
    },
}

impl Command {
    /// The word of a subcommand this version does not have yet; `None` for one it has.
    pub fn unavailable(&self) -> Option<&'static str> {
        match self {
            Self::Open { .. }
            | Self::Completions { .. }
            | Self::Export { .. }
            | Self::Mcp { .. } => None,
            Self::Update { .. } => Some("update"),
        }
    }
}

/// A shell that `placemat completions` has a script for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
#[non_exhaustive]
pub enum Shell {
    /// GNU bash.
    Bash,
    /// fish.
    Fish,
    /// Windows PowerShell 5.1 and PowerShell 7.
    Powershell,
    /// zsh.
    Zsh,
}

/// The completion script for `shell`, for a program named `placemat` however this one was
/// started.
pub fn completion_script(shell: Shell) -> String {
    let template = match shell {
        Shell::Bash => include_str!("../completions/placemat.bash"),
        Shell::Fish => include_str!("../completions/placemat.fish"),
        Shell::Powershell => include_str!("../completions/placemat.ps1"),
        Shell::Zsh => include_str!("../completions/_placemat"),
    };
    // The words come from the grammar, so the script offers what the help lists and never a
    // hidden word. What follows each word is written by hand in the templates.
    let grammar = Cli::command();
    let subcommands: Vec<&str> = grammar
        .get_subcommands()
        .filter(|sub| !sub.is_hide_set())
        .map(clap::Command::get_name)
        .chain(["help"])
        .collect();
    let shells: Vec<String> = Shell::value_variants()
        .iter()
        .filter_map(Shell::to_possible_value)
        .map(|value| value.get_name().to_owned())
        .collect();
    template
        .replace("@SUBCOMMANDS@", &subcommands.join(" "))
        .replace("@SHELLS@", &shells.join(" "))
}

/// Why a path is not handed to the app. Each case carries the path that was checked: absolute,
/// or the argument as given when it was empty or could not be made absolute.
#[derive(Debug)]
#[non_exhaustive]
pub enum TargetError {
    /// Nothing is there, or the argument is empty.
    Missing(PathBuf),
    /// A folder.
    Folder(PathBuf),
    /// Neither a file nor a folder: a pipe, a socket, a device.
    NotAFile(PathBuf),
    /// The file system would not say what is there.
    Unreadable(PathBuf, io::Error),
}

/// Which spelling the user typed; it picks the missing-path message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Form {
    /// `placemat PATH`.
    Bare,
    /// `placemat open PATH`.
    Open,
    /// `placemat export BOARD`.
    Export,
}

/// Absolute (links unresolved) path of an existing regular file, or why it is refused.
pub fn resolve_target(arg: &Path) -> Result<PathBuf, TargetError> {
    // An empty argument names nothing; making it absolute would fail with a message about
    // the path's form rather than about a missing file.
    if arg.as_os_str().is_empty() {
        return Err(TargetError::Missing(arg.to_path_buf()));
    }
    let path = std::path::absolute(arg)
        .map_err(|error| TargetError::Unreadable(arg.to_path_buf(), error))?;
    // Links are followed for the check only, so the app is handed the name the user typed.
    match std::fs::metadata(&path) {
        Ok(found) if found.is_file() => Ok(path),
        Ok(found) if found.is_dir() => Err(TargetError::Folder(path)),
        Ok(_) => Err(TargetError::NotAFile(path)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(TargetError::Missing(path)),
        Err(error) => Err(TargetError::Unreadable(path, error)),
    }
}

/// The subcommands the help lists; only these are offered as a correction.
const VISIBLE: [&str; 5] = ["open", "completions", "export", "mcp", "help"];

/// The visible subcommand within edit distance 2 of `word`; `None` when `word` holds a path
/// separator.
pub fn nearest_subcommand(word: &OsStr) -> Option<&'static str> {
    // A word with a separator was meant as a path, and so was one that is not text.
    let word = word
        .to_str()
        .filter(|w| !w.contains(std::path::is_separator))?;
    VISIBLE
        .into_iter()
        .map(|name| (edit_distance(word, name), name))
        .filter(|(distance, _)| *distance <= 2)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, name)| name)
}

/// The Levenshtein distance between two short words, kept as one row of the table.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        // `diagonal` is the cell up and to the left of the one being filled.
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let substituted = diagonal + usize::from(x != *y);
            diagonal = row[j + 1];
            row[j + 1] = substituted.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// The text after `placemat: ` for a refusal; `arg` is quoted as typed, with Debug escaping.
pub fn describe(error: &TargetError, arg: &OsStr, form: Form) -> String {
    match (error, form) {
        (TargetError::Missing(_), Form::Open | Form::Export) => format!("no such file {arg:?}"),
        (TargetError::Missing(_), Form::Bare) => {
            // Only the bare form can be a mistyped subcommand.
            let hint = nearest_subcommand(arg)
                .map(|name| format!("; did you mean '{name}'?"))
                .unwrap_or_default();
            format!("no such file or command {arg:?}{hint}")
        }
        (TargetError::Folder(_), Form::Export) => {
            format!("{arg:?} is a folder; export takes one .board file")
        }
        (TargetError::Folder(_), _) => {
            format!("{arg:?} is a folder; folders open with pages, name a .board file")
        }
        (TargetError::NotAFile(_), _) => format!("{arg:?} is not a regular file"),
        (TargetError::Unreadable(_, error), _) => format!("cannot read {arg:?}: {error}"),
    }
}

/// What the app is started with: nothing, or `--` and the board, so a name that starts with
/// `-` is never read as one of the app's options.
pub fn app_args(target: Option<&Path>) -> Vec<OsString> {
    target.map_or_else(Vec::new, |path| {
        vec![OsString::from("--"), path.as_os_str().to_owned()]
    })
}

/// The app beside the command line at `cli`: `placemat-app`, or `placemat-app.exe` when
/// `windows`. `None` when `cli` has no parent directory.
pub fn sibling_app(cli: &Path, windows: bool) -> Option<PathBuf> {
    // A bare file name has an empty parent; joining to it would give a bare name, which a
    // spawn looks up on PATH instead of beside the command line.
    let dir = cli.parent().filter(|dir| !dir.as_os_str().is_empty())?;
    let name = if windows {
        "placemat-app.exe"
    } else {
        "placemat-app"
    };
    Some(dir.join(name))
}

/// What `open` starts as the app.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AppStart {
    /// The AppImage the command line runs from, started again so the app gets its own mount.
    Image(PathBuf),
    /// The `placemat-app` beside the command line.
    Sibling(PathBuf),
}

/// `Image(appimage)` when `appdir` is given, `cli` lies under it by whole components, and
/// `appimage` is an absolute path that names a regular file (the `bool`). Otherwise
/// `sibling_app(cli, windows)` as `Sibling`, or `None` when that is `None`. `cli` and `appdir`
/// must both be canonical; nothing here touches the file system.
pub fn app_start(
    cli: &Path,
    appdir: Option<&Path>,
    appimage: Option<(&Path, bool)>,
    windows: bool,
) -> Option<AppStart> {
    // Everything an AppImage starts inherits both variables, so they count only when the
    // command line itself lies in that image. A relative image path is never started: a bare
    // name would be looked up on PATH.
    let inside = appdir.is_some_and(|appdir| cli.starts_with(appdir));
    match appimage {
        Some((image, true)) if inside && image.is_absolute() => {
            Some(AppStart::Image(image.to_path_buf()))
        }
        _ => sibling_app(cli, windows).map(AppStart::Sibling),
    }
}

/// `app_start` on the two variables' raw values: `appdir` canonicalised, and dropped when
/// that fails (unset, empty, gone); `appimage` kept as given, with whether it is a regular
/// file, links followed.
pub fn app_start_from_env(
    cli: &Path,
    appdir: Option<&OsStr>,
    appimage: Option<&OsStr>,
    windows: bool,
) -> Option<AppStart> {
    // The runtime spells APPDIR through the temp dir as given, links unresolved, while `cli`
    // is canonical; compared raw, a linked temp dir would look like "not in an image".
    let appdir = appdir.and_then(|dir| std::fs::canonicalize(dir).ok());
    let appimage = appimage.map(|image| {
        let image = Path::new(image);
        (image, std::fs::metadata(image).is_ok_and(|m| m.is_file()))
    });
    app_start(cli, appdir.as_deref(), appimage, windows)
}
