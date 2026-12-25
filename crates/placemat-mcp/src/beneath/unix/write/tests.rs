//! The walk and the create against a real file system: what each makes, what each refuses, an
//! errno injected at every step, and a second thread swapping links in while they run.

use std::os::unix::fs::{MetadataExt as _, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustix::fs::{CWD, RenameFlags, Stat, fstat, lstat, renameat_with};
use rustix::io::Errno;

use super::super::Root;
use super::{Class, Missing, NotMade, Refused, Removal, Step, Steps, same};

/// How long each swap loop runs, and the fewest rounds it makes however slow the disk.
const SWAP_FOR: Duration = Duration::from_secs(2);
const ROUNDS_MIN: usize = 200;

/// The round numbers of one swap loop: `ROUNDS_MIN` of them, then more until `SWAP_FOR` is up.
pub(super) fn rounds() -> impl Iterator<Item = usize> {
    let started = Instant::now();
    (0..).take_while(move |round| *round < ROUNDS_MIN || started.elapsed() < SWAP_FOR)
}

/// A root and a folder outside it, both canonical.
pub(super) struct Dirs {
    _keep: [tempfile::TempDir; 2],
    pub(super) root: PathBuf,
    pub(super) outside: PathBuf,
}

pub(super) fn dirs() -> Dirs {
    let keep = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let [root, outside] = [0, 1].map(|i| std::fs::canonicalize(keep[i].path()).unwrap());
    Dirs {
        _keep: keep,
        root,
        outside,
    }
}

/// Steps that fail with `errno` the `nth` time (from 0) `step` is reached, for every row.
pub(super) fn failing(rows: &[(Step, usize, Errno)]) -> Steps {
    let rows = rows.to_vec();
    let seen = Mutex::new(Vec::<Step>::new());
    Steps::new(move |step| {
        let mut seen = seen.lock().unwrap();
        let nth = seen.iter().filter(|s| **s == step).count();
        seen.push(step);
        rows.iter()
            .find(|(at, n, _)| *at == step && *n == nth)
            .map(|(_, _, errno)| errno.raw_os_error())
    })
}

/// Steps that run `act` the first time `step` is reached, then let the step go on.
pub(super) fn acting(step: Step, act: impl Fn() + Send + Sync + 'static) -> Steps {
    let done = AtomicBool::new(false);
    Steps::new(move |at| {
        if at == step && !done.swap(true, Ordering::SeqCst) {
            act();
        }
        None
    })
}

/// The names in `dir`, sorted.
pub(super) fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Swaps what the two names hold in one step, so neither is ever missing; false when it failed.
pub(super) fn exchange(a: &Path, b: &Path) -> bool {
    renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE).is_ok()
}

/// Runs `work` while another thread calls `swap` over and over, always an even number of
/// times, so a swap that undoes itself leaves things as they began.
pub(super) fn while_swapping<T>(swap: impl Fn() + Sync, work: impl FnOnce() -> T) -> T {
    struct Done<'a>(&'a AtomicBool);
    impl Drop for Done<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::SeqCst) {
                swap();
                swap();
            }
        });
        // Set on a panic too, or the scope would wait for the swapper for ever.
        let _done = Done(&done);
        work()
    })
}

/// Whether `stat` names what is at `path` now, a link there not followed.
fn is_at(stat: &Stat, path: &Path) -> bool {
    same(stat, &lstat(path).unwrap())
}

fn is_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

