//! `read` and `replace` against a real file system: an errno injected at every step, the board
//! changed while a step is held, and a second thread swapping links in while replaces run.

use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rustix::io::Errno;

use super::super::Root;
use super::replace::Outcome;
use super::tests::{acting, dirs, exchange, failing, names, rounds, while_swapping};
use super::{Class, Missing, Step, Steps};
use crate::error::ToolError;

const OLD: &[u8] = b"placemat-board version=1\n";
const NEW: &[u8] = b"placemat-board version=1\n\n// new\n";

fn never() -> bool {
    false
}

/// One replace of `sub/b.board`, which holds `OLD` with mode 0o640, under `steps`. Its folder
/// is said to be in place whenever that is asked.
fn replaced(root: &Path, steps: &Steps) -> Outcome {
    replaced_while(root, steps, &|| true)
}

/// As `replaced`, with `in_place` asked whether the folder is where it was.
fn replaced_while(root: &Path, steps: &Steps, in_place: &dyn Fn() -> bool) -> Outcome {
    let sub = root.join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("b.board"), OLD).unwrap();
    let mode = std::fs::Permissions::from_mode(0o640);
    std::fs::set_permissions(sub.join("b.board"), mode).unwrap();
    let root = Root::new(root.to_path_buf());
    let root = root.open().unwrap();
    let parent = root.parent(&["sub"], Missing::Refuse, steps).unwrap();
    let original = parent.read("b.board").unwrap();
    assert_eq!(original.bytes, OLD);
    let (expected, mode) = (&original.bytes, original.mode);
    parent.replace("b.board", expected, mode, NEW, &never, in_place)
}

#[test]
fn a_replace_asks_twice_whether_its_folder_is_in_place_and_leaves_the_board_when_not() {
    // Which question is answered no, from 0; there is no third one to answer.
    for (no, questions, want) in [
        (0, 1, Outcome::Changed),
        (1, 2, Outcome::Changed),
        (2, 2, Outcome::Replaced { unconfirmed: false }),
    ] {
        let d = dirs();
        let seen = Arc::new(Mutex::new(Vec::<Step>::new()));
        let steps = {
            let seen = Arc::clone(&seen);
            Steps::new(move |step| {
                seen.lock().unwrap().push(step);
                None
            })
        };
        // The steps that had run when each question was asked.
        let asked = Mutex::new(Vec::<Vec<Step>>::new());
        let in_place = || {
            let mut asked = asked.lock().unwrap();
            asked.push(seen.lock().unwrap().clone());
            asked.len() - 1 != no
        };
        assert_eq!(replaced_while(&d.root, &steps, &in_place), want, "{no}");
        let asked = asked.into_inner().unwrap();
        assert_eq!(asked.len(), questions, "{no}");
        // Before anything is made, then before the comparison.
        assert!(!asked[0].contains(&Step::TempCreate), "{no}: {asked:?}");
        if let Some(second) = asked.get(1) {
            assert_eq!(second.last(), Some(&Step::TempSync), "{no}");
        }
        let seen = seen.lock().unwrap();
        assert_eq!(seen.contains(&Step::TempCreate), no != 0, "{no}: {seen:?}");
        assert_eq!(seen.contains(&Step::Rename), no == 2, "{no}: {seen:?}");
        let sub = d.root.join("sub");
        assert_eq!(names(&sub), ["b.board"], "{no}: a file was left");
        let held = if no == 2 { NEW } else { OLD };
        assert_eq!(std::fs::read(sub.join("b.board")).unwrap(), held, "{no}");
        let mode = std::fs::metadata(sub.join("b.board")).unwrap().mode();
        assert_eq!(mode & 0o7777, 0o640, "{no}: the board's mode");
    }
}

#[test]
fn a_read_keeps_the_bytes_and_follows_no_link() {
    let d = dirs();
    std::fs::write(d.outside.join("o.board"), OLD).unwrap();
    std::fs::write(d.root.join("b.board"), OLD).unwrap();
    symlink(d.outside.join("o.board"), d.root.join("l.board")).unwrap();
    std::fs::create_dir(d.root.join("d.board")).unwrap();
    let root = Root::new(d.root.clone());
    let root = root.open().unwrap();
    let parent = root
        .parent(&[], Missing::Refuse, &Steps::default())
        .unwrap();
    assert_eq!(parent.read("b.board").unwrap().bytes, OLD);
    for name in ["l.board", "d.board", "nope.board"] {
        let got = parent.read(name);
        assert!(matches!(got, Err(ToolError::NotFound)), "{name}: {got:?}");
    }
}

