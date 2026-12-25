//! The bounded breadth-first walk that finds the boards under a folder.

use std::collections::VecDeque;

use serde_json::{Value, json};

use crate::beneath::{Kept, OpenRoot};
use crate::confine::confine_folder;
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
pub(crate) fn list_boards(root: &OpenRoot<'_>, under: Option<&str>) -> Result<Value, ToolError> {
    let start = match under {
        None => String::new(),
        Some(input) => {
            let start = confine_folder(root.path(), input)?;
            // The walk skips a folder it cannot read; the one the caller named is an error.
            root.folder(&start).map_err(|_| ToolError::NotFound)?;
            start
        }
    };
    let listing = walk(root, start, &Caps::DEFAULT);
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

/// Lists the boards under the folder `start`, a resolved path from the root.
pub(crate) fn walk(root: &OpenRoot<'_>, start: String, caps: &Caps) -> Listing {
    let mut walk = Walk::new(root, start, caps);
    while walk.step() {}
    walk.listing
}

/// A walk between two folders.
struct Walk<'a> {
    root: &'a OpenRoot<'a>,
    caps: &'a Caps,
    /// Folders to read, each as its path from the root and its depth below the start. Paths and
    /// not handles, so a wide tree cannot use up the process's open files.
    queue: VecDeque<(String, usize)>,
    spent: usize,
    listing: Listing,
}

impl<'a> Walk<'a> {
    fn new(root: &'a OpenRoot<'a>, start: String, caps: &'a Caps) -> Self {
        Walk {
            root,
            caps,
            queue: VecDeque::from([(start, 0)]),
            spent: 0,
            listing: Listing {
                boards: Vec::new(),
                truncated: false,
            },
        }
    }

    /// Reads the next queued folder; false once the walk is over.
    fn step(&mut self) -> bool {
        let Some((prefix, depth)) = self.queue.pop_front() else {
            return false;
        };
        if self.spent >= self.caps.entries {
            self.listing.truncated = true;
            return false;
        }
        let Ok(folder) = self.root.folder(&prefix) else {
            return true;
        };
        // Count each entry before looking at it, and stop pulling once the budget is spent,
        // so a huge folder is never read whole only to be cut.
        let mut kept = Vec::new();
        let mut out_of_budget = false;
        for entry in folder {
            if self.spent >= self.caps.entries {
                out_of_budget = true;
                break;
            }
            self.spent += 1;
            kept.extend(entry);
        }
        kept.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, kind) in kept {
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            match kind {
                Kept::Board(bytes) => {
                    if self.listing.boards.len() >= self.caps.results {
                        self.listing.truncated = true;
                        return false;
                    }
                    self.listing.boards.push(Found { path, bytes });
                }
                // A board in this subfolder would sit `depth + 2` components below the start.
                Kept::Folder if depth + 2 > self.caps.depth => self.listing.truncated = true,
                Kept::Folder => self.queue.push_back((path, depth + 1)),
            }
        }
        self.listing.truncated |= out_of_budget;
        !out_of_budget
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Caps, walk};
    use crate::beneath::Root;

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
        let root = Root::new(std::fs::canonicalize(root).unwrap());
        let listing = walk(
            &root.open().unwrap(),
            String::new(),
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

    #[cfg(unix)]
    #[test]
    fn a_queued_folder_swapped_for_a_link_is_not_listed() {
        let dir = tree(&["a.board", "s/b.board"]);
        let outside = tree(&["secret.board"]);
        let path = std::fs::canonicalize(dir.path()).unwrap();
        let root = Root::new(path.clone());
        let open = root.open().unwrap();
        let mut walk = super::Walk::new(&open, String::new(), &Caps::DEFAULT);
        assert!(walk.step(), "the root is read");
        assert_eq!(walk.queue, [("s".to_owned(), 1)], "its folder is queued");
        std::fs::rename(path.join("s"), path.join("gone")).unwrap();
        std::os::unix::fs::symlink(outside.path(), path.join("s")).unwrap();
        while walk.step() {}
        let paths: Vec<_> = walk.listing.boards.iter().map(|b| &b.path).collect();
        assert_eq!(paths, ["a.board"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_queued_folder_swapped_for_a_junction_is_not_listed() {
        let dir = tree(&["a.board", "s/b.board"]);
        let outside = tree(&["secret.board"]);
        let path = std::fs::canonicalize(dir.path()).unwrap();
        let root = Root::new(path.clone());
        let open = root.open().unwrap();
        let mut walk = super::Walk::new(&open, String::new(), &Caps::DEFAULT);
        assert!(walk.step(), "the root is read");
        assert_eq!(walk.queue, [("s".to_owned(), 1)], "its folder is queued");
        std::fs::rename(path.join("s"), path.join("gone")).unwrap();
        crate::beneath::fixture::junction(&path.join("s"), outside.path());
        while walk.step() {}
        let paths: Vec<_> = walk.listing.boards.iter().map(|b| &b.path).collect();
        assert_eq!(paths, ["a.board"]);
    }
}
