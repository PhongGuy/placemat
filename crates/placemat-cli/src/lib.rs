//! The decisions of the Placemat command line, kept free of process and terminal work so they
//! can be tested as tables.
#![deny(missing_docs)]

use std::ffi::OsString;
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