#[test]
fn a_replace_swaps_the_bytes_keeps_the_mode_and_leaves_no_temporary_file() {
    let d = dirs();
    let ended = replaced(&d.root, &Steps::default());
    assert_eq!(ended, Outcome::Replaced { unconfirmed: false });
    let board = d.root.join("sub/b.board");
    assert_eq!(std::fs::read(&board).unwrap(), NEW);
    let mode = std::fs::metadata(&board).unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o640, "the board's mode");
    assert_eq!(names(&d.root.join("sub")), ["b.board"]);
}

#[test]
fn a_replace_keeps_only_the_permission_bits_never_setuid_or_setgid() {
    for (old, kept) in [(0o2644, 0o644), (0o4755, 0o755)] {
        let d = dirs();
        let board = d.root.join("b.board");
        std::fs::write(&board, OLD).unwrap();
        std::fs::set_permissions(&board, std::fs::Permissions::from_mode(old)).unwrap();
        let root = Root::new(d.root.clone());
        let root = root.open().unwrap();
        let parent = root
            .parent(&[], Missing::Refuse, &Steps::default())
            .unwrap();
        let original = parent.read("b.board").unwrap();
        let ended = parent.replace(
            "b.board",
            &original.bytes,
            original.mode,
            NEW,
            &never,
            &|| true,
        );
        assert_eq!(ended, Outcome::Replaced { unconfirmed: false }, "{old:o}");
        let mode = std::fs::metadata(&board).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, kept, "{old:o}");
    }
}

#[test]
fn a_replace_fails_by_errno_with_the_board_untouched_and_no_temporary_file() {
    use Outcome::{Changed, Failed};
    let rows = [
        (Step::TempCreate, Errno::ACCESS, Failed(Class::Denied)),
        (Step::TempCreate, Errno::ROFS, Failed(Class::Denied)),
        (Step::TempCreate, Errno::NOSPC, Failed(Class::NoSpace)),
        (Step::TempCreate, Errno::NAMETOOLONG, Failed(Class::Io)),
        (Step::TempCreate, Errno::NOENT, Changed),
        (Step::TempCreate, Errno::NOTDIR, Changed),
        (Step::TempWrite, Errno::NOSPC, Failed(Class::NoSpace)),
        (Step::TempWrite, Errno::DQUOT, Failed(Class::NoSpace)),
        (Step::TempWrite, Errno::IO, Failed(Class::Io)),
        (Step::TempChmod, Errno::PERM, Failed(Class::Denied)),
        (Step::TempSync, Errno::IO, Failed(Class::Io)),
        (Step::Reopen, Errno::ACCESS, Failed(Class::Denied)),
        (Step::Reopen, Errno::IO, Failed(Class::Io)),
        (Step::Reopen, Errno::NOENT, Changed),
        (Step::Reopen, Errno::LOOP, Changed),
        (Step::Reopen, Errno::NOTDIR, Changed),
        (Step::Rename, Errno::ACCESS, Failed(Class::Denied)),
        (Step::Rename, Errno::NOSPC, Failed(Class::NoSpace)),
        (Step::Rename, Errno::XDEV, Failed(Class::Io)),
        (Step::Rename, Errno::ISDIR, Changed),
        (Step::Rename, Errno::NOTEMPTY, Changed),
        (Step::Rename, Errno::NOTDIR, Changed),
    ];
    for (step, errno, want) in rows {
        let d = dirs();
        let ended = replaced(&d.root, &failing(&[(step, 0, errno)]));
        assert_eq!(ended, want, "{step:?} {errno:?}");
        let sub = d.root.join("sub");
        assert_eq!(
            names(&sub),
            ["b.board"],
            "{step:?} {errno:?}: a file was left"
        );
        assert_eq!(std::fs::read(sub.join("b.board")).unwrap(), OLD, "{step:?}");
    }
}

