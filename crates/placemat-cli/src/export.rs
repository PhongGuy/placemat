//! What `placemat export` settles before it reads the board: the format, the scale, where the
//! image goes, and the refusal that answers a line it will not run.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};

use placemat_core::board::SaveError;
use placemat_core::export::{Format, PNG_SCALE, default_name};

use crate::{Form, TargetError, describe, resolve_target};

/// Why an export is refused before its board is read. Every case is a usage error but
/// `Unwritable`, which is the answer a save would have given after rendering.
#[derive(Debug)]
#[non_exhaustive]
pub enum Refusal {
    /// The board is not a readable regular file.
    Board {
        /// What the check found.
        error: TargetError,
        /// The board as typed.
        typed: OsString,
    },
    /// `-o` was given an empty name.
    EmptyOutput,
    /// The output is a folder.
    OutputIsFolder(OsString),
    /// The output is a board.
    OutputIsBoard(OsString),
    /// The output's folder does not exist.
    NoFolder(OsString),
    /// No `-f`, and the output's extension names no format.
    UnknownFormat(OsString),
    /// `-f` names one format and the output's extension another.
    Mismatch {
        /// The format `-f` named.
        format: Format,
        /// The output as typed.
        output: OsString,
    },
    /// `--scale` was given for an SVG.
    ScaleWithSvg,
    /// A PNG would be written to a terminal.
    PngToTerminal,
    /// The output is a link to a board.
    LinkToBoard(OsString),
    /// The output is the board being exported.
    IsTheBoard(OsString),
    /// The output is a link to nothing.
    Unwritable(OsString),
}

impl Refusal {
    /// The process exit status: 1 for `Unwritable`, 2 for every usage error.
    pub fn exit_code(&self) -> u8 {
        if matches!(self, Self::Unwritable(_)) {
            1
        } else {
            2
        }
    }
}

/// The text after `placemat: `; names are quoted with Debug escaping, so a control character
/// in one never reaches the terminal raw.
impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Board { error, typed } => f.write_str(&describe(error, typed, Form::Export)),
            Self::EmptyOutput => f.write_str("-o needs a file name, or - for standard output"),
            Self::OutputIsFolder(out) => write!(f, "{out:?} is a folder; name the file to write"),
            Self::OutputIsBoard(out) => {
                write!(f, "{out:?} is a board; an export never replaces one")
            }
            Self::NoFolder(out) => write!(f, "no folder to write {out:?} in"),
            Self::UnknownFormat(out) => write!(
                f,
                "cannot tell the format of {out:?}; end it in .svg or .png, or pass -f"
            ),
            Self::Mismatch { format, output } => {
                write!(f, "-f {} does not match {output:?}", format.extension())
            }
            Self::ScaleWithSvg => f.write_str("--scale applies to PNG only"),
            Self::PngToTerminal => f.write_str(
                "a PNG is not written to a terminal; redirect it, or name a file with -o",
            ),
            Self::LinkToBoard(out) => {
                write!(
                    f,
                    "{out:?} is a link to a board; an export never replaces one"
                )
            }
            Self::IsTheBoard(out) => write!(f, "{out:?} is the board itself; name another file"),
            Self::Unwritable(out) => write!(f, "cannot write {out:?}: {}", SaveError::NotAFile),
        }
    }
}

/// `-o -`, which writes the image to standard output.
const STDOUT: &str = "-";

/// The flag, else the output's extension, else SVG for no output or `-`.
pub fn infer(format: Option<Format>, output: Option<&OsStr>) -> Result<Format, Refusal> {
    let Some(output) = output.filter(|out| *out != STDOUT) else {
        return Ok(format.unwrap_or(Format::Svg));
    };
    let named = Path::new(output)
        .extension()
        .and_then(Format::from_extension);
    match (format, named) {
        // A flag wins unless the output's extension names the other format.
        (Some(flag), Some(ext)) if ext != flag => Err(Refusal::Mismatch {
            format: flag,
            output: output.to_owned(),
        }),
        (Some(format), _) | (None, Some(format)) => Ok(format),
        (None, None) => Err(Refusal::UnknownFormat(output.to_owned())),
    }
}

/// `scale`, else `PNG_SCALE`; `ScaleWithSvg` when one is given for an SVG.
pub fn scale_for(format: Format, scale: Option<u8>) -> Result<u8, Refusal> {
    match scale {
        Some(_) if format == Format::Svg => Err(Refusal::ScaleWithSvg),
        Some(scale) => Ok(scale),
        None => Ok(PNG_SCALE),
    }
}

/// Where the image is written.
#[derive(Debug)]
#[non_exhaustive]
pub enum Sink {
    /// Standard output.
    Stdout,
    /// A file: the name as typed, or the default name.
    File(PathBuf),
}

/// An export the command line agreed to run.
#[derive(Debug)]
#[non_exhaustive]
pub struct Job {
    /// The board's absolute path.
    pub board: PathBuf,
    /// The image format.
    pub format: Format,
    /// Pixels per board unit; meaningful for a PNG only.
    pub scale: u8,
    /// Where the image goes.
    pub sink: Sink,
}

/// Everything settled before the board is read; the first refusal in this order wins:
/// `resolve_target(board)`, `infer`, `scale_for`, then `PngToTerminal` for a PNG to a standard
/// output that is a terminal. No output means `default_name(Some(board as typed), format)`.
pub fn decide(
    board: &OsStr,
    format: Option<Format>,
    output: Option<&OsStr>,
    scale: Option<u8>,
    stdout_is_terminal: bool,
) -> Result<Job, Refusal> {
    let typed = Path::new(board);
    let absolute = resolve_target(typed).map_err(|error| Refusal::Board {
        error,
        typed: board.to_owned(),
    })?;
    let format = infer(format, output)?;
    let scale = scale_for(format, scale)?;
    let sink = match output {
        Some(out) if out == STDOUT => Sink::Stdout,
        Some(out) => Sink::File(PathBuf::from(out)),
        None => Sink::File(default_name(Some(typed), format)),
    };
    if matches!(sink, Sink::Stdout) && format == Format::Png && stdout_is_terminal {
        return Err(Refusal::PngToTerminal);
    }
    Ok(Job {
        board: absolute,
        format,
        scale,
        sink,
    })
}
