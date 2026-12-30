//! `Keeper::adopt`, and the rule that only what was let go is ever removed.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use placemat_core::board::{load, write};
use placemat_core::recovery::{Found, Keeper, Origin, Status};

use crate::board_util::newer_board;
use crate::util::{
    NONCE, board, copied, copy_text, found, free, leave_temp, named, names, only_copy, until,
};
#[cfg(unix)]
use crate::util::{age, take_over, with_mode};

const LONG: Duration = Duration::from_secs(20);

/// Puts an entry of an earlier run in `folder` and gives the path of its copy.
fn earlier(folder: &Path) -> PathBuf {
    let copy = folder.join(format!("{NONCE}.board"));
    fs::write(
        &copy,
        copy_text(&write(&board("earlier")).unwrap(), "e.board", 1),
    )
    .unwrap();
    copy
}

/// The one entry `folder` offers, its board given back as the app does before it adopts.
fn given_back(folder: &Path) -> Found {
    let offer = found(folder, 1).remove(0);
    offer.restore().unwrap();
    offer
}

fn label_of(copy: &Path, label: &str) -> bool {
    load(&fs::read(copy).unwrap()).unwrap().board == board(label)
}

#[test]
fn an_adopted_entry_is_renewed_and_the_one_before_it_goes() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("before"), Origin::default());
    let adopted = earlier(dir.path());
    keeper.adopt(given_back(dir.path()));
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(only_copy(dir.path()), adopted, "the entry before stayed");
    assert!(
        label_of(&adopted, "earlier"),
        "changed before the next copy"
    );
    assert!(free(dir.path()).is_empty(), "adopted but not locked");
    copied(&keeper, board("later"), named("e.board"));
    assert_eq!(only_copy(dir.path()), adopted);
    assert!(label_of(&adopted, "later"), "not renewed");
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

// The app checks every offer before it shows it, and nobody has seen the board by then.
#[test]
fn a_checked_entry_nobody_was_given_is_not_adopted() {
    let dir = tempfile::tempdir().unwrap();
    let copy = earlier(dir.path());
    let offer = found(dir.path(), 1).remove(0);
    offer.check().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    keeper.adopt(offer);
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert!(label_of(&copy, "earlier"));
    fs::write(&copy, "not a board").unwrap();
    assert!(found(dir.path(), 1)[0].check().is_err());
}

#[test]
fn a_newer_entry_is_never_adopted() {
    let dir = tempfile::tempdir().unwrap();
    let text = "placemat-board version=2\n";
    let copy = dir.path().join(format!("{NONCE}.board"));
    fs::write(&copy, text).unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    keeper.adopt(found(dir.path(), 1).remove(0));
    copied(&keeper, board("one"), Origin::default());
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(fs::read_to_string(&copy).unwrap(), text);
}

#[test]
fn a_failed_removal_at_adoption_is_retried_alone() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("before"), named("b.board"));
    let old = only_copy(dir.path());
    let adopted = earlier(dir.path());
    let offer = given_back(dir.path());
    fs::remove_file(&old).unwrap();
    fs::create_dir(&old).unwrap();
    keeper.adopt(offer);
    until("the removal fails", || keeper.stuck().is_some());
    for turn in ["one", "two"] {
        keeper.retry();
        assert_eq!(copied(&keeper, board(turn), named("e.board")), Status::Idle);
        assert!(label_of(&adopted, turn), "{turn}: not renewed");
        assert_eq!(keeper.stuck().unwrap().file, old, "{turn}");
    }
    fs::remove_dir(&old).unwrap();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!((keeper.stuck(), only_copy(dir.path())), (None, adopted));
}

// Another Placemat can put a newer file in the entry's place after the scan.
#[test]
fn an_entry_found_newer_only_when_loaded_is_not_adopted() {
    let newer = newer_board(&write(&board("theirs")).unwrap());
    let odd = newer.replacen("placemat-board ", "placemat-board  ", 1);
    let text = copy_text(&odd, "n", 1);
    // It is there from the start, or takes the place of a copy whose board was given back.
    for replaced in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let copy = earlier(dir.path());
        let offer = if replaced {
            let offer = given_back(dir.path());
            fs::write(&copy, &text).unwrap();
            offer
        } else {
            fs::write(&copy, &text).unwrap();
            found(dir.path(), 1).remove(0)
        };
        assert_eq!(offer.is_newer(), !replaced, "what the scan saw");
        let keeper = Keeper::new(Some(dir.path().to_path_buf()));
        keeper.adopt(offer);
        copied(&keeper, board("one"), Origin::default());
        keeper.clear();
        assert_eq!(keeper.finish(None, LONG), Status::Idle);
        let after = fs::read_to_string(&copy).ok();
        assert_eq!(after.as_ref(), Some(&text), "replaced {replaced}");
    }
}

