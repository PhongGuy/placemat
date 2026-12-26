//! What a relaunch leaves behind when the app runs from an AppImage: the variables its
//! runtime sets, list entries that point into its mount, and a current folder inside it.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Path, PathBuf};

use super::install::runs_beneath;

/// Set by the AppImage runtime about the image itself, so never the user's own.
const RUNTIME_VARS: [&str; 4] = ["APPDIR", "APPIMAGE", "ARGV0", "OWD"];

/// `appdir` as given (when absolute) and canonical, without repeats, when `exe` runs from
/// beneath it; empty otherwise, or when either path does not exist.
pub fn own_appdirs(exe: &Path, appdir: &Path) -> Vec<PathBuf> {
    let (Ok(exe), Ok(real)) = (exe.canonicalize(), appdir.canonicalize()) else {
        return Vec::new();
    };
    if !runs_beneath(&exe, &real) {
        return Vec::new();
    }
    let mut dirs = Vec::new();
    // Compared as text: list entries are matched on bytes, so a doubled slash is another spelling.
    if appdir.is_absolute() && appdir.as_os_str() != real.as_os_str() {
        dirs.push(appdir.to_path_buf());
    }
    dirs.push(real);
    dirs
}

/// The changes that take the image mounted at `appdirs` out of `vars`: a new value, or `None`
/// to remove the variable. Variables that stay as they are do not appear.
pub fn without_appimage(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    appdirs: &[PathBuf],
) -> Vec<(OsString, Option<OsString>)> {
    if appdirs.is_empty() {
        return Vec::new();
    }
    vars.into_iter()
        .filter_map(|(name, value)| {
            if RUNTIME_VARS.iter().any(|var| name == *var) {
                return Some((name, None));
            }
            let kept = entries_outside(&value, appdirs)?;
            // An empty entry in PATH or LD_LIBRARY_PATH means the current folder, so a list
            // left with nothing else is removed rather than kept.
            let value = kept
                .iter()
                .any(|entry| !entry.is_empty())
                .then(|| OsString::from_vec(kept.join(&b':')));
            Some((name, value))
        })
        .collect()
}

/// The entries of the colon-separated `value` that lie outside `appdirs`, in order, or `None`
/// when all of them do.
fn entries_outside<'a>(value: &'a OsStr, appdirs: &[PathBuf]) -> Option<Vec<&'a [u8]>> {
    let mut kept = Vec::new();
    let mut dropped = false;
    let mut rest = value.as_bytes();
    loop {
        // The mount path may hold a colon itself, so it is matched whole before the entry's
        // end is looked for.
        let inside = appdir_prefix(rest, appdirs);
        let from = inside.unwrap_or(0);
        let colon = rest.iter().skip(from).position(|&b| b == b':');
        let (entry, next) = match colon {
            Some(at) => {
                let (entry, tail) = rest.split_at(from + at);
                (entry, tail.get(1..))
            }
            None => (rest, None),
        };
        if inside.is_some() {
            dropped = true;
        } else {
            kept.push(entry);
        }
        match next {
            Some(next) => rest = next,
            None => return dropped.then_some(kept),
        }
    }
}

/// The length of the longest of `appdirs` that `text` starts with as whole path components.
fn appdir_prefix(text: &[u8], appdirs: &[PathBuf]) -> Option<usize> {
    appdirs
        .iter()
        .map(|dir| {
            let mut dir = dir.as_os_str().as_bytes();
            while let Some(shorter) = dir.strip_suffix(b"/") {
                dir = shorter;
            }
            dir
        })
        // Empty once trimmed, it would match every entry.
        .filter(|dir| !dir.is_empty())
        .filter(|dir| {
            text.strip_prefix(*dir)
                .is_some_and(|after| matches!(after.first(), None | Some(b'/' | b':')))
        })
        .map(<[u8]>::len)
        .max()
}

/// The first of `candidates` that is an existing absolute folder outside `appdirs`, else `/`.
pub fn relaunch_folder(
    candidates: impl IntoIterator<Item = PathBuf>,
    appdirs: &[PathBuf],
) -> PathBuf {
    candidates
        .into_iter()
        .find(|folder| {
            // Compared by its real path, so a symlink into the image does not pass.
            folder.is_absolute()
                && folder.canonicalize().is_ok_and(|real| {
                    real.is_dir() && !appdirs.iter().any(|dir| real.starts_with(dir))
                })
        })
        .unwrap_or_else(|| PathBuf::from("/"))
}
