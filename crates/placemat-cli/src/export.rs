//! What `placemat export` settles before it reads the board: the format, the scale, where the
//! image goes, and the refusal that answers a line it will not run.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use placemat_core::board::{
    Access, End, SaveError, Saved, Warning, save_bytes_exact, write_target,
};
use placemat_core::export::{Format, PNG_SCALE, default_name};

use crate::{Form, TargetError, describe, resolve_target};

/// Why an export is refused or its image not written. The cases up to `IsTheBoard` are usage
/// errors, settled before the board is read; the rest are failed writes.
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
    /// The output ends in a path separator and no folder is there.
    MissingFolder(OsString),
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
    /// The output exists and is read-only.
    ReadOnly(OsString),
    /// The output no longer leads where it led before the render, or leads to the board now.
    Changed(OsString),
    /// The write itself failed.
    Save {
        /// The output as typed.
        out: OsString,
        /// What the save said.
        error: SaveError,
    },
}

impl Refusal {
    /// The process exit status: 1 for a failed write, 2 for every usage error.
    pub fn exit_code(&self) -> u8 {
        let failed_write = matches!(
            self,
            Self::Unwritable(_) | Self::ReadOnly(_) | Self::Changed(_) | Self::Save { .. }
        );
        if failed_write { 1 } else { 2 }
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
            Self::MissingFolder(out) => write!(f, "no folder {out:?}; name the file to write"),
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
            Self::ReadOnly(out) => write!(f, "{out:?} is read-only"),
            Self::Changed(out) => write!(
                f,
                "{out:?} changed while the image was being made; nothing was written"
            ),
            Self::Save { out, error } => write!(f, "cannot write {out:?}: {error}"),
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
    /// A file: the typed or default name and the path it led to.
    File(Output),
}

/// A file output, settled before the render: the one path the image may be written to.
#[derive(Debug)]
#[non_exhaustive]
pub struct Output {
    /// The name as typed, or the default name.
    pub typed: PathBuf,
    /// Where `typed` led when it was judged: links followed for an existing file, else the new
    /// name in its resolved folder.
    pub target: PathBuf,
}

impl Output {
    /// Judges the output again, after the render: `Changed` when `typed` no longer leads to
    /// `target`, or `target` is now a folder, a link, read-only, or `board` itself.
    pub fn recheck(&self, board: &Path) -> Result<(), Refusal> {
        let leads_here = write_target(&self.typed).is_ok_and(|now| now == self.target);
        // Nothing there yet is fine; anything but a plain file would not be replaced by one.
        let replaceable = fs::symlink_metadata(&self.target).map_or(true, |meta| meta.is_file());
        let is_board = same_file(&self.target, board);
        if leads_here && replaceable && !is_board && !read_only(&self.target) {
            Ok(())
        } else {
            Err(Refusal::Changed(self.typed.as_os_str().to_owned()))
        }
    }

    /// Writes the image to `target`, never through `typed`, unless `recheck` refuses.
    pub fn write(&self, board: &Path, bytes: &[u8]) -> Result<Saved, Refusal> {
        self.recheck(board)?;
        // Asked again between the filled temp file and the rename: a swap has only those few
        // instructions left, and the rename replaces a link there rather than following it.
        let mut changed = None;
        let saved = save_bytes_exact(&self.target, bytes, || {
            changed = self.recheck(board).err();
            changed.is_none()
        });
        match (changed, saved) {
            (Some(refusal), _) => Err(refusal),
            (None, Ok(saved)) => Ok(saved),
            (None, Err(error)) => Err(Refusal::Save {
                out: self.typed.as_os_str().to_owned(),
                error,
            }),
        }
    }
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

/// The file Windows opens for a final path component: the text before the first `:`, which
/// starts a stream name, without the dots and spaces Windows drops from its end.
pub fn windows_name(name: &str) -> &str {
    let file = name.split_once(':').map_or(name, |(file, _stream)| file);
    file.trim_end_matches(['.', ' '])
}

/// A file named `.board`, or with that extension, in any case.
fn is_board_name(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    // The test only looks for ASCII, so text that is not Unicode may be read lossily.
    let name = name.to_string_lossy();
    let name = if cfg!(windows) {
        windows_name(&name)
    } else {
        &name
    };
    name.eq_ignore_ascii_case(".board")
        || Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("board"))
}

/// A typed or default output name, judged before anything is rendered. In order: empty
/// (`EmptyOutput`); an existing folder, links followed (`OutputIsFolder`); ends in a path
/// separator with no folder there (`MissingFolder`); is named `.board` or has that extension, any case (`OutputIsBoard`);
/// its parent, `.` for a bare name, is not an existing folder (`NoFolder`).
pub fn check_output(out: &Path) -> Result<(), Refusal> {
    let text = out.as_os_str();
    // `Path::extension` ignores a closing separator, so `x.board/` must be a folder first.
    let closing_separator = text
        .as_encoded_bytes()
        .last()
        .is_some_and(|byte| std::path::is_separator(char::from(*byte)));
    if text.is_empty() {
        Err(Refusal::EmptyOutput)
    } else if out.is_dir() {
        Err(Refusal::OutputIsFolder(text.to_owned()))
    } else if closing_separator {
        Err(Refusal::MissingFolder(text.to_owned()))
    } else if is_board_name(out) {
        Err(Refusal::OutputIsBoard(text.to_owned()))
    } else {
        let parent = out
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if parent.is_dir() {
            Ok(())
        } else {
            Err(Refusal::NoFolder(text.to_owned()))
        }
    }
}

/// The file a write to `out` would replace, judged against `board`; see [`plan_output`].
pub fn check_existing(out: &Path, board: &Path) -> Result<(), Refusal> {
    plan_output(out, board).map(drop)
}

/// Settles where a write to `out` goes, once, and judges that path against `board`. A link that
/// cannot be followed: `Unwritable`. The path has a `.board` extension or is named exactly
/// `.board`, any case: `LinkToBoard`. It is `board`, hard links included: `IsTheBoard`. It is
/// read-only, which a rename would not respect: `ReadOnly`.
pub fn plan_output(out: &Path, board: &Path) -> Result<Output, Refusal> {
    let named = || out.as_os_str().to_owned();
    let target = write_target(out).map_err(|error| {
        if fs::symlink_metadata(out).is_ok() {
            Refusal::Unwritable(named())
        } else {
            Refusal::Save {
                out: named(),
                error: error.into(),
            }
        }
    })?;
    if is_board_name(&target) {
        return Err(Refusal::LinkToBoard(named()));
    }
    if same_file(&target, board) {
        return Err(Refusal::IsTheBoard(named()));
    }
    if read_only(&target) {
        return Err(Refusal::ReadOnly(named()));
    }
    Ok(Output {
        typed: out.to_path_buf(),
        target,
    })
}

/// Whether a file is there with no write bit or, on Windows, with the read-only attribute.
fn read_only(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.permissions().readonly())
}