#[test]
fn the_walk_makes_missing_folders_only_when_told_to() {
    let d = dirs();
    let root = Root::new(d.root.clone());
    let root = root.open().unwrap();
    let none = Steps::default();
    let refused = root.parent(&["a", "b", "c"], Missing::Refuse, &none);
    assert_eq!(refused.map(|_| ()), Err(Refused::NotFound));
    assert!(names(&d.root).is_empty(), "a refused walk made a folder");
    let parent = root.parent(&["a", "b", "c"], Missing::Make, &none).unwrap();
    assert!(is_at(&parent.stat, &d.root.join("a/b/c")), "not a/b/c");
    let held = fstat(&parent.handle).unwrap();
    assert!(
        same(&held, &parent.stat),
        "the stat kept is not the handle's"
    );
    let made = std::fs::metadata(d.root.join("a/b/c")).unwrap();
    assert_eq!(parent.gained.len(), 3, "one handle per folder that gained");
    // The umask narrows 0o777 exactly as it does for a folder std makes.
    std::fs::create_dir(d.root.join("plain")).unwrap();
    let plain = std::fs::metadata(d.root.join("plain")).unwrap();
    assert_eq!(made.mode(), plain.mode(), "the folder's mode");
    // Folders that are there are walked under either rule, and gain nothing.
    for missing in [Missing::Make, Missing::Refuse] {
        let again = root.parent(&["a", "b"], missing, &none).unwrap();
        assert!(again.gained.is_empty(), "{missing:?}");
    }
    let top = root.parent(&[], Missing::Refuse, &none).unwrap();
    assert!(is_at(&top.stat, &d.root), "no folders is the root");
}

#[test]
fn the_walk_follows_no_link_and_enters_no_file() {
    let d = dirs();
    std::fs::create_dir(d.outside.join("in")).unwrap();
    symlink(&d.outside, d.root.join("out")).unwrap();
    symlink(d.root.join("nowhere"), d.root.join("ghost")).unwrap();
    std::fs::create_dir(d.root.join("real")).unwrap();
    symlink(d.root.join("real"), d.root.join("near")).unwrap();
    std::fs::write(d.root.join("file"), "x").unwrap();
    let root = Root::new(d.root.clone());
    let root = root.open().unwrap();
    for folders in [
        &["out"][..],
        &["out", "in"],
        &["out", "new"],
        &["ghost"],
        &["ghost", "new"],
        &["near"],
        &["file"],
        &["file", "new"],
        &["real", "..", "out"],
    ] {
        for missing in [Missing::Make, Missing::Refuse] {
            let got = root.parent(folders, missing, &Steps::default());
            assert_eq!(
                got.map(|_| ()),
                Err(Refused::NotFound),
                "{folders:?} {missing:?}"
            );
        }
    }
    assert_eq!(names(&d.outside), ["in"], "a folder was made outside");
    assert!(
        !d.root.join("nowhere").exists(),
        "made through a dangling link"
    );
    assert!(names(&d.root.join("real")).is_empty());
}

#[test]
fn the_walk_fails_by_errno_and_keeps_the_folders_made_before() {
    use Refused::{Failed, NameTooLong, NotFound};
    // A walk of a/b on an empty root reaches WalkOpen five times (the root, a missing, a made,
    // b missing, b made) and WalkMkdir twice.
    let rows = [
        (
            Step::WalkOpen,
            0,
            Errno::ACCESS,
            Failed(Class::Denied),
            (false, false),
        ),
        (
            Step::WalkOpen,
            1,
            Errno::PERM,
            Failed(Class::Denied),
            (false, false),
        ),
        (
            Step::WalkOpen,
            2,
            Errno::ROFS,
            Failed(Class::Denied),
            (true, false),
        ),
        (Step::WalkOpen, 3, Errno::NOTDIR, NotFound, (true, false)),
        (Step::WalkOpen, 3, Errno::LOOP, NotFound, (true, false)),
        (
            Step::WalkOpen,
            3,
            Errno::NAMETOOLONG,
            NameTooLong,
            (true, false),
        ),
        (Step::WalkOpen, 4, Errno::NOENT, NotFound, (true, true)),
        (
            Step::WalkOpen,
            4,
            Errno::IO,
            Failed(Class::Io),
            (true, true),
        ),
        (
            Step::WalkMkdir,
            0,
            Errno::NOSPC,
            Failed(Class::NoSpace),
            (false, false),
        ),
        (
            Step::WalkMkdir,
            0,
            Errno::MFILE,
            Failed(Class::Io),
            (false, false),
        ),
        (
            Step::WalkMkdir,
            1,
            Errno::DQUOT,
            Failed(Class::NoSpace),
            (true, false),
        ),
        (
            Step::WalkMkdir,
            1,
            Errno::ACCESS,
            Failed(Class::Denied),
            (true, false),
        ),
        (Step::WalkMkdir, 1, Errno::NOENT, NotFound, (true, false)),
        (
            Step::WalkMkdir,
            1,
            Errno::NAMETOOLONG,
            NameTooLong,
            (true, false),
        ),
    ];
    for (step, nth, errno, want, left) in rows {
        let d = dirs();
        let root = Root::new(d.root.clone());
        let root = root.open().unwrap();
        let got = root.parent(&["a", "b"], Missing::Make, &failing(&[(step, nth, errno)]));
        assert_eq!(got.map(|_| ()), Err(want), "{step:?} {nth} {errno:?}");
        let found = (is_dir(&d.root.join("a")), is_dir(&d.root.join("a/b")));
        assert_eq!(found, left, "{step:?} {nth} {errno:?}: folders left");
    }
    // Under Refuse a missing folder is NotFound, and an errno on one that is there keeps its class.
    let d = dirs();
    std::fs::create_dir(d.root.join("a")).unwrap();
    let root = Root::new(d.root.clone());
    let root = root.open().unwrap();
    let denied = failing(&[(Step::WalkOpen, 1, Errno::ACCESS)]);
    let got = root.parent(&["a"], Missing::Refuse, &denied);
    assert_eq!(got.map(|_| ()), Err(Failed(Class::Denied)));
}

