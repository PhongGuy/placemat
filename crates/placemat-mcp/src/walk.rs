//! The bounded breadth-first walk that finds the boards under a folder.

use std::collections::VecDeque;
use std::path::Path;

use serde_json::{Value, json};

use crate::confine::{component_ok, confine_folder, is_board_name};
use crate::error::ToolError;
use crate::fence::escape;
use crate::read::PAGE_BYTES;

/// The limits that end a walk early.
pub(crate) struct Caps {
    /// Most boards listed.
    pub(crate) results: usize,
    /// Most path components a listed board has below the start folder.
    pub(crate) depth: usize,
    /// Most directory entries read, skipped ones included.
    pub(crate) entries: usize,
}

impl Caps {
    /// The limits the server runs with.
    pub(crate) const DEFAULT: Caps = Caps {
        results: 500,
        depth: 16,
        entries: 50_000,
    };
}

/// One board the walk found.
pub(crate) struct Found {
    /// The path from the root, with `/` separators.
    pub(crate) path: String,
    /// The file's length.
    pub(crate) bytes: u64,
}

/// What a walk found, and whether a cap stopped it before it saw everything.
pub(crate) struct Listing {
    pub(crate) boards: Vec<Found>,
    pub(crate) truncated: bool,
}

/// Answers `list_boards`: the boards under the root, or under the folder `under` names, as many
/// as fit in [`PAGE_BYTES`] of escaped JSON; `truncated` when a limit left any out.
pub(crate) fn list_boards(root: &Path, under: Option<&str>) -> Result<Value, ToolError> {
    let start = match under {
        None => root.to_path_buf(),
        Some(input) => confine_folder(root, input)?.abs,
    };
    let listing = walk(root, &start, &Caps::DEFAULT);
    let body =
        |boards: Vec<Value>, truncated: bool| json!({ "boards": boards, "truncated": truncated });
    // Measure each entry as it will be sent, on top of the empty answer. `false` is the longer
    // flag, so the cap holds whichever one is sent.
    let mut boards = Vec::new();
    let mut truncated = listing.truncated;
    let mut sent = body(Vec::new(), false).to_string().len();
    for found in listing.boards {
        let value = json!({ "path": found.path, "bytes": found.bytes });
        let size = escape(&value.to_string()).len() + usize::from(!boards.is_empty());
        if sent + size > PAGE_BYTES {
            truncated = true;
            break;
        }
        sent += size;
        boards.push(value);
    }
    Ok(body(boards, truncated))
}

/// An entry kept from one folder: a board with its length, or a folder to queue.
enum Kept {
    Board(u64),
    Folder,
}

/// Lists the boards under `start`, a folder inside `root`, both canonical.
pub(crate) fn walk(root: &Path, start: &Path, caps: &Caps) -> Listing {
    let mut listing = Listing {
        boards: Vec::new(),
        truncated: false,
    };
    let base = rel_of(root, start);
    // Each queued folder carries its root-relative prefix and its depth below `start`.
    let mut queue = VecDeque::from([(start.to_path_buf(), base, 0usize)]);
    let mut spent = 0usize;
    while let Some((dir, prefix, depth)) = queue.pop_front() {
        if spent >= caps.entries {
            listing.truncated = true;
            break;
        }
        let Ok(reader) = std::fs::read_dir(&dir) else {
            continue;
        };
        // Count each entry before looking at it, and stop pulling once the budget is spent,
        // so a huge folder is never read whole only to be cut.
        let mut kept = Vec::new();
        let mut out_of_budget = false;
        for entry in reader {
            if spent >= caps.entries {
                out_of_budget = true;
                break;
            }
            spent += 1;
            if let Some(found) = entry.ok().and_then(|e| keep(&e)) {
                kept.push(found);
            }
        }
        kept.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, kind) in kept {
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            match kind {
                Kept::Board(bytes) => {
                    if listing.boards.len() >= caps.results {
                        listing.truncated = true;
                        return listing;
                    }
                    listing.boards.push(Found { path, bytes });
                }
                // A board in this subfolder would sit `depth + 2` components below `start`.
                Kept::Folder if depth + 2 > caps.depth => listing.truncated = true,
                Kept::Folder => queue.push_back((dir.join(&name), path, depth + 1)),
            }
        }
        if out_of_budget {
            listing.truncated = true;
            break;
        }
    }
    listing
}