// Nobody has seen its board, so a clear would remove work without a word.
#[test]
fn an_entry_that_loads_but_was_never_given_back_is_only_let_go() {
    let dir = tempfile::tempdir().unwrap();
    let copy = earlier(dir.path());
    let before = fs::read_to_string(&copy).unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    keeper.adopt(found(dir.path(), 1).remove(0));
    copied(&keeper, board("one"), Origin::default());
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(fs::read_to_string(&copy).ok(), Some(before));
    assert_eq!(given_back(dir.path()).name(), Some("e.board"));
}

// Its board was never given back, so nothing the keeper does may touch it.
#[test]
fn an_entry_whose_board_cannot_be_given_back_is_only_let_go() {
    let dir = tempfile::tempdir().unwrap();
    let cut = write(&board("cut")).unwrap();
    let temp = leave_temp(dir.path(), NONCE, &cut);
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    keeper.adopt(found(dir.path(), 1).remove(0));
    copied(&keeper, board("one"), Origin::default());
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(fs::read_to_string(&temp).unwrap(), cut);
    assert_eq!(found(dir.path(), 1)[0].file(), temp, "still locked");
}

// The caller has the board by then. Free, its only copy could be discarded in another window.
#[test]
fn an_entry_that_cannot_be_read_at_its_adoption_stays_locked() {
    let dir = tempfile::tempdir().unwrap();
    let copy = earlier(dir.path());
    let offer = given_back(dir.path());
    fs::remove_file(&copy).unwrap();
    fs::create_dir(&copy).unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    keeper.adopt(offer);
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert!(free(dir.path()).is_empty(), "a free entry");
    assert_eq!(
        copied(&keeper, board("one"), Origin::default()),
        Status::Idle
    );
    assert!(copy.is_dir(), "replaced");
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(keeper.stuck().unwrap().file, copy);
}

// Nobody has its board, so letting go of the entry must not take the work along.
#[cfg(unix)]
#[test]
fn an_entry_never_given_back_that_cannot_be_read_at_its_adoption_is_only_let_go() {
    // Only the loader knows this header, and it refuses the rest.
    let newer = "placemat-board  version=2\nhologram {{\n";
    for beside in [Some(newer), Some("cut"), None] {
        let dir = tempfile::tempdir().unwrap();
        let copy = earlier(dir.path());
        let mut files = vec![copy.clone()];
        files.extend(beside.map(|text| leave_temp(dir.path(), NONCE, text)));
        let read = || files.iter().map(|file| fs::read_to_string(file).ok());
        let before: Vec<_> = read().collect();
        let keeper = Keeper::new(Some(dir.path().to_path_buf()));
        with_mode(&copy, 0o000, || {
            let offer = found(dir.path(), 1).remove(0);
            assert_eq!(offer.file(), copy);
            assert_eq!(offer.is_newer(), beside == Some(newer));
            assert!(offer.restore().is_err(), "(root defeats this test)");
            keeper.adopt(offer);
            assert_eq!(keeper.finish(None, LONG), Status::Idle);
        });
        copied(&keeper, board("one"), Origin::default());
        keeper.clear();
        assert_eq!(keeper.finish(None, LONG), Status::Idle);
        assert_eq!(read().collect::<Vec<_>>(), before, "beside {beside:?}");
        assert_eq!(keeper.stuck(), None);
        assert_eq!(found(dir.path(), 1)[0].name(), Some("e.board"));
    }
}

