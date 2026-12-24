//! `create_board`: make a new empty board at a path under the root, never replacing anything,
//! and take it back when the folder it landed in has left the root.

use placemat_core::board::{self, Board};
use serde_json::{Value, json};

use crate::beneath::{Missing, Refused, Removal, Root, Steps, WriteStep};
use crate::confine::board_form;
use crate::error::ToolError;
use crate::read;
use crate::slot::Failed;

/// Said on standard error when a made board's folder left the root and the board is taken back.
pub(crate) const MOVED_OUT: &str = "could not confirm the folder is still inside the root";

/// Said on standard error when the file a failed create made could not be removed.
pub(crate) const NOT_REMOVED: &str = "could not remove the file a failed create made";

/// Writes one fixed line to `out`, dropping a failed write: a closed standard error must never
/// unwind a write that has already touched the disk.
pub(crate) fn note_to(out: &mut dyn std::io::Write, line: &'static str) {
    let _ = writeln!(out, "placemat: {line}");
}

/// What a refused walk or create answers.
pub(crate) fn refused(why: Refused) -> ToolError {
    match why {
        Refused::NotFound => ToolError::NotFound,
        Refused::Exists => ToolError::Exists,
        Refused::NameTooLong => ToolError::InvalidPath,
        Refused::Failed(class) => ToolError::WriteFailed {
            class: class.as_str(),
        },
    }
}