#[test]
fn a_taken_temporary_name_is_tried_again_four_times_at_most() {
    for (taken, want) in [
        (1, Outcome::Replaced { unconfirmed: false }),
        (3, Outcome::Replaced { unconfirmed: false }),
        (4, Outcome::Failed(Class::Io)),
    ] {
        let d = dirs();
        let rows: Vec<_> = (0..taken)
            .map(|nth| (Step::TempCreate, nth, Errno::EXIST))
            .collect();
        assert_eq!(replaced(&d.root, &failing(&rows)), want, "{taken} taken");
        assert_eq!(names(&d.root.join("sub")), ["b.board"], "{taken} taken");
    }
}

#[test]
fn a_board_changed_while_a_step_is_held_is_changed_and_left_alone() {
    type Act = fn(&Path);
    let rows: [(&str, Step, Act); 6] = [
        ("rewritten", Step::Reopen, |b| {
            std::fs::write(b, "other").unwrap()
        }),
        ("rewritten at the same length", Step::Reopen, |b| {
            std::fs::write(b, OLD.to_ascii_uppercase()).unwrap();
        }),
        ("removed", Step::Reopen, |b| {
            std::fs::remove_file(b).unwrap()
        }),
        // The target holds the old bytes, so only the reopen's NOFOLLOW makes it changed.
        ("a link", Step::Reopen, |b| {
            std::fs::write(b.with_file_name("elsewhere"), OLD).unwrap();
            std::fs::remove_file(b).unwrap();
            symlink(b.with_file_name("elsewhere"), b).unwrap();
        }),
        ("a folder", Step::Reopen, |b| {
            std::fs::remove_file(b).unwrap();
            std::fs::create_dir(b).unwrap();
        }),
        // After the compare, so the rename itself meets the folder.
        ("a folder at the rename", Step::Rename, |b| {
            std::fs::remove_file(b).unwrap();
            std::fs::create_dir(b).unwrap();
        }),
    ];
    for (what, step, act) in rows {
        let d = dirs();
        let board = d.root.join("sub/b.board");
        let steps = {
            let board = board.clone();
            acting(step, move || act(&board))
        };
        assert_eq!(replaced(&d.root, &steps), Outcome::Changed, "{what}");
        let left = names(&d.root.join("sub"));
        assert!(
            left.iter().all(|name| !name.ends_with(".tmp")),
            "{what}: {left:?}"
        );
        // What the racer put there is still what is there.
        let now = std::fs::read(&board).unwrap_or_default();
        assert_ne!(now, NEW, "{what}");
    }
}

#[test]
fn a_stop_after_the_temporary_file_is_written_leaves_the_board() {
    let d = dirs();
    let sub = d.root.join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("b.board"), OLD).unwrap();
    let root = Root::new(d.root.clone());
    let root = root.open().unwrap();
    let parent = root
        .parent(&["sub"], Missing::Refuse, &Steps::default())
        .unwrap();
    let original = parent.read("b.board").unwrap();
    let asked = AtomicUsize::new(0);
    let stop = || {
        asked.fetch_add(1, Ordering::SeqCst);
        // The temporary file is whole by now, and still there to be removed.
        assert_eq!(names(&sub).len(), 2, "stop was asked before the write");
        true
    };
    let ended = parent.replace(
        "b.board",
        &original.bytes,
        original.mode,
        NEW,
        &stop,
        &|| true,
    );
    assert_eq!(ended, Outcome::Stopped);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "stop is asked once");
    assert_eq!(names(&sub), ["b.board"]);
    assert_eq!(std::fs::read(sub.join("b.board")).unwrap(), OLD);
}

#[test]
fn a_failed_folder_sync_is_replaced_but_unconfirmed() {
    let d = dirs();
    let ended = replaced(&d.root, &failing(&[(Step::SyncFolder, 0, Errno::IO)]));
    assert_eq!(ended, Outcome::Replaced { unconfirmed: true });
    assert_eq!(std::fs::read(d.root.join("sub/b.board")).unwrap(), NEW);
    assert_eq!(names(&d.root.join("sub")), ["b.board"]);
}

#[test]
fn a_folder_removed_before_the_temporary_file_is_changed() {
    let d = dirs();
    let sub = d.root.join("sub");
    let steps = {
        let sub = sub.clone();
        acting(Step::TempCreate, move || {
            std::fs::remove_dir_all(&sub).unwrap()
        })
    };
    assert_eq!(replaced(&d.root, &steps), Outcome::Changed);
    assert!(!sub.exists());
}