/// Whether two paths name one file, hard links included; an error on the way is not a match,
/// since the write reports it.
#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |path: &Path| fs::metadata(path).map(|meta| (meta.dev(), meta.ino()));
    matches!((id(a), id(b)), (Ok(a), Ok(b)) if a == b)
}

/// Whether two paths name one file. Both resolved forms are compared with each other, never
/// with a typed path, since Windows resolves to `\\?\` forms; a hard link is not seen here.
#[cfg(not(unix))]
fn same_file(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// Everything settled before the board is read; the first refusal in this order wins:
/// `resolve_target(board)`; `check_output` for a typed output other than `-`; `infer`;
/// `scale_for`; `PngToTerminal` for a PNG to a standard output that is a terminal;
/// `check_output` for the default name, `default_name(Some(board as typed), format)`; then
/// `plan_output` for any file.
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
    if let Some(out) = output.filter(|out| *out != STDOUT) {
        check_output(Path::new(out))?;
    }
    let format = infer(format, output)?;
    let scale = scale_for(format, scale)?;
    let sink = match output {
        Some(out) if out == STDOUT => Sink::Stdout,
        Some(out) => Sink::File(plan_output(Path::new(out), &absolute)?),
        None => {
            let name = default_name(Some(typed), format);
            check_output(&name)?;
            Sink::File(plan_output(&name, &absolute)?)
        }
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

/// The most load sentences printed before the rest are only counted.
const MAX_LOAD_LINES: usize = 5;

/// One sentence per repair, in load order, the newer-Placemat sentence first and once (for
/// `NewerData`, or for `Access::ReadOnly` without it); `OverTeamLimit` says nothing; a variant
/// this build does not know says `the board was repaired while loading`. At most five
/// sentences, then `and N more`.
pub fn load_warnings(warnings: &[Warning], access: Access) -> Vec<String> {
    let newer = matches!(access, Access::ReadOnly { .. })
        || warnings
            .iter()
            .any(|w| matches!(w, Warning::NewerData { .. }));
    let mut lines: Vec<String> = newer
        .then(|| {
            "this board was written by a newer Placemat; parts of it may be missing from the image"
                .to_owned()
        })
        .into_iter()
        .chain(warnings.iter().filter_map(repair_line))
        .collect();
    if lines.len() > MAX_LOAD_LINES {
        let rest = lines.len() - MAX_LOAD_LINES;
        lines.truncate(MAX_LOAD_LINES);
        lines.push(format!("and {rest} more"));
    }
    lines
}

/// The sentence for one repair; `None` for what is said once up front or not at all.
fn repair_line(warning: &Warning) -> Option<String> {
    Some(match warning {
        Warning::DuplicateId { original, renamed } => {
            format!("repeated id {original} renamed to {renamed}")
        }
        Warning::DanglingBinding { arrow, end, target } => {
            let side = match end {
                End::From => "start",
                End::To | _ => "end",
            };
            format!("arrow {arrow}: its {side} was bound to missing {target} and is now free")
        }
        Warning::SeedClamped { id } => {
            format!("the seed of {id} was out of range and was clamped")
        }
        Warning::InvalidZ { id } => format!("malformed z key on {id} replaced; it paints last"),
        Warning::NewerData { .. } | Warning::OverTeamLimit { .. } => return None,
        _ => "the board was repaired while loading".to_owned(),
    })
}

/// `None` for 0; `1 character has ...; drawn as a box`; `N characters have ...; drawn as boxes`.
pub fn glyph_warning(missing: usize) -> Option<String> {
    match missing {
        0 => None,
        1 => Some("1 character has no glyph in the bundled fonts; drawn as a box".to_owned()),
        n => Some(format!(
            "{n} characters have no glyph in the bundled fonts; drawn as boxes"
        )),
    }
}

/// `wrote "<OUT>", but the disk did not confirm it; export again to be sure`.
pub fn unconfirmed_warning(out: &Path) -> String {
    format!(
        "wrote {:?}, but the disk did not confirm it; export again to be sure",
        out.as_os_str()
    )
}