// Written into such an entry, the next copy would replace the unread file, or have a later scan
// remove it as out of date.
#[cfg(unix)]
#[test]
fn the_first_copy_after_an_adoption_leaves_a_file_that_was_not_read() {
    for copy_is_unread in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let copy = earlier(dir.path());
        age(&copy, LONG);
        let text = copy_text(&write(&board("temp")).unwrap(), "t.board", 2);
        let temp = leave_temp(dir.path(), NONCE, &text);
        let before = [&copy, &temp].map(|file| fs::read_to_string(file).unwrap());
        let (unread, read) = if copy_is_unread {
            (&copy, &temp)
        } else {
            (&temp, &copy)
        };
        let offer = with_mode(unread, 0o000, || found(dir.path(), 1).remove(0));
        assert_eq!(offer.file(), read, "(running as root defeats this test)");
        offer.restore().unwrap();

        let keeper = Keeper::new(Some(dir.path().to_path_buf()));
        keeper.adopt(offer);
        for label in ["one", "two"] {
            copied(&keeper, board(label), Origin::default());
            keeper.retry();
            assert_eq!(keeper.finish(None, LONG), Status::Idle);
            let after = [&copy, &temp].map(|file| fs::read_to_string(file).unwrap());
            assert_eq!(after, before, "{label}, copy unread {copy_is_unread}");
            assert!(holding(dir.path(), label).is_some(), "{label}: no copy");
            assert_eq!(names(dir.path()).len(), 5, "{:?}", names(dir.path()));
            assert!(free(dir.path()).is_empty(), "a free entry");
        }
        keeper.clear();
        assert_eq!(keeper.finish(None, LONG), Status::Idle);
        assert!(!read.exists(), "the file given back stayed");
        let all = found(dir.path(), 1);
        assert_eq!(all[0].file(), copy, "the file not read is not offered");
        let text = &before[usize::from(!copy_is_unread)];
        assert_eq!(&fs::read_to_string(&copy).unwrap(), text);
        assert_eq!(names(dir.path()).len(), 2, "{:?}", names(dir.path()));
    }
}

/// Puts an entry in `folder` with a copy that is offered and a temp file no scan could read.
/// Gives both paths and the offer, its board given back.
#[cfg(unix)]
fn half_read(folder: &Path) -> (PathBuf, PathBuf, Found) {
    let copy = earlier(folder);
    let text = copy_text(&write(&board("unread")).unwrap(), "u.board", 2);
    let temp = leave_temp(folder, NONCE, &text);
    let offer = with_mode(&temp, 0o000, || found(folder, 1).remove(0));
    assert_eq!(offer.file(), copy, "(running as root defeats this test)");
    offer.restore().unwrap();
    (copy, temp, offer)
}

#[cfg(unix)]
#[test]
fn replace_makes_an_entry_beside_an_adopted_one_until_the_next_clear() {
    let dir = tempfile::tempdir().unwrap();
    let (copy, temp, offer) = half_read(dir.path());
    let before = [&copy, &temp].map(|file| fs::read_to_string(file).unwrap());
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    keeper.adopt(offer);
    let mut own = None;
    for label in ["one", "two"] {
        keeper.replace(board(label), Origin::default());
        assert_eq!(keeper.finish(None, LONG), Status::Idle);
        let after = [&copy, &temp].map(|file| fs::read_to_string(file).unwrap());
        assert_eq!(after, before, "{label}");
        let made = holding(dir.path(), label).expect("no copy");
        assert_ne!(made, copy, "{label}");
        assert_eq!(*own.get_or_insert(made.clone()), made, "a third entry");
        assert!(free(dir.path()).is_empty(), "a free entry");
    }
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert!(!own.unwrap().exists(), "the new entry stayed");
    // The file given back went, and the one nobody could read is offered in its place.
    assert_eq!(found(dir.path(), 1)[0].name(), Some("u.board"));
    assert_eq!(fs::read_to_string(&copy).unwrap(), before[1]);
}

#[cfg(unix)]
#[test]
fn a_failed_removal_of_an_adopted_entry_ends_later_without_its_unread_file() {
    let dir = tempfile::tempdir().unwrap();
    let (copy, temp, offer) = half_read(dir.path());
    let text = fs::read_to_string(&temp).unwrap();
    let next = dir.path().join("fedcba9876543210.board");
    fs::write(&next, copy_text(&write(&board("next")).unwrap(), "n", 1)).unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    keeper.adopt(offer);
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    fs::remove_file(&copy).unwrap();
    fs::create_dir(&copy).unwrap();
    // Another adoption lets go of the first entry.
    keeper.adopt(given_back(dir.path()));
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(keeper.stuck().unwrap().file, copy);
    assert!(free(dir.path()).is_empty(), "a free entry");
    assert_eq!(fs::read_to_string(&temp).unwrap(), text);

    fs::remove_dir(&copy).unwrap();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!(keeper.stuck(), None);
    assert!(label_of(&next, "next"), "the current entry changed");
    let all = found(dir.path(), 1);
    assert_eq!(all[0].name(), Some("u.board"));
    assert_eq!(fs::read_to_string(&copy).unwrap(), text);
}