/// Keeps a board or a folder whose name passes the form rules; links, other file types and
/// entries whose name, type or length cannot be read are dropped.
fn keep(entry: &std::fs::DirEntry) -> Option<(String, Kept)> {
    let name = entry.file_name().into_string().ok()?;
    if !component_ok(&name) {
        return None;
    }
    let kind = entry.file_type().ok()?;
    if kind.is_dir() {
        return Some((name, Kept::Folder));
    }
    if kind.is_file() && is_board_name(&name) {
        let bytes = entry.metadata().ok()?.len();
        return Some((name, Kept::Board(bytes)));
    }
    None
}

/// `start` relative to `root` with `/` separators; empty for the root itself.
fn rel_of(root: &Path, start: &Path) -> String {
    start
        .strip_prefix(root)
        .unwrap_or(Path::new(""))
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Caps, walk};

    fn tree(files: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        dir
    }

    fn listed(root: &Path, results: usize, depth: usize, entries: usize) -> (Vec<String>, bool) {
        let root = std::fs::canonicalize(root).unwrap();
        let listing = walk(
            &root,
            &root,
            &Caps {
                results,
                depth,
                entries,
            },
        );
        (
            listing.boards.into_iter().map(|b| b.path).collect(),
            listing.truncated,
        )
    }

    fn owned(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn the_default_caps_are_the_specs() {
        let caps = Caps::DEFAULT;
        assert_eq!((caps.results, caps.depth, caps.entries), (500, 16, 50_000));
    }

    #[test]
    fn a_board_past_the_result_cap_truncates() {
        let dir = tree(&["a.board", "b.board", "c.board"]);
        assert_eq!(
            listed(dir.path(), 2, 16, 100),
            (owned(&["a.board", "b.board"]), true)
        );
        assert!(!listed(dir.path(), 3, 16, 100).1, "exactly the cap");
    }

    #[test]
    fn a_folder_past_the_depth_cap_is_not_read_and_truncates() {
        let dir = tree(&["a.board", "s/b.board", "s/t/c.board"]);
        assert_eq!(
            listed(dir.path(), 500, 2, 100),
            (owned(&["a.board", "s/b.board"]), true)
        );
        let all = owned(&["a.board", "s/b.board", "s/t/c.board"]);
        assert_eq!(listed(dir.path(), 500, 3, 100), (all, false));
        let shallow = tree(&["a.board", "s/b.board"]);
        assert!(
            !listed(shallow.path(), 500, 2, 100).1,
            "nothing deeper to miss"
        );
    }

    #[test]
    fn a_folder_larger_than_the_budget_is_cut_while_it_is_read() {
        let names = ["a.board", "b.board", "c.board", "d.board", "e.board"];
        let dir = tree(&names);
        let (got, truncated) = listed(dir.path(), 500, 16, 3);
        assert!(truncated, "{got:?}");
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(got.iter().all(|p| names.contains(&p.as_str())), "{got:?}");
        assert!(got.is_sorted(), "what was read is sorted: {got:?}");
    }

    #[test]
    fn a_budget_that_is_exactly_enough_does_not_truncate() {
        let dir = tree(&["a.board", "b.board", "c.board"]);
        assert_eq!(
            listed(dir.path(), 500, 16, 3),
            (owned(&["a.board", "b.board", "c.board"]), false)
        );
        // Three entries spend it, so the folder among them is never read.
        let nested = tree(&["a.board", "b.board", "s/c.board"]);
        assert_eq!(
            listed(nested.path(), 500, 16, 3),
            (owned(&["a.board", "b.board"]), true)
        );
    }
}
