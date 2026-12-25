//! Path confinement: the form rules every input path must pass, and its resolution to a path
//! that lies inside the root and passes them again once links are followed. Nothing is opened
//! here: what is at the resolved path may change before the open, which `beneath` guards.

use std::path::{Component, Path, PathBuf};

use placemat_core::board::is_windows_reserved;
#[cfg(unix)]
use placemat_core::text::{self, Piece};

use crate::error::ToolError;

/// The longest folder name a file system takes.
#[cfg(unix)]
const FOLDER_BYTES_MAX: usize = 255;
/// The longest board file name `create_board` makes and `edit_board` takes: the temporary
/// file beside it is 14 bytes longer, and a name holds 255.
#[cfg(unix)]
pub(crate) const NAME_BYTES_MAX: usize = 241;

/// The form rules for one component: not empty, `.` or `..`; no leading `.`; no `:`, `\` or NUL;
/// no trailing `.` or space; not `board::is_windows_reserved`. The same on every platform.
pub(crate) fn component_ok(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains([':', '\\', '\0'])
        && !name.ends_with(['.', ' '])
        && !is_windows_reserved(name)
}

/// Whether `name`, one part of a path `create_board` is about to make, is free of what
/// displays as nothing or reorders the text around it: no control, hidden or noncharacter
/// code point, no direction mark, and no joiner or white space first or last.
#[cfg(unix)]
pub(crate) fn new_name_ok(name: &str) -> bool {
    // Board text's own hidden table judges the part whole, since a selector is stray or not by
    // the code point before it. The rest is what that table lets through: tabs and newlines,
    // direction marks, noncharacters, and a joiner or white space at an edge.
    let edge = |c: char| c.is_whitespace() || matches!(c, '\u{200C}' | '\u{200D}');
    !text::pieces(name).any(|piece| matches!(piece, Piece::Hidden(_)))
        && !name.chars().any(|c| {
            c.is_control()
                || matches!(
                    c,
                    '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{FDD0}'..='\u{FDEF}'
                )
                || u32::from(c) & 0xFFFE == 0xFFFE
        })
        && !name.starts_with(edge)
        && !name.ends_with(edge)
}

/// Whether `name` ends in `.board`, ASCII case ignored.
pub(crate) fn is_board_name(name: &str) -> bool {
    let suffix = b".board";
    let bytes = name.as_bytes();
    bytes.len() >= suffix.len() && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// Whether `components` are a well-formed folder path: each passes [`component_ok`].
fn folder_form_ok(components: &[&str]) -> bool {
    components.iter().all(|c| component_ok(c))
}

/// Whether `components` are a well-formed board path: a folder path whose last component is a
/// board name.
fn board_form_ok(components: &[&str]) -> bool {
    components.last().is_some_and(|last| is_board_name(last)) && folder_form_ok(components)
}

/// Checks the form of a board path, then resolves it under the canonical `root`. Returns the
/// resolved path relative to the root, with `/` separators and no links in it.
pub(crate) fn confine_board(root: &Path, input: &str) -> Result<String, ToolError> {
    resolve(root, input, board_form_ok)
}

/// The components of a board path that passes the form rules, whose every part passes
/// [`new_name_ok`] and fits its byte cap, and that is no deeper than `list_boards` reaches.
/// Nothing is resolved: a path about to be made names no file yet.
#[cfg(unix)]
pub(crate) fn board_form(input: &str) -> Result<Vec<&str>, ToolError> {
    let components: Vec<&str> = input.split('/').collect();
    // The caps are checked here, before any folder is made, so a long last part leaves none.
    let fits = components.split_last().is_some_and(|(name, folders)| {
        name.len() <= NAME_BYTES_MAX && folders.iter().all(|f| f.len() <= FOLDER_BYTES_MAX)
    });
    if board_form_ok(&components)
        && fits
        && components.iter().all(|c| new_name_ok(c))
        && components.len() <= crate::walk::Caps::DEFAULT.depth
    {
        Ok(components)
    } else {
        Err(ToolError::InvalidPath)
    }
}

/// The same for a folder: the form rules without the `.board` one.
pub(crate) fn confine_folder(root: &Path, input: &str) -> Result<String, ToolError> {
    resolve(root, input, folder_form_ok)
}

/// Checks the form of `input`, resolves it under `root` and checks the form again on the
/// resolved path, with `form_ok` as the rule both times.
fn resolve(root: &Path, input: &str, form_ok: fn(&[&str]) -> bool) -> Result<String, ToolError> {
    // Splitting a leading `/` yields an empty first component, so the form check refuses it.
    let components: Vec<&str> = input.split('/').collect();
    if !form_ok(&components) {
        return Err(ToolError::InvalidPath);
    }
    let joined: PathBuf = components.iter().fold(root.to_path_buf(), |p, c| p.join(c));
    // Links are followed here, so the target must lie under the root and pass the form again.
    let abs = std::fs::canonicalize(joined).map_err(|_| ToolError::NotFound)?;
    let inside = abs.strip_prefix(root).map_err(|_| ToolError::NotFound)?;
    let resolved = inside
        .components()
        .map(|c| match c {
            Component::Normal(name) => name.to_str(),
            Component::Prefix(_)
            | Component::RootDir
            | Component::CurDir
            | Component::ParentDir => None,
        })
        .collect::<Option<Vec<&str>>>()
        .ok_or(ToolError::NotFound)?;
    if !form_ok(&resolved) {
        return Err(ToolError::NotFound);
    }
    Ok(resolved.join("/"))
}

#[cfg(all(test, unix))]
mod tests;