#[test]
fn a_folder_a_racer_makes_first_is_used_and_one_it_removes_is_not_found() {
    let d = dirs();
    let root = Root::new(d.root.clone());
    let root = root.open().unwrap();
    // The racer makes the folder after the walk found it missing: mkdirat answers EEXIST.
    let a = d.root.join("a");
    let racer = acting(Step::WalkMkdir, move || std::fs::create_dir(&a).unwrap());
    let parent = root.parent(&["a"], Missing::Make, &racer).unwrap();
    assert!(is_at(&parent.stat, &d.root.join("a")), "the racer's folder");
    // The racer removes the folder between the mkdir and the open that follows it.
    let b = d.root.join("b");
    let seen = AtomicUsize::new(0);
    let racer = Steps::new(move |step| {
        // The third open is the one after the mkdir: the root, b missing, b made.
        if step == Step::WalkOpen && seen.fetch_add(1, Ordering::SeqCst) == 2 {
            std::fs::remove_dir(&b).unwrap();
        }
        None
    });
    let got = root.parent(&["b"], Missing::Make, &racer);
    assert_eq!(got.map(|_| ()), Err(Refused::NotFound));
}

#[test]
fn a_name_the_file_system_calls_too_long_is_refused_as_such() {
    let d = dirs();
    let root = Root::new(d.root.clone());
    let root = root.open().unwrap();
    let long = "a".repeat(300);
    for missing in [Missing::Make, Missing::Refuse] {
        let got = root.parent(&["ok", &long], missing, &Steps::default());
        assert_eq!(got.map(|_| ()), Err(Refused::NameTooLong), "{missing:?}");
    }
}

#[test]
fn a_parent_swapped_for_a_link_is_never_walked_into() {
    let d = dirs();
    let (sub, link) = (d.root.join("sub"), d.root.join("link"));
    std::fs::create_dir(&sub).unwrap();
    symlink(&d.outside, &link).unwrap();
    let root = Root::new(d.root.clone());
    let started = Instant::now();
    let (mut walked, mut refused) = (0, 0);
    while_swapping(
        || {
            exchange(&sub, &link);
        },
        || {
            for round in rounds() {
                let opened = root.open().unwrap();
                let deep = format!("d{round}");
                match opened.parent(&["sub", &deep], Missing::Make, &Steps::default()) {
                    Ok(_) => walked += 1,
                    Err(Refused::NotFound) => refused += 1,
                    Err(other) => panic!("round {round}: {other:?}"),
                }
            }
        },
    );
    println!(
        "{walked} walked, {refused} refused in {:?}",
        started.elapsed()
    );
    assert!(names(&d.outside).is_empty(), "a folder was made outside");
    assert_eq!(
        names(&sub).len(),
        walked,
        "every walk made its folder inside"
    );
}

const BYTES: &[u8] = b"placemat-board version=1\n";

