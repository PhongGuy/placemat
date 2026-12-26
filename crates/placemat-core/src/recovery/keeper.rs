//! The keeper of the current board's copy: callers hand it work and one thread does all file
//! work, in order.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use super::Origin;
use super::entry::{Entry, Hold, prepare};
use super::line::line;
use crate::board::{Board, SaveError, save_bytes_exact, write};

/// How copying goes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Status {
    /// Nothing runs, and the last copy, if any, was made.
    Idle,
    /// A copy is being made.
    Working,
    /// The last copy was not made, for this reason; the one before it is still there.
    Failed(String),
}

/// A copy that was let go of and could not be removed. It stays locked while the keeper lives.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Stuck {
    /// The name to show for its board.
    pub name: Option<String>,
    /// Why it could not be removed.
    pub reason: String,
    /// The copy's path, which tells two boards of one name apart.
    pub file: PathBuf,
}

/// Keeps a private copy of one unsaved board, replaced by each [`copy`](Self::copy) until
/// [`clear`](Self::clear) lets go of it. All file work happens on its own thread, which ends when
/// the keeper is dropped.
#[derive(Debug)]
pub struct Keeper {
    folder: Option<PathBuf>,
    shared: Arc<Shared>,
    /// The way to the thread, once the first copy has started it.
    jobs: Mutex<Option<Sender<Job>>>,
}

impl Keeper {
    /// A keeper of copies in `folder`, without which every copy fails. Touches no file and
    /// starts no thread.
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            shared: Arc::default(),
            jobs: Mutex::default(),
        }
    }

    /// Starts copying `board`, which came from `origin`, over the copy before it. `false`, and
    /// nothing done, while another copy runs. [`status`](Self::status) tells how it ended.
    pub fn copy(&self, board: Board, origin: Origin) -> bool {
        // Held to the end, or a clear on another thread could withdraw nothing and yet be queued
        // behind this copy, and remove it.
        let mut jobs = self.jobs();
        let turn = {
            let mut state = self.shared.state();
            if state.copies > 0 {
                return false;
            }
            state.copies += 1;
            state.turn
        };
        let work = Work {
            board,
            origin,
            turn,
        };
        if let Err(reason) = self.send(&mut jobs, Job::Copy(Box::new(work))) {
            self.shared.ended(turn, Err(reason));
        }
        true
    }

    /// Lets go of the copy, once its board is saved or given up: withdraws one that is being made,
    /// forgets a failure and removes what is there. The next copy is a new entry.
    pub fn clear(&self) {
        let jobs = self.jobs();
        {
            let mut state = self.shared.state();
            state.turn += 1;
            state.failure = None;
        }
        Self::tell(jobs.as_ref(), Job::Clear);
    }

    /// Tries again to remove the copies let go of that are still there, never the current one.
    pub fn retry(&self) {
        Self::tell(self.jobs().as_ref(), Job::Retry);
    }

    /// The copy that has waited longest of those whose removal failed.
    pub fn stuck(&self) -> Option<Stuck> {
        self.shared.state().stuck.clone()
    }

    /// How copying goes. A failure stays until a later copy succeeds or [`clear`](Self::clear).
    pub fn status(&self) -> Status {
        let state = self.shared.state();
        match &state.failure {
            _ if state.copies > 0 => Status::Working,
            Some(reason) => Status::Failed(reason.clone()),
            None => Status::Idle,
        }
    }

    fn jobs(&self) -> MutexGuard<'_, Option<Sender<Job>>> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hands `job` to the thread if there is one: without it no copy was ever made.
    fn tell(jobs: Option<&Sender<Job>>, job: Job) {
        if let Some(sender) = jobs {
            // A stopped thread has let go of every lock, so the next scan finds what is left.
            let _ = sender.send(job);
        }
    }

    /// Hands `job` to the thread, starting it first if there is none.
    fn send(&self, jobs: &mut Option<Sender<Job>>, job: Job) -> Result<(), String> {
        let sender = match jobs {
            Some(sender) => sender,
            None => {
                let (sender, receiver) = mpsc::channel();
                let worker = Worker {
                    folder: self.folder.clone(),
                    shared: Arc::clone(&self.shared),
                    current: None,
                    waiting: Vec::new(),
                };
                std::thread::Builder::new()
                    .name("recovery".to_owned())
                    .spawn(move || worker.run(&receiver))
                    .map_err(|e| format!("cannot start the recovery thread: {e}"))?;
                jobs.insert(sender)
            }
        };
        sender
            .send(job)
            .map_err(|_| "the recovery thread has stopped".to_owned())
    }
}

