//! The decisions of the Placemat command line, kept free of process and terminal work so they
//! can be tested as tables.
#![deny(missing_docs)]

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

use placemat_core::launch::{Launch, LaunchError, parse};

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

/// The subcommands. Only `open` exists yet; the hidden words are kept so a later version can
/// give them meaning without a line that works today changing what it does.
#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
#[non_exhaustive]
pub enum Command {
    /// Open a board, even one named like a subcommand.
    Open {
        /// The board to open.
        #[arg(value_name = "PATH", value_hint = clap::ValueHint::FilePath)]
        path: OsString,
    },
    /// Kept for a later version.
    #[command(
        hide = true,
        disable_help_flag = true,
        about = "Not available in this version"
    )]
    Completions {
        /// Everything after the word, unread.
        #[arg(hide = true, trailing_var_arg = true, allow_hyphen_values = true)]
        rest: Vec<OsString>,
    },
    /// Kept for a later version.
    #[command(
        hide = true,
        disable_help_flag = true,
        about = "Not available in this version"
    )]
    Export {
        /// Everything after the word, unread.
        #[arg(hide = true, trailing_var_arg = true, allow_hyphen_values = true)]
        rest: Vec<OsString>,
    },
    /// Kept for a later version.
    #[command(
        hide = true,
        disable_help_flag = true,
        about = "Not available in this version"
    )]
    Mcp {
        /// Everything after the word, unread.
        #[arg(hide = true, trailing_var_arg = true, allow_hyphen_values = true)]
        rest: Vec<OsString>,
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
    /// The word of a subcommand this version does not have yet; `None` for `Open`.
    pub fn unavailable(&self) -> Option<&'static str> {
        match self {
            Self::Open { .. } => None,
            Self::Completions { .. } => Some("completions"),
            Self::Export { .. } => Some("export"),
            Self::Mcp { .. } => Some("mcp"),
            Self::Update { .. } => Some("update"),
        }
    }
}

/// Why a path is not handed to the app. Each case carries the absolute path that was checked.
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
const VISIBLE: [&str; 2] = ["open", "help"];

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
        (TargetError::Missing(_), Form::Open) => format!("no such file {arg:?}"),
        (TargetError::Missing(_), Form::Bare) => {
            // Only the bare form can be a mistyped subcommand.
            let hint = nearest_subcommand(arg)
                .map(|name| format!("; did you mean '{name}'?"))
                .unwrap_or_default();
            format!("no such file or command {arg:?}{hint}")
        }
        (TargetError::Folder(_), _) => {
            format!("{arg:?} is a folder; folders open with pages, name a .board file")
        }
        (TargetError::NotAFile(_), _) => format!("{arg:?} is not a regular file"),
        (TargetError::Unreadable(_, error), _) => format!("cannot read {arg:?}: {error}"),
    }
}

/// Words kept for later subcommands; as the first word before `--` they are refused.
pub const RESERVED: [&str; 6] = ["open", "export", "completions", "mcp", "help", "update"];

/// What the command line asks the CLI to do.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Action {
    /// Print the usage, exit 0.
    Help,
    /// Print the version, exit 0.
    Version,
    /// A usage error from the shared grammar, exit 2.
    Refuse(LaunchError),
    /// A reserved word, exit 2.
    Reserved(&'static str),
    /// Start the app with the arguments unchanged.
    Forward,
}

/// Decides in two steps: the shared grammar answers first, then the reserved words.
pub fn decide(args: &[OsString]) -> Action {
    match parse(args.iter().cloned()) {
        Ok(Launch::Help) => Action::Help,
        Ok(Launch::Version) => Action::Version,
        Err(refusal) => Action::Refuse(refusal),
        // A launch this build does not know is the app's to answer, so it forwards too.
        Ok(Launch::Open { .. } | _) => {
            reserved_word(args).map_or(Action::Forward, Action::Reserved)
        }
    }
}

/// The reserved word the command line leads with, if any. The grammar reports the path but
/// not which side of `--` it stood on, so this looks at the first word before the separator.
fn reserved_word(args: &[OsString]) -> Option<&'static str> {
    let first = args
        .iter()
        .take_while(|arg| arg.as_encoded_bytes() != b"--")
        .find(|arg| !arg.as_encoded_bytes().starts_with(b"-"))?;
    RESERVED.into_iter().find(|word| first == word)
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