#[test]
fn a_create_writes_the_bytes_with_a_mode_the_umask_narrows() {
    let d = dirs();
    let root = Root::new(d.root.clone());
    let root = root.open().unwrap();
    let parent = root
        .parent(&["a", "b"], Missing::Make, &Steps::default())
        .unwrap();
    let made = parent.create("new.board", BYTES).unwrap();
    assert!(made.confirmed, "every folder sync succeeded");
    let path = d.root.join("a/b/new.board");
    assert_eq!(std::fs::read(&path).unwrap(), BYTES);
    let meta = std::fs::symlink_metadata(&path).unwrap();
    assert!(meta.is_file());
    assert!(is_at(&made.stat, &path), "the inode kept is not the file's");
    std::fs::write(d.root.join("plain"), "x").unwrap();
    let plain = std::fs::metadata(d.root.join("plain")).unwrap();
    assert_eq!(meta.mode(), plain.mode(), "the file's mode");
}

#[test]
fn any_entry_at_the_name_is_exists_and_stays_as_it_was() {
    let d = dirs();
    std::fs::write(d.outside.join("target.board"), "outside").unwrap();
    std::fs::write(d.root.join("file.board"), "old").unwrap();
    std::fs::create_dir(d.root.join("folder.board")).unwrap();
    symlink(d.outside.join("target.board"), d.root.join("link.board")).unwrap();
    symlink(d.outside.join("ghost.board"), d.root.join("dangling.board")).unwrap();
    let root = Root::new(d.root.clone());
    let root = root.open().unwrap();
    let parent = root.parent(&[], Missing::Make, &Steps::default()).unwrap();
    let exists = NotMade {
        why: Refused::Exists,
        removal: None,
    };
    for name in ["file.board", "folder.board", "link.board", "dangling.board"] {
        assert_eq!(
            parent.create(name, BYTES).map(|_| ()),
            Err(exists),
            "{name}"
        );
    }
    assert_eq!(std::fs::read(d.root.join("file.board")).unwrap(), b"old");
    assert_eq!(
        std::fs::read(d.outside.join("target.board")).unwrap(),
        b"outside"
    );
    assert_eq!(names(&d.outside), ["target.board"], "made through a link");
    assert!(is_dir(&d.root.join("folder.board")));
}

#[test]
fn a_create_fails_by_errno_and_removes_only_its_own_file() {
    use Refused::{Failed, NameTooLong, NotFound};
    let no_file = None;
    let removed = Some(Removal::Removed);
    let rows = [
        (Step::Create, Errno::ACCESS, Failed(Class::Denied), no_file),
        (Step::Create, Errno::PERM, Failed(Class::Denied), no_file),
        (Step::Create, Errno::ROFS, Failed(Class::Denied), no_file),
        (Step::Create, Errno::NOSPC, Failed(Class::NoSpace), no_file),
        (Step::Create, Errno::DQUOT, Failed(Class::NoSpace), no_file),
        (Step::Create, Errno::IO, Failed(Class::Io), no_file),
        (Step::Create, Errno::NOENT, NotFound, no_file),
        (Step::Create, Errno::NOTDIR, NotFound, no_file),
        (Step::Create, Errno::NAMETOOLONG, NameTooLong, no_file),
        (Step::Write, Errno::NOSPC, Failed(Class::NoSpace), removed),
        (Step::Write, Errno::DQUOT, Failed(Class::NoSpace), removed),
        (Step::Write, Errno::IO, Failed(Class::Io), removed),
        (Step::SyncFile, Errno::IO, Failed(Class::Io), removed),
        (Step::SyncFile, Errno::ROFS, Failed(Class::Denied), removed),
    ];
    for (step, errno, why, removal) in rows {
        let d = dirs();
        let root = Root::new(d.root.clone());
        let root = root.open().unwrap();
        let steps = failing(&[(step, 0, errno)]);
        let parent = root.parent(&["a", "b"], Missing::Make, &steps).unwrap();
        let got = parent.create("new.board", BYTES).map(|_| ());
        assert_eq!(got, Err(NotMade { why, removal }), "{step:?} {errno:?}");
        // The file is gone and the folders the walk made stay.
        assert!(names(&d.root.join("a/b")).is_empty(), "{step:?} {errno:?}");
    }
}