/// Makes an empty board at `path`, making missing folders on the way and never replacing what
/// is there. `stop` is asked before the walk and before the create, never after; `note` gets the
/// fixed lines for standard error. Answers the path and the new board's revision.
pub(crate) fn create_board(
    root: &Root,
    path: &str,
    steps: &Steps,
    stop: &dyn Fn() -> bool,
    note: &dyn Fn(&'static str),
) -> Result<Value, Failed> {
    let components = board_form(path)?;
    let Some((name, folders)) = components.split_last() else {
        return Err(ToolError::InvalidPath.into());
    };
    if stop() {
        return Err(Failed::Stopped);
    }
    let open = root.open()?;
    let parent = open
        .parent(folders, Missing::Make, steps)
        .map_err(refused)?;
    // Past this check the create runs to its end, so a stop never leaves half a board.
    if stop() {
        return Err(Failed::Stopped);
    }
    let text = board::write(&Board::new()).map_err(|_| ToolError::Internal)?;
    let bytes = text.as_bytes();
    let made = parent.create(name, bytes).map_err(|not_made| {
        if not_made.removal == Some(Removal::Failed) {
            note(NOT_REMOVED);
        }
        refused(not_made.why)
    })?;
    // The check starts from the root's path, so it sees the root move too. A board still under
    // the root, wherever that is now, is kept; one that left it, or is too deep to tell, is
    // taken back. Either way the path no longer names it.
    if !root.still_at(folders, &parent, WriteStep::Confirm) {
        if !open.holds(&parent) {
            // Taken back first, so a note that fails cannot leave the board outside the root.
            let removal = parent.remove_made(name, &made);
            note(MOVED_OUT);
            if removal == Removal::Failed {
                note(NOT_REMOVED);
            }
        }
        return Err(ToolError::RootUnavailable.into());
    }
    let mut body = json!({"path": path, "revision": read::revision(bytes)});
    if !made.confirmed {
        body["unconfirmed"] = json!(true);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use rustix::io::Errno;
    use serde_json::{Value, json};

    use super::{MOVED_OUT, NOT_REMOVED, create_board};
    use crate::beneath::{Root, Steps, WriteStep};
    use crate::error::ToolError;
    use crate::slot::Failed;

    /// The bytes of a new board and the revision that names them.
    const EMPTY: &str = "placemat-board version=1\n";

    /// A root and a folder outside it, both canonical.
    fn dirs() -> (
        [tempfile::TempDir; 2],
        std::path::PathBuf,
        std::path::PathBuf,
    ) {
        let keep = [(); 2].map(|()| tempfile::tempdir().unwrap());
        let [root, outside] = [0, 1].map(|i| std::fs::canonicalize(keep[i].path()).unwrap());
        (keep, root, outside)
    }

    fn never() -> bool {
        false
    }

    /// One create with the lines it wrote for standard error.
    fn created(
        root: &Path,
        path: &str,
        steps: &Steps,
    ) -> (Result<Value, Failed>, Vec<&'static str>) {
        let notes = Mutex::new(Vec::new());
        let note = |line| notes.lock().unwrap().push(line);
        let got = create_board(&Root::new(root.to_path_buf()), path, steps, &never, &note);
        (got, notes.into_inner().unwrap())
    }

    /// The `error` body of a create that must fail with a tool error.
    fn error(got: Result<Value, Failed>) -> Value {
        match got {
            Err(Failed::Tool(error)) => error.body()["error"].clone(),
            other => panic!("not a tool error: {other:?}"),
        }
    }

    /// Steps that run `act` when the create is done and the parent is about to be confirmed.
    fn at_confirm(act: impl Fn() + Send + Sync + 'static) -> Steps {
        Steps::new(move |step| {
            if step == WriteStep::Confirm {
                act();
            }
            None
        })
    }

    #[test]
    fn a_create_writes_an_empty_board_and_names_its_revision() {
        let (_keep, root, _) = dirs();
        let (got, notes) = created(&root, "a/b/new.board", &Steps::default());
        let body = got.unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("a/b/new.board")).unwrap(),
            EMPTY
        );
        assert_eq!(
            body,
            json!({"path": "a/b/new.board", "revision": crate::read::revision(EMPTY.as_bytes())})
        );
        assert!(notes.is_empty(), "{notes:?}");
        let (again, _) = created(&root, "a/b/new.board", &Steps::default());
        assert_eq!(error(again), json!({"code": "exists"}));
    }

    #[test]
    fn a_path_is_checked_for_form_and_depth_before_anything_is_made() {
        let (_keep, root, _) = dirs();
        let deep = |folders: usize| format!("{}new.board", "d/".repeat(folders));
        for path in [
            "new.txt",
            "",
            "/new.board",
            "a/../new.board",
            ".hidden/new.board",
            "con/new.board",
            &deep(16),
        ] {
            let (got, _) = created(&root, path, &Steps::default());
            assert_eq!(error(got), json!({"code": "invalid_path"}), "{path:?}");
        }
        assert!(
            std::fs::read_dir(&root).unwrap().next().is_none(),
            "something was made"
        );
        // Sixteen components, the deepest `list_boards` shows, is allowed.
        let (got, _) = created(&root, &deep(15), &Steps::default());
        assert!(got.is_ok(), "{got:?}");
    }

    #[test]
    fn every_refusal_has_its_code_and_none_is_load_failed() {
        let denied = json!({"code": "write_failed", "class": "denied"});
        let no_space = json!({"code": "write_failed", "class": "no_space"});
        let io = json!({"code": "write_failed", "class": "io"});
        let not_found = json!({"code": "not_found"});
        let invalid_path = json!({"code": "invalid_path"});
        let rows = [
            (WriteStep::WalkOpen, Errno::ACCESS, &denied),
            (WriteStep::WalkMkdir, Errno::NAMETOOLONG, &invalid_path),
            (WriteStep::Create, Errno::NOENT, &not_found),
            (WriteStep::Create, Errno::NOTDIR, &not_found),
            (WriteStep::Write, Errno::NOSPC, &no_space),
            (WriteStep::SyncFile, Errno::IO, &io),
        ];
        for (step, errno, want) in rows {
            let (_keep, root, _) = dirs();
            let steps = Steps::new(move |at| (at == step).then(|| errno.raw_os_error()));
            let (got, notes) = created(&root, "a/new.board", &steps);
            assert_eq!(&error(got), want, "{step:?} {errno:?}");
            assert!(notes.is_empty(), "{step:?}: {notes:?}");
            assert!(
                !root.join("a/new.board").exists(),
                "{step:?}: the file was left"
            );
        }
        // A file that could not be removed again is said on standard error, once.
        let (_keep, root, _) = dirs();
        let steps = Steps::new(|at| {
            let errno = [
                (WriteStep::Write, Errno::NOSPC),
                (WriteStep::Unlink, Errno::ACCESS),
            ];
            errno
                .iter()
                .find(|(step, _)| *step == at)
                .map(|(_, errno)| errno.raw_os_error())
        });
        let (got, notes) = created(&root, "new.board", &steps);
        assert_eq!(error(got), no_space);
        assert_eq!(notes, [NOT_REMOVED]);
    }

    #[test]
    fn stop_is_asked_before_the_walk_and_before_the_create_and_never_after() {
        for (stops_at, folder_made) in [(1, false), (2, true)] {
            let (_keep, root, _) = dirs();
            let asked = AtomicUsize::new(0);
            let stop = || asked.fetch_add(1, Ordering::SeqCst) + 1 == stops_at;
            let got = create_board(
                &Root::new(root.clone()),
                "a/new.board",
                &Steps::default(),
                &stop,
                &|_| {},
            );
            assert!(matches!(got, Err(Failed::Stopped)), "{stops_at}: {got:?}");
            assert_eq!(root.join("a").is_dir(), folder_made, "{stops_at}");
            assert!(!root.join("a/new.board").exists(), "{stops_at}");
        }
        let (_keep, root, _) = dirs();
        let asked = AtomicUsize::new(0);
        let stop = || asked.fetch_add(1, Ordering::SeqCst) >= 2;
        let got = create_board(
            &Root::new(root.clone()),
            "new.board",
            &Steps::default(),
            &stop,
            &|_| {},
        );
        assert!(got.is_ok(), "{got:?}");
        assert_eq!(
            asked.load(Ordering::SeqCst),
            2,
            "stop was asked after the create"
        );
    }

    #[test]
    fn a_folder_moved_within_the_root_keeps_the_board() {
        let (_keep, root, _) = dirs();
        let (from, to) = (root.join("sub"), root.join("moved"));
        let steps = at_confirm(move || std::fs::rename(&from, &to).unwrap());
        let (got, notes) = created(&root, "sub/new.board", &steps);
        assert_eq!(error(got), json!({"code": "root_unavailable"}));
        assert_eq!(
            std::fs::read_to_string(root.join("moved/new.board")).unwrap(),
            EMPTY
        );
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn a_confirm_that_fails_counts_as_moved_and_keeps_a_board_still_inside() {
        let (_keep, root, _) = dirs();
        let steps = Steps::new(|at| (at == WriteStep::Confirm).then(|| Errno::IO.raw_os_error()));
        let (got, notes) = created(&root, "sub/new.board", &steps);
        assert_eq!(error(got), json!({"code": "root_unavailable"}));
        assert_eq!(
            std::fs::read_to_string(root.join("sub/new.board")).unwrap(),
            EMPTY
        );
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn a_folder_moved_out_of_the_root_loses_the_board_and_says_so() {
        let (_keep, root, outside) = dirs();
        let (from, to) = (root.join("sub"), outside.join("sub"));
        let steps = at_confirm(move || std::fs::rename(&from, &to).unwrap());
        let (got, notes) = created(&root, "sub/new.board", &steps);
        assert_eq!(error(got), json!({"code": "root_unavailable"}));
        assert!(outside.join("sub").is_dir());
        assert!(
            !outside.join("sub/new.board").exists(),
            "the board was left outside"
        );
        assert_eq!(notes, [MOVED_OUT]);
        // When the removal fails too, the board stays outside and a second line says so.
        let (_keep, root, outside) = dirs();
        let (from, to) = (root.join("sub"), outside.join("sub"));
        let steps = Steps::new(move |step| {
            if step == WriteStep::Confirm {
                std::fs::rename(&from, &to).unwrap();
            }
            (step == WriteStep::Unlink).then(|| Errno::ACCESS.raw_os_error())
        });
        let (got, notes) = created(&root, "sub/new.board", &steps);
        assert_eq!(error(got), json!({"code": "root_unavailable"}));
        assert!(outside.join("sub/new.board").exists());
        assert_eq!(notes, [MOVED_OUT, NOT_REMOVED]);
    }

    #[test]
    fn a_board_moved_out_is_taken_back_before_the_note_even_when_the_note_fails() {
        let (_keep, root, outside) = dirs();
        let (from, to) = (root.join("sub"), outside.join("sub"));
        let steps = at_confirm(move || std::fs::rename(&from, &to).unwrap());
        let left = outside.join("sub/new.board");
        let seen = Mutex::new(Vec::new());
        let note = |line| seen.lock().unwrap().push((line, left.exists()));
        let got = create_board(&Root::new(root), "sub/new.board", &steps, &never, &note);
        assert_eq!(error(got), json!({"code": "root_unavailable"}));
        assert_eq!(seen.into_inner().unwrap(), [(MOVED_OUT, false)]);
        // A note that fails by unwinding must not keep the board outside the root.
        let (_keep, root, outside) = dirs();
        let (from, to) = (root.join("sub"), outside.join("sub"));
        let steps = at_confirm(move || std::fs::rename(&from, &to).unwrap());
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let note = |_: &'static str| panic!("standard error is closed");
            create_board(&Root::new(root), "sub/new.board", &steps, &never, &note)
        }));
        assert!(unwound.is_err());
        assert!(
            !outside.join("sub/new.board").exists(),
            "the board was left outside"
        );
    }

    #[test]
    fn a_note_on_a_closed_stream_is_dropped_without_unwinding() {
        struct Closed;
        impl std::io::Write for Closed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
        }
        super::note_to(&mut Closed, MOVED_OUT);
        let mut open = Vec::new();
        super::note_to(&mut open, MOVED_OUT);
        assert_eq!(open, format!("placemat: {MOVED_OUT}\n").as_bytes());
    }

    #[test]
    fn a_folder_moved_deeper_than_sixteen_levels_counts_as_moved_out() {
        // `sub` under `levels` folders is `levels + 1` hops from the root.
        for (levels, kept) in [(15, true), (16, false)] {
            let (_keep, root, _) = dirs();
            let under = root.join("d/".repeat(levels));
            std::fs::create_dir_all(&under).unwrap();
            let (from, to) = (root.join("sub"), under.join("sub"));
            let steps = at_confirm(move || std::fs::rename(&from, &to).unwrap());
            let (got, notes) = created(&root, "sub/new.board", &steps);
            assert_eq!(error(got), json!({"code": "root_unavailable"}), "{levels}");
            assert_eq!(under.join("sub/new.board").exists(), kept, "{levels}");
            assert_eq!(notes.is_empty(), kept, "{levels}: {notes:?}");
        }
    }

    #[test]
    fn a_parent_swapped_out_of_the_root_mid_create_is_a_success_or_root_unavailable() {
        // Two seconds of creates, and 200 at least however slow the disk.
        let started = Instant::now();
        let rounds =
            (0..).take_while(|round| *round < 200 || started.elapsed() < Duration::from_secs(2));
        let (_keep, root, outside) = dirs();
        let (inside, decoy) = (root.join("sub"), outside.join("sub"));
        std::fs::create_dir(&inside).unwrap();
        std::fs::create_dir(&decoy).unwrap();
        let served = Root::new(root.clone());
        let done = AtomicBool::new(false);
        let (mut made, mut unavailable) = (0, 0);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                // Exchanged, so `sub` is always a folder: the real one or the one from outside.
                while !done.load(Ordering::SeqCst) {
                    for _ in 0..2 {
                        let _ = renameat_with(CWD, &inside, CWD, &decoy, RenameFlags::EXCHANGE);
                    }
                }
            });
            for round in rounds {
                let path = format!("sub/b{round}.board");
                match create_board(&served, &path, &Steps::default(), &never, &|_| {}) {
                    Ok(_) => made += 1,
                    Err(Failed::Tool(ToolError::RootUnavailable)) => unavailable += 1,
                    other => {
                        done.store(true, Ordering::SeqCst);
                        panic!("round {round}: {other:?}");
                    }
                }
            }
            done.store(true, Ordering::SeqCst);
        });
        println!("{made} made, {unavailable} root_unavailable");
        assert!(made + unavailable >= 200, "{made} + {unavailable} rounds");
        // Every success is a whole board in one of the two folders that were `sub`.
        let boards = [&inside, &decoy].map(|dir| std::fs::read_dir(dir).unwrap().count());
        assert!(
            boards[0] + boards[1] >= made,
            "{boards:?} boards for {made} successes"
        );
        for dir in [&inside, &decoy] {
            for entry in std::fs::read_dir(dir).unwrap() {
                assert_eq!(
                    std::fs::read_to_string(entry.unwrap().path()).unwrap(),
                    EMPTY
                );
            }
        }
    }
}