#[cfg(unix)]
#[test]
fn clear_leaves_an_adopted_entry_another_window_took() {
    let dir = tempfile::tempdir().unwrap();
    let (copy, temp, offer) = half_read(dir.path());
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    keeper.adopt(offer);
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert!(free(dir.path()).is_empty(), "not taken over");
    let _theirs = take_over(&copy);
    let before = names(dir.path());
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert_eq!((names(dir.path()), keeper.stuck()), (before, None));
    assert!(copy.exists() && temp.exists());
}

// The scan could read every file but settle nothing, so all of them are still there.
#[cfg(unix)]
#[test]
fn an_adopted_entry_whose_files_were_all_read_goes_whole() {
    let dir = tempfile::tempdir().unwrap();
    let copy = earlier(dir.path());
    age(&copy, LONG);
    fs::write(copy.with_extension("lock"), "").unwrap();
    leave_temp(dir.path(), NONCE, "cut");
    let text = copy_text(&write(&board("temp")).unwrap(), "t.board", 2);
    let temp = leave_temp(dir.path(), NONCE, &text);
    let offer = with_mode(dir.path(), 0o500, || found(dir.path(), 1).remove(0));
    assert_eq!(offer.file(), temp, "(running as root defeats this test)");
    offer.restore().unwrap();
    assert_eq!(names(dir.path()).len(), 4, "settled");
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    keeper.adopt(offer);
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

// No copy is written over a link, so each one after the adoption would fail.
#[cfg(unix)]
#[test]
fn the_first_copy_after_adopting_a_link_makes_a_new_entry() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("r");
    fs::create_dir(&folder).unwrap();
    let link = earlier(&folder);
    let mine = dir.path().join("mine");
    fs::rename(&link, &mine).unwrap();
    std::os::unix::fs::symlink(&mine, &link).unwrap();
    let before = fs::read_to_string(&mine).unwrap();
    let keeper = Keeper::new(Some(folder.clone()));
    keeper.adopt(given_back(&folder));
    for label in ["one", "two"] {
        let status = copied(&keeper, board(label), Origin::default());
        assert_eq!(status, Status::Idle, "{label}");
        assert!(holding(&folder, label).is_some(), "{label}: no copy");
        assert_eq!(names(&folder).len(), 4, "{:?}", names(&folder));
        assert_eq!(fs::read_link(&link).unwrap(), mine, "{label}");
        assert_eq!(fs::read_to_string(&mine).unwrap(), before, "{label}");
    }
    keeper.clear();
    assert_eq!(keeper.finish(None, LONG), Status::Idle);
    assert!(names(&folder).is_empty(), "{:?}", names(&folder));
    assert_eq!(fs::read_to_string(&mine).unwrap(), before);
}

/// Scans until the entry whose copy is `copy` is offered.
fn offered(folder: &Path, copy: &Path) -> Found {
    let mut offer = None;
    until("the entry is offered", || {
        let all = free(folder);
        offer = all.into_iter().find(|found| found.file() == copy);
        offer.is_some()
    });
    offer.unwrap()
}

