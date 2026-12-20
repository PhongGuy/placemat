//! Path confinement: the form rules every input path must pass, and its resolution to a file
//! that lies inside the root and passes them again once links are followed.

use std::path::{Component, Path, PathBuf};

use placemat_core::board::is_windows_reserved;

use crate::error::ToolError;

/// A board path that passed confinement.
pub(crate) struct Confined {
    /// The canonical path, for opening; it never leaves the server.
    pub(crate) abs: PathBuf,
    /// The canonical path relative to the root, with `/` separators.
    pub(crate) rel: String,
}

/// The form rules for one component: not empty, `.` or `..`; no leading `.`; no `:`, `\` or NUL;
/// no trailing `.` or space; not `board::is_windows_reserved`. The same on every platform.
pub(crate) fn component_ok(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains([':', '\\', '\0'])
        && !name.ends_with(['.', ' '])
        && !is_windows_reserved(name)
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

/// Steps 1 and 2 of the spec's "Paths and confinement" for a board path.
pub(crate) fn confine_board(root: &Path, input: &str) -> Result<Confined, ToolError> {
    resolve(root, input, board_form_ok)
}

/// Steps 1 and 2 for a folder: the form rules without the `.board` one, and the resolved path
/// must be a folder this process can read, else `NotFound`.
pub(crate) fn confine_folder(root: &Path, input: &str) -> Result<Confined, ToolError> {
    let confined = resolve(root, input, folder_form_ok)?;
    std::fs::read_dir(&confined.abs).map_err(|_| ToolError::NotFound)?;
    Ok(confined)
}

/// Checks the form of `input`, resolves it under `root` and checks the form again on the
/// resolved path, with `form_ok` as the rule both times.
fn resolve(root: &Path, input: &str, form_ok: fn(&[&str]) -> bool) -> Result<Confined, ToolError> {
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
    let rel = resolved.join("/");
    Ok(Confined { abs, rel })
}

/// Whether two metadata name one file: the same device and inode.
#[cfg(unix)]
pub(crate) fn same_file(before: &std::fs::Metadata, opened: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    (before.dev(), before.ino()) == (opened.dev(), opened.ino())
}

// Two attributes, not `all(test, unix)`: clippy's allow-unwrap-in-tests matches only `cfg(test)`.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::same_file;

    #[test]
    fn a_swapped_file_is_another_identity() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.board"), dir.path().join("b.board"));
        std::fs::write(&a, "x").unwrap();
        std::fs::write(&b, "x").unwrap();
        let before = std::fs::metadata(&a).unwrap();
        assert!(
            same_file(&before, &std::fs::metadata(&a).unwrap()),
            "one file"
        );
        assert!(
            !same_file(&before, &std::fs::metadata(&b).unwrap()),
            "two files"
        );
        // Renamed over it: the same name and the same bytes, another file.
        std::fs::rename(&b, &a).unwrap();
        assert!(
            !same_file(&before, &std::fs::metadata(&a).unwrap()),
            "replaced"
        );
    }
}