#[test]
fn a_file_name_the_file_system_calls_too_long_is_refused_as_such() {
    let d = dirs();
    let root = Root::new(d.root.clone());
    let root = root.open().unwrap();
    let parent = root.parent(&[], Missing::Make, &Steps::default()).unwrap();
    let name = format!("{}.board", "a".repeat(300));
    let got = parent.create(&name, BYTES).map(|_| ());
    let want = NotMade {
        why: Refused::NameTooLong,
        removal: None,
    };
    assert_eq!(got, Err(want));
}

#[test]
fn a_folder_sync_that_fails_leaves_the_file_whole_and_unconfirmed() {
    // The parent and the two folders that gained an entry are synced, in that order.
    for nth in 0..3 {
        let d = dirs();
        let root = Root::new(d.root.clone());
        let root = root.open().unwrap();
        let synced = Arc::new(AtomicUsize::new(0));
        let steps = {
            let synced = Arc::clone(&synced);
            Steps::new(move |step| {
                let failed =
                    step == Step::SyncFolder && synced.fetch_add(1, Ordering::SeqCst) == nth;
                failed.then(|| Errno::IO.raw_os_error())
            })
        };
        let parent = root.parent(&["a", "b"], Missing::Make, &steps).unwrap();
        let made = parent.create("new.board", BYTES).unwrap();
        assert!(!made.confirmed, "sync {nth}");
        // The folders after the one that failed are still synced.
        assert_eq!(synced.load(Ordering::SeqCst), 3, "sync {nth}");
        assert_eq!(std::fs::read(d.root.join("a/b/new.board")).unwrap(), BYTES);
    }
}

#[test]
fn a_parent_removed_or_replaced_after_the_walk_is_not_found() {
    let d = dirs();
    let root = Root::new(d.root.clone());
    let root = root.open().unwrap();
    let parent = root
        .parent(&["a"], Missing::Make, &Steps::default())
        .unwrap();
    std::fs::remove_dir(d.root.join("a")).unwrap();
    std::fs::write(d.root.join("a"), "now a file").unwrap();
    let got = parent.create("new.board", BYTES).map(|_| ());
    let want = NotMade {
        why: Refused::NotFound,
        removal: None,
    };
    assert_eq!(got, Err(want));
    assert_eq!(names(&d.root), ["a"]);
}

#[test]
fn an_entry_put_at_the_name_while_the_write_is_held_is_left_alone() {
    type Racer = fn(&Path);
    let rows: [(&str, Racer); 2] = [
        ("a file renamed onto the name", |path| {
            let other = path.with_file_name("other");
            std::fs::write(&other, "the racer's").unwrap();
            std::fs::rename(&other, path).unwrap();
        }),
        ("a folder", |path| {
            std::fs::remove_file(path).unwrap();
            std::fs::create_dir(path).unwrap();
        }),
    ];
    for (what, racer) in rows {
        let d = dirs();
        let root = Root::new(d.root.clone());
        let root = root.open().unwrap();
        let path = d.root.join("new.board");
        // The racer acts once the file is made, then the write fails.
        let steps = {
            let path = path.clone();
            Steps::new(move |step| {
                (step == Step::Write).then(|| {
                    racer(&path);
                    Errno::IO.raw_os_error()
                })
            })
        };
        let parent = root.parent(&[], Missing::Make, &steps).unwrap();
        let got = parent.create("new.board", BYTES).map(|_| ());
        let want = NotMade {
            why: Refused::Failed(Class::Io),
            removal: Some(Removal::NotOurs),
        };
        assert_eq!(got, Err(want), "{what}");
        if is_dir(&path) {
            continue;
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"the racer's", "{what}");
    }
}

#[test]
fn a_removal_that_fails_is_reported_and_leaves_the_file() {
    for step in [Step::Lookup, Step::Unlink] {
        let d = dirs();
        let root = Root::new(d.root.clone());
        let root = root.open().unwrap();
        let steps = failing(&[(Step::Write, 0, Errno::NOSPC), (step, 0, Errno::ACCESS)]);
        let parent = root.parent(&[], Missing::Make, &steps).unwrap();
        let got = parent.create("new.board", BYTES).map(|_| ());
        let want = NotMade {
            why: Refused::Failed(Class::NoSpace),
            removal: Some(Removal::Failed),
        };
        assert_eq!(got, Err(want), "{step:?}");
        assert_eq!(names(&d.root), ["new.board"], "{step:?}");
    }
}