#[test]
fn a_replace_never_writes_through_a_link_swapped_in_for_its_folder() {
    let d = dirs();
    let (sub, link) = (d.root.join("sub"), d.root.join("link"));
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("b.board"), OLD).unwrap();
    std::fs::write(d.outside.join("b.board"), "outside").unwrap();
    symlink(&d.outside, &link).unwrap();
    let root = Root::new(d.root.clone());
    let started = std::time::Instant::now();
    let (mut swapped, mut refused) = (0, 0);
    let mut last = OLD.to_vec();
    while_swapping(
        || {
            exchange(&sub, &link);
        },
        || {
            for round in rounds() {
                let opened = root.open().unwrap();
                let Ok(parent) = opened.parent(&["sub"], Missing::Refuse, &Steps::default()) else {
                    refused += 1;
                    continue;
                };
                // The handle is on the real folder, so nothing after it can fail or stray.
                let original = parent.read("b.board").unwrap();
                assert_eq!(original.bytes, last, "round {round}");
                let new = format!("round {round}").into_bytes();
                let ended = parent.replace(
                    "b.board",
                    &original.bytes,
                    original.mode,
                    &new,
                    &never,
                    &|| true,
                );
                assert_eq!(
                    ended,
                    Outcome::Replaced { unconfirmed: false },
                    "round {round}"
                );
                last = new;
                swapped += 1;
            }
        },
    );
    println!(
        "{swapped} replaced, {refused} refused in {:?}",
        started.elapsed()
    );
    assert_eq!(names(&d.outside), ["b.board"], "a file was made outside");
    assert_eq!(
        std::fs::read(d.outside.join("b.board")).unwrap(),
        b"outside"
    );
    assert_eq!(names(&sub), ["b.board"], "a temporary file was left");
    assert_eq!(std::fs::read(sub.join("b.board")).unwrap(), last);
}

#[test]
fn a_replace_never_writes_through_a_link_swapped_in_for_the_board() {
    let d = dirs();
    let sub = d.root.join("sub");
    let (board, link) = (sub.join("b.board"), sub.join("l.board"));
    let target = d.outside.join("b.board");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(&board, OLD).unwrap();
    std::fs::write(&target, "outside").unwrap();
    symlink(&target, &link).unwrap();
    let root = Root::new(d.root.clone());
    let started = std::time::Instant::now();
    let mut ends = [0usize; 3];
    while_swapping(
        || {
            // A rename that lands on the link replaces the link, so it is put back.
            let is_link = |path| std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink());
            if !is_link(&board) && !is_link(&link) {
                let _ = std::fs::remove_file(&link);
                let _ = symlink(&target, &link);
            }
            exchange(&board, &link);
        },
        || {
            for round in rounds() {
                let opened = root.open().unwrap();
                let parent = opened
                    .parent(&["sub"], Missing::Refuse, &Steps::default())
                    .unwrap();
                let original = match parent.read("b.board") {
                    Ok(original) => original,
                    Err(ToolError::NotFound) => {
                        ends[0] += 1;
                        continue;
                    }
                    Err(other) => panic!("round {round}: {other:?}"),
                };
                let new = format!("round {round}").into_bytes();
                let ended = parent.replace(
                    "b.board",
                    &original.bytes,
                    original.mode,
                    &new,
                    &never,
                    &|| true,
                );
                match ended {
                    Outcome::Replaced { unconfirmed: false } => ends[1] += 1,
                    Outcome::Changed => ends[2] += 1,
                    Outcome::Replaced { unconfirmed: true }
                    | Outcome::Stopped
                    | Outcome::Failed(_) => panic!("round {round}: {ended:?}"),
                }
            }
        },
    );
    let [link_read, swapped, changed] = ends;
    println!(
        "{link_read} read a link, {swapped} replaced, {changed} changed in {:?}",
        started.elapsed()
    );
    assert_eq!(names(&d.outside), ["b.board"], "a file was made outside");
    assert_eq!(std::fs::read(&target).unwrap(), b"outside");
    let left = names(&sub);
    assert!(
        left.iter()
            .all(|name| name == "b.board" || name == "l.board"),
        "a temporary file was left: {left:?}"
    );
}