// Random runs of everything the app can ask for. While a board is unsaved its copy exists,
// holds the last board copied, and belongs to nobody else. A file no scan could read is never lost.
#[test]
fn no_order_of_calls_removes_the_current_copy() {
    for seed in 0..40 {
        let mut rng = fastrand::Rng::with_seed(seed);
        let dir = tempfile::tempdir().unwrap();
        let keeper = Keeper::new(Some(dir.path().to_path_buf()));
        let mut unsaved: Option<String> = None;
        let mut blocked = Vec::new();
        // Only Unix has a mode that keeps a file from being read.
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut unread: Vec<PathBuf> = Vec::new();
        for step in 0..30 {
            let what = rng.u8(..if cfg!(unix) { 7 } else { 6 });
            match what {
                0 | 1 => {
                    let label = format!("{seed}.{step}");
                    assert_eq!(copied(&keeper, board(&label), named(&label)), Status::Idle);
                    unsaved = Some(label);
                }
                2 => keeper.retry(),
                3 => {
                    // Now and then the removal fails and waits.
                    if let Some(label) = unsaved.take().filter(|_| rng.bool()) {
                        let copy = holding(dir.path(), &label).unwrap();
                        fs::remove_file(&copy).unwrap();
                        fs::create_dir(&copy).unwrap();
                        blocked.push(copy);
                    }
                    keeper.clear();
                }
                4 => {
                    // The one before stays, so nothing changes.
                    let newer = newer_board(&write(&board("newer")).unwrap());
                    let unwritable = load(newer.as_bytes()).unwrap().board;
                    let status = copied(&keeper, unwritable, Origin::default());
                    assert!(matches!(status, Status::Failed(_)), "{status:?}");
                }
                _ => {
                    let label = format!("{seed}.{step}");
                    let text = copy_text(&write(&board(&label)).unwrap(), &label, 1);
                    let nonce = format!("{:016x}", rng.u64(..));
                    let copy = dir.path().join(format!("{nonce}.board"));
                    leave_temp(dir.path(), &nonce, &text);
                    #[cfg(unix)]
                    if what == 6 {
                        let temp = leave_temp(dir.path(), &nonce, "unread");
                        set_mode(&temp, 0o000);
                        unread.push(temp);
                    }
                    let offer = offered(dir.path(), &copy);
                    offer.restore().unwrap();
                    keeper.adopt(offer);
                    unsaved = Some(label);
                }
            }
            if rng.bool() {
                keeper.finish(None, LONG);
            }
            if let Some(label) = &unsaved {
                let copy = holding(dir.path(), label);
                assert!(copy.is_some(), "seed {seed} step {step} ({what}): no copy");
            }
            // An entry let go of offers what no scan could read, and nothing else.
            for free in free(dir.path()) {
                let file = free.file();
                assert!(
                    unread.iter().any(|temp| temp == file),
                    "seed {seed} step {step} ({what}): a free entry"
                );
            }
            for temp in &unread {
                assert!(temp.exists(), "seed {seed} step {step} ({what}): lost");
            }
        }
        keeper.clear();
        for copy in blocked {
            fs::remove_dir(copy).unwrap();
        }
        keeper.finish(None, LONG);
        let left = names(dir.path());
        assert_eq!(left.len(), unread.len() * 2, "seed {seed}: {left:?}");
        #[cfg(unix)]
        for temp in unread {
            set_mode(&temp, 0o600);
            assert_eq!(fs::read_to_string(&temp).unwrap(), "unread");
        }
    }
}

// The same calls without a wait between them, so that a clear, an adoption or a replacement often
// meets a copy that is still being made. Whatever was asked for last is what is left.
#[test]
fn calls_made_during_a_copy_leave_what_was_asked_for_last() {
    let mut met = 0;
    for seed in 0..60 {
        let mut rng = fastrand::Rng::with_seed(seed);
        let dir = tempfile::tempdir().unwrap();
        let keeper = Keeper::new(Some(dir.path().to_path_buf()));
        let mut unsaved: Option<String> = None;
        for round in 0..10 {
            for step in 0..4 {
                let label = format!("{seed}.{round}.{step}");
                let running = keeper.status() == Status::Working;
                let what = rng.u8(..6);
                match what {
                    // Refused while another copy runs, and then nothing changes.
                    0 | 1 => {
                        if keeper.copy(board(&label), named(&label)) {
                            unsaved = Some(label);
                        }
                    }
                    2 => {
                        keeper.replace(board(&label), named(&label));
                        unsaved = Some(label);
                    }
                    3 => {
                        keeper.clear();
                        unsaved = None;
                    }
                    4 => {
                        let nonce = format!("{:016x}", rng.u64(..));
                        let copy = dir.path().join(format!("{nonce}.board"));
                        let text = copy_text(&write(&board(&label)).unwrap(), &label, 1);
                        fs::write(&copy, text).unwrap();
                        let offer = offered(dir.path(), &copy);
                        offer.restore().unwrap();
                        keeper.adopt(offer);
                        unsaved = Some(label);
                    }
                    _ => keeper.retry(),
                }
                met += usize::from(running && matches!(what, 2..=4));
            }
            assert_eq!(keeper.finish(None, LONG), Status::Idle);
            let left = names(dir.path());
            let at = format!("seed {seed} round {round}: {left:?}");
            assert_eq!(left.len(), if unsaved.is_some() { 2 } else { 0 }, "{at}");
            if let Some(label) = &unsaved {
                assert!(holding(dir.path(), label).is_some(), "{at}: not {label}");
            }
            assert!(free(dir.path()).is_empty(), "{at}: a free entry");
        }
    }
    assert!(met > 0, "no call met a running copy");
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// The copy in `folder` that holds the board labelled `label`. One let go may vanish meanwhile.
fn holding(folder: &Path, label: &str) -> Option<PathBuf> {
    let holds = |copy: &PathBuf| {
        let text = fs::read(copy).ok();
        text.is_some_and(|t| load(&t).unwrap().board == board(label))
    };
    names(folder)
        .into_iter()
        .filter(|n| n.ends_with(".board") && !n.starts_with('.'))
        .map(|n| folder.join(n))
        .find(holds)
}