#[test]
fn a_name_swapped_for_a_link_is_never_written_through() {
    let d = dirs();
    let sub = d.root.join("sub");
    std::fs::create_dir(&sub).unwrap();
    let root = Root::new(d.root.clone());
    let current = AtomicUsize::new(0);
    let started = Instant::now();
    let (mut made, mut taken) = (Vec::new(), Vec::new());
    while_swapping(
        || {
            // A dangling link at the name about to be made: a create that followed it would
            // make the file outside.
            let name = format!("b{}.board", current.load(Ordering::SeqCst));
            let _ = symlink(d.outside.join(&name), sub.join(&name));
        },
        || {
            for round in rounds() {
                current.store(round, Ordering::SeqCst);
                let opened = root.open().unwrap();
                let parent = opened
                    .parent(&["sub"], Missing::Make, &Steps::default())
                    .unwrap();
                let name = format!("b{round}.board");
                match parent.create(&name, BYTES) {
                    Ok(_) => made.push(name),
                    Err(NotMade {
                        why: Refused::Exists,
                        removal: None,
                    }) => taken.push(name),
                    Err(other) => panic!("round {round}: {other:?}"),
                }
            }
        },
    );
    println!(
        "{} made, {} taken in {:?}",
        made.len(),
        taken.len(),
        started.elapsed()
    );
    assert!(names(&d.outside).is_empty(), "a file was made outside");
    for name in &made {
        let path = sub.join(name);
        assert!(
            std::fs::symlink_metadata(&path).unwrap().is_file(),
            "{name}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), BYTES, "{name}");
    }
    for name in &taken {
        let meta = std::fs::symlink_metadata(sub.join(name)).unwrap();
        assert!(meta.is_symlink(), "{name} answered exists without the link");
    }
}

#[test]
fn a_create_never_lands_in_a_folder_swapped_in_for_its_parent() {
    let d = dirs();
    let (sub, link) = (d.root.join("sub"), d.root.join("link"));
    std::fs::create_dir(&sub).unwrap();
    symlink(&d.outside, &link).unwrap();
    let root = Root::new(d.root.clone());
    let started = Instant::now();
    let (mut made, mut refused) = (Vec::new(), 0);
    while_swapping(
        || {
            exchange(&sub, &link);
        },
        || {
            for round in rounds() {
                let opened = root.open().unwrap();
                let name = format!("b{round}.board");
                let parent = match opened.parent(&["sub"], Missing::Make, &Steps::default()) {
                    Ok(parent) => parent,
                    Err(Refused::NotFound) => {
                        refused += 1;
                        continue;
                    }
                    Err(other) => panic!("round {round}: {other:?}"),
                };
                // The handle is on the real folder wherever its name is now.
                parent.create(&name, BYTES).unwrap();
                made.push(name);
            }
        },
    );
    println!(
        "{} made, {refused} refused in {:?}",
        made.len(),
        started.elapsed()
    );
    assert!(names(&d.outside).is_empty(), "a file was made outside");
    assert_eq!(names(&sub).len(), made.len());
    for name in &made {
        assert_eq!(std::fs::read(sub.join(name)).unwrap(), BYTES, "{name}");
    }
}

#[test]
fn a_file_removed_while_the_write_is_held_is_not_ours_to_remove() {
    let d = dirs();
    let root = Root::new(d.root.clone());
    let root = root.open().unwrap();
    let path = d.root.join("new.board");
    // The racer takes the made file away, then the write fails: the lookup finds nothing.
    let steps = Steps::new(move |step| {
        (step == Step::Write).then(|| {
            std::fs::remove_file(&path).unwrap();
            Errno::IO.raw_os_error()
        })
    });
    let parent = root.parent(&[], Missing::Make, &steps).unwrap();
    let got = parent.create("new.board", BYTES).map(|_| ());
    let want = NotMade {
        why: Refused::Failed(Class::Io),
        removal: Some(Removal::NotOurs),
    };
    assert_eq!(got, Err(want));
    assert!(names(&d.root).is_empty());
}
