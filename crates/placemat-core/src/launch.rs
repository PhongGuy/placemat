//! How the app is launched, free of any UI: the command-line grammar it shares with the
//! command-line binary, and which board opens.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::update::Os;

/// The environment variable that carries the board to open again through the Windows installer.
pub const REOPEN_VAR: &str = "PLACEMAT_REOPEN";

/// What the command line asks the app to do.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Launch {
    /// Print the usage and exit.
    Help,
    /// Print the version and exit.
    Version,
    /// Open the window, with the board at `path` when one is named.
    Open {
        /// The board file to open.
        path: Option<PathBuf>,
    },
}

/// A command line the app refuses.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LaunchError {
    /// A flag the app does not know.
    #[error(
        "unknown option '{0}' (to open a file whose name starts with '-', use: placemat -- {0} or ./{0})"
    )]
    UnknownFlag(String),
    /// A positional argument after the board path; the app opens one board.
    #[error("unexpected argument {0}")]
    UnexpectedArgument(String),
}

/// The text `--help` prints for the binary named `bin`, and an unusable command line repeats.
pub fn usage(bin: &str) -> String {
    format!(
        "\
Usage: {bin} [PATH]

Opens Placemat, a repo-native whiteboard.

Arguments:
  [PATH]  A .board file to open
  --      End options, so PATH may start with '-'

Options:
  -h, --help     Print this help
  -V, --version  Print the version"
    )
}

/// Reads the arguments after the program name. Help and version before `--` win over everything
/// else; the first `--` ends options, so every later argument is a path. The first path is the
/// board to open, and an unknown flag or a second path is refused (the first refusal wins).
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Launch, LaunchError> {
    let mut refused = None;
    let mut path = None;
    let mut operands_only = false;
    for arg in args {
        // After the first `--` nothing is an option, so a path named `--help` or `-V` opens
        // instead of asking for help or the version.
        let is_option = !operands_only && arg.as_encoded_bytes().starts_with(b"-");
        match arg.to_str() {
            _ if is_option && arg.as_encoded_bytes() == b"--" => operands_only = true,
            Some("--help" | "-h") if is_option => return Ok(Launch::Help),
            Some("--version" | "-V") if is_option => return Ok(Launch::Version),
            _ if refused.is_some() => {}
            _ if is_option => {
                refused = Some(LaunchError::UnknownFlag(arg.to_string_lossy().into_owned()));
            }
            // Taken as the OS gave it, so a non-UTF-8 path still opens.
            _ if path.is_none() => path = Some(PathBuf::from(arg)),
            _ => {
                refused = Some(LaunchError::UnexpectedArgument(
                    arg.to_string_lossy().into_owned(),
                ));
            }
        }
    }
    refused.map_or(Ok(Launch::Open { path }), Err)
}

/// Whether a Wayland or X11 display is named, given an environment lookup.
pub fn has_display(var: impl Fn(&str) -> Option<OsString>) -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|v| var(v).is_some_and(|s| !s.is_empty()))
}

/// The board to open: `named` on the command line, else on Windows the one [`REOPEN_VAR`] holds,
/// if that is an absolute path. `var` looks a variable up.
pub fn board_to_open(
    named: Option<PathBuf>,
    os: Option<Os>,
    var: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    // The installer starts the app without arguments, so its board can only come this way. A
    // relative path would depend on the folder the installer started the app in.
    named.or_else(|| {
        (os == Some(Os::Windows))
            .then(|| var(REOPEN_VAR))
            .flatten()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    })
}