/// What the thread is asked to do.
enum Job {
    Copy(Box<Work>),
    /// Let go of the current entry and remove it.
    Clear,
    /// Try the entries let go of again.
    Retry,
}

/// A copy to make.
struct Work {
    board: Board,
    origin: Origin,
    /// The turn it was asked for in.
    turn: u64,
}

/// What the keeper and its thread both see. Never locked during file work.
#[derive(Debug, Default)]
struct Shared(Mutex<State>);

#[derive(Debug, Default)]
struct State {
    /// Goes up when the copies asked for so far are no longer wanted.
    turn: u64,
    /// Copies asked for that have not ended.
    copies: usize,
    /// Why the last copy that ended was not made.
    failure: Option<String>,
    /// The longest waiting entry that could not be removed.
    stuck: Option<Stuck>,
    /// Makes the thread's next copy or removal panic.
    #[cfg(test)]
    fault: bool,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a copy asked for in `turn` is still wanted.
    fn wants(&self, turn: u64) -> bool {
        self.state().turn == turn
    }

    /// Records how a copy asked for in `turn` ended. A failure nobody waits for is not kept.
    fn ended(&self, turn: u64, result: Result<(), String>) {
        let mut state = self.state();
        state.copies -= 1;
        if state.turn == turn {
            state.failure = result.err();
        }
    }
}

/// An entry and the name to show for its board.
struct Held {
    entry: Entry,
    name: Option<String>,
}

/// `job` under `catch_unwind`, a panic being a failure. One that ended the thread would drop its
/// locks, and another window could then be offered the only copy.
fn guarded(job: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(job))
        .unwrap_or_else(|_| Err("Placemat hit an internal error".to_owned()))
}

/// The thread's own state.
struct Worker {
    folder: Option<PathBuf>,
    shared: Arc<Shared>,
    /// The entry each copy replaces, made by the first.
    current: Option<Held>,
    /// The entries let go of and not yet removed, oldest first. Nothing else is ever removed.
    waiting: Vec<Held>,
}

impl Worker {
    /// Works until the keeper is gone.
    fn run(mut self, jobs: &Receiver<Job>) {
        for job in jobs {
            match job {
                Job::Copy(work) => {
                    let (shared, turn) = (Arc::clone(&self.shared), work.turn);
                    let result = guarded(|| self.copy(*work, || shared.wants(turn)));
                    shared.ended(turn, result);
                }
                Job::Clear => {
                    self.waiting.extend(self.current.take());
                    self.remove_waiting();
                }
                Job::Retry => self.remove_waiting(),
            }
        }
    }

    /// Tries to remove every waiting entry. One that fails keeps its lock and its place.
    fn remove_waiting(&mut self) {
        let mut stuck = None;
        self.waiting.retain(|held| {
            let removed = guarded(|| {
                #[cfg(test)]
                self.shared.fault();
                held.entry.remove().map_err(|e| e.to_string())
            });
            let Err(reason) = removed else {
                return false;
            };
            stuck.get_or_insert_with(|| Stuck {
                name: held.name.clone(),
                reason,
                file: held.entry.copy(),
            });
            true
        });
        self.shared.state().stuck = stuck;
    }

