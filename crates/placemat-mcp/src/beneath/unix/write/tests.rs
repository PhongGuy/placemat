//! The walk and the create against a real file system: what each makes, what each refuses, an
//! errno injected at every step, and a second thread swapping links in while they run.

use std::os::unix::fs::{MetadataExt as _, symlink};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rustix::fs::{CWD, RenameFlags, Stat, fstat, lstat, renameat_with};
use rustix::io::Errno;

use super::super::Root;
use super::{Class, Missing, Refused, Step, Steps, same};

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