    /// Writes the copy into the current entry, made if there is none. `wanted` is asked before
    /// any work and again just before the old copy is replaced; `false` leaves that one there
    /// and is no failure. An entry whose lock file is no longer ours is left as it is for a new
    /// one, or fails the copy when that shows only at the end.
    fn copy(&mut self, work: Work, wanted: impl Fn() -> bool) -> Result<(), String> {
        if !wanted() {
            return Ok(());
        }
        let folder = self
            .folder
            .as_deref()
            .ok_or("this system names no folder for them")?;
        prepare(folder).map_err(|e| e.to_string())?;
        let mut text = write(&work.board).map_err(|e| e.to_string())?;
        text.push_str(&line(&work.origin, SystemTime::now()));
        // Without its lock file the entry would be offered in another window, and beside another
        // one it is that window's: either way it is not written to again.
        if let Some(held) = &self.current
            && held.entry.hold().map_err(|e| e.to_string())? != Hold::Ours
        {
            self.current = None;
        }
        let held = match &mut self.current {
            Some(held) => held,
            none => none.insert(Held {
                entry: Entry::create(folder).map_err(|e| e.to_string())?,
                name: work.origin.name.clone(),
            }),
        };
        #[cfg(test)]
        self.shared.fault();
        // Asked again beside the rename, and kept to tell a lost entry from a withdrawn copy.
        let mut lost = None;
        let ready = || {
            wanted() && {
                let hold = held.entry.hold();
                let ours = matches!(hold, Ok(Hold::Ours));
                lost = (!ours).then_some(hold);
                ours
            }
        };
        match save_bytes_exact(&held.entry.copy(), text.as_bytes(), ready) {
            Ok(_) => {
                held.name = work.origin.name;
                Ok(())
            }
            Err(SaveError::Withdrawn) => match lost {
                None => Ok(()),
                Some(Ok(_)) => Err("the copy's lock file was deleted or replaced".to_owned()),
                Some(Err(e)) => Err(e.to_string()),
            },
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs::{self, File, TryLockError};
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::{Keeper, Shared, Status, Work, Worker};
    use crate::board::Board;
    use crate::recovery::Origin;

    fn worker(folder: &Path) -> Worker {
        Worker {
            folder: Some(folder.to_path_buf()),
            shared: Arc::default(),
            current: None,
            waiting: Vec::new(),
        }
    }

    fn work(name: &str) -> Work {
        Work {
            board: Board::new(),
            origin: Origin {
                name: Some(name.to_owned()),
                ..Origin::default()
            },
            turn: 0,
        }
    }

    /// The text of every file in `folder`, lock files as empty text.
    fn texts(folder: &Path) -> Vec<String> {
        fs::read_dir(folder)
            .unwrap()
            .map(|e| fs::read_to_string(e.unwrap().path()).unwrap_or_default())
            .filter(|text| !text.is_empty())
            .collect()
    }

    impl Shared {
        /// Panics if a test asked for it, once.
        pub(super) fn fault(&self) {
            let planted = std::mem::take(&mut self.state().fault);
            assert!(!planted, "a planted fault");
        }
    }

    fn until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < deadline, "never happened: {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Copies a board called `name` and waits for the result.
    fn copied(keeper: &Keeper, name: &str) -> Status {
        let Work { board, origin, .. } = work(name);
        assert!(keeper.copy(board, origin), "another copy was running");
        until("the copy ends", || keeper.status() != Status::Working);
        keeper.status()
    }

    /// Whether each lock file in `folder` is held.
    fn locks(folder: &Path) -> Vec<bool> {
        fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|path| path.extension().is_some_and(|e| e == "lock"))
            .map(|path| File::open(path).unwrap().try_lock())
            .map(|tried| matches!(tried, Err(TryLockError::WouldBlock)))
            .collect()
    }

    #[test]
    fn a_copy_withdrawn_while_it_is_written_leaves_the_one_before() {
        let dir = tempfile::tempdir().unwrap();
        let mut worker = worker(dir.path());
        worker.copy(work("first"), || true).unwrap();
        // Wanted when the thread takes it up, withdrawn by the time it is written.
        let asked = Cell::new(0);
        let wanted = || asked.replace(asked.get() + 1) == 0;
        worker.copy(work("second"), wanted).unwrap();
        assert_eq!(asked.get(), 2, "asked before and after the write");
        let texts = texts(dir.path());
        assert!(
            texts.len() == 1 && texts[0].contains("\"first\""),
            "{texts:?}"
        );
    }

    #[test]
    fn a_copy_withdrawn_before_it_starts_makes_no_entry() {
        let dir = tempfile::tempdir().unwrap();
        worker(dir.path()).copy(work("first"), || false).unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_copy_whose_entry_is_taken_while_it_is_written_fails_and_leaves_the_one_before() {
        let dir = tempfile::tempdir().unwrap();
        let mut worker = worker(dir.path());
        worker.copy(work("first"), || true).unwrap();
        let lock = worker.current.as_ref().unwrap().entry.lock_file();
        let before = texts(dir.path());
        let (asked, theirs) = (Cell::new(0), Cell::new(None));
        let wanted = || {
            if asked.replace(asked.get() + 1) == 1 {
                // Another window takes the entry; the wait gives its lock file another time.
                std::thread::sleep(Duration::from_millis(50));
                fs::remove_file(&lock).unwrap();
                let file = File::create_new(&lock).unwrap();
                file.try_lock().unwrap();
                theirs.set(Some(file));
            }
            true
        };
        let result = worker.copy(work("second"), wanted);
        assert!(theirs.take().is_some(), "never taken");
        assert!(result.is_err(), "said to be made");
        assert_eq!(texts(dir.path()), before);
    }

    #[test]
    fn a_failure_from_before_a_clear_is_not_kept() {
        let keeper = Keeper::new(None);
        let turn = {
            let mut state = keeper.shared.state();
            state.copies = 1;
            state.turn
        };
        keeper.clear();
        keeper.shared.ended(turn, Err("late".to_owned()));
        assert_eq!(keeper.status(), Status::Idle);
    }

    #[test]
    fn clear_withdraws_what_was_asked_for_before_it() {
        let keeper = Keeper::new(None);
        let turn = keeper.shared.state().turn;
        assert!(keeper.shared.wants(turn), "withdrawn too early");
        keeper.clear();
        assert!(!keeper.shared.wants(turn), "still wanted");
    }

    // Without its lock the only copy would be offered, and could be discarded, in another window.
    #[test]
    fn a_panic_during_a_copy_is_a_failure_and_the_one_before_stays_locked() {
        let dir = tempfile::tempdir().unwrap();
        let keeper = Keeper::new(Some(dir.path().to_path_buf()));
        assert_eq!(copied(&keeper, "first"), Status::Idle);
        let before = texts(dir.path());
        keeper.shared.state().fault = true;
        let status = copied(&keeper, "second");
        assert!(matches!(status, Status::Failed(_)), "{status:?}");
        assert_eq!(locks(dir.path()), [true]);
        assert_eq!(texts(dir.path()), before);

        assert_eq!(copied(&keeper, "third"), Status::Idle);
        let texts = texts(dir.path());
        assert!(
            texts.len() == 1 && texts[0].contains("\"third\""),
            "not the same entry: {texts:?}"
        );
    }

    #[test]
    fn a_panic_during_a_removal_leaves_that_entry_stuck_and_locked() {
        let dir = tempfile::tempdir().unwrap();
        let keeper = Keeper::new(Some(dir.path().to_path_buf()));
        copied(&keeper, "old");
        keeper.shared.state().fault = true;
        keeper.clear();
        until("the removal fails", || keeper.stuck().is_some());
        let stuck = keeper.stuck().unwrap();
        assert_eq!(stuck.name.as_deref(), Some("old"));
        assert!(stuck.file.is_file(), "the copy is gone");
        assert_eq!(locks(dir.path()), [true]);

        assert_eq!(copied(&keeper, "new"), Status::Idle);
        keeper.retry();
        until("the old entry goes", || keeper.stuck().is_none());
        let texts = texts(dir.path());
        assert!(
            texts.len() == 1 && texts[0].contains("\"new\""),
            "{texts:?}"
        );
        assert_eq!(locks(dir.path()), [true]);
    }
}
