//! The keeper of the current board's copy: callers hand it work and one thread does all file
//! work, in order.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use super::entry::{Entry, Hold};
use super::line::line;
use super::{Found, Origin};
use crate::board::{Board, OpenError, SaveError, save_bytes_exact, write};
use crate::crash::caught;
use crate::state::prepare;
use crate::writes::InFlight;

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
        if self.shared.state().copies > 0 {
            return false;
        }
        self.ask(&mut jobs, board, origin);
        true
    }

    /// Lets go of the copy, once its board is saved or given up: withdraws one that is being made,
    /// forgets a failure and removes what is there. The next copy is a new entry. Of an adopted
    /// entry a file that could not be read stays, for the next scan to offer.
    pub fn clear(&self) {
        self.let_go(self.jobs().as_ref());
    }

    /// Withdraws the copies asked for so far, forgets a failure, and copies `board`, which came from
    /// `origin`, over the current entry, made if there is none. Removes nothing; a failure leaves
    /// the entry as it was.
    pub fn replace(&self, board: Board, origin: Origin) {
        // One lock for both, or a copy asked for in between could land last.
        let mut jobs = self.jobs();
        self.withdraw();
        self.ask(&mut jobs, board, origin);
    }

    /// [`clear`](Self::clear), then `found` is the current entry. It stays as it is until the next
    /// copy is complete. Only an entry whose board [`Found::restore`] has given back is taken over:
    /// any other is let go of untouched and can be found again, since the next clear would remove
    /// a board nobody was given. So is one that a newer Placemat has replaced or that no longer
    /// loads; one that merely cannot be read now is kept.
    pub fn adopt(&self, found: Found) {
        let mut jobs = self.jobs();
        self.let_go(jobs.as_ref());
        // Without a thread the entry is let go of, and the next copy tells why there is none.
        let _ = self.send(&mut jobs, Job::Adopt(Box::new(found)));
    }

    /// Does everything asked for so far, then copies `last` if given, then tries the removals that
    /// failed again, which removes nothing after a failed copy, as in [`retry`](Self::retry). Waits
    /// at most `wait` and returns how copying went, [`Status::Working`] when that was not enough;
    /// the work then goes on.
    pub fn finish(&self, last: Option<(Board, Origin)>, wait: Duration) -> Status {
        let (sender, answer) = mpsc::sync_channel(1);
        {
            // Let go of before the wait, which would hold up every other caller.
            let mut jobs = self.jobs();
            if let Some((board, origin)) = last {
                self.ask(&mut jobs, board, origin);
            }
            Self::tell(jobs.as_ref(), Job::Retry);
            Self::tell(jobs.as_ref(), Job::Answer(sender));
        }
        // Not a join: a disk that hangs would hold up the quit. Without a thread the sender is
        // gone already, which ends the wait too.
        match answer.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => Status::Working,
            Ok(()) | Err(RecvTimeoutError::Disconnected) => self.status(),
        }
    }

    /// Tries again to remove the copies let go of that are still there, never the current one.
    /// Removes nothing after a wanted copy that failed, until one succeeds or
    /// [`clear`](Self::clear): what waits may be the only trace of the board that was not copied.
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

    /// Asks for a copy, also while another one runs.
    fn ask(&self, jobs: &mut Option<Sender<Job>>, board: Board, origin: Origin) {
        let turn = {
            let mut state = self.shared.state();
            state.copies += 1;
            state.turn
        };
        let work = Work {
            board,
            origin,
            turn,
            _write: InFlight::start(),
        };
        if let Err(reason) = self.send(jobs, Job::Copy(Box::new(work))) {
            self.shared.ended(turn, Err(reason));
        }
    }

    /// Withdraws the copies asked for so far, forgets a failure and has the entry removed.
    fn let_go(&self, jobs: Option<&Sender<Job>>) {
        self.withdraw();
        Self::tell(jobs, Job::Clear);
    }

    /// Withdraws the copies asked for so far and forgets a failure. For a caller that holds the
    /// jobs.
    fn withdraw(&self) {
        let mut state = self.shared.state();
        state.turn += 1;
        state.failure = None;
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
                    adopted: None,
                    waiting: Vec::new(),
                    owed: false,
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
    /// Take over an entry; always sent right after a `Clear`.
    Adopt(Box<Found>),
    /// Try the entries let go of again.
    Retry,
    /// Say that every job before this one is done.
    Answer(SyncSender<()>),
}

/// A copy to make.
struct Work {
    board: Board,
    origin: Origin,
    /// The turn it was asked for in.
    turn: u64,
    /// Counts the copy as a write until the job ends in any way, its time in the queue included.
    _write: InFlight,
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
    /// Makes the thread's next copy, adoption or removal panic.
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
    /// The only files that may be removed, when others in the entry were never read.
    only: Option<Vec<PathBuf>>,
}

/// `job` under `crash::caught`, a panic being a failure. One that ended the thread would drop its
/// locks, and another window could then be offered the only copy.
fn guarded<T>(job: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    caught(job).unwrap_or_else(|_| Err("Placemat hit an internal error".to_owned()))
}

/// The thread's own state.
struct Worker {
    folder: Option<PathBuf>,
    shared: Arc<Shared>,
    /// The entry each copy replaces, made by the first or adopted.
    current: Option<Held>,
    /// An adopted entry that no copy may be written into. It is let go of with the current one.
    adopted: Option<Held>,
    /// The entries let go of and not yet removed, oldest first. Nothing else is ever removed.
    waiting: Vec<Held>,
    /// Whether the last wanted copy failed, so that a waiting entry may be all there is of its
    /// board. No retry removes anything then.
    owed: bool,
}

impl Worker {
    /// Works until the keeper is gone.
    fn run(mut self, jobs: &Receiver<Job>) {
        for job in jobs {
            match job {
                Job::Copy(work) => {
                    let (shared, turn) = (Arc::clone(&self.shared), work.turn);
                    let result = guarded(|| self.copy(*work, || shared.wants(turn)));
                    // A withdrawn copy says nothing about the board that is shown now.
                    if shared.wants(turn) {
                        self.owed = result.is_err();
                    }
                    shared.ended(turn, result);
                }
                Job::Clear => {
                    // The board is saved or given up, so nothing is owed to it any more.
                    self.owed = false;
                    self.waiting.extend(self.adopted.take());
                    self.waiting.extend(self.current.take());
                    self.remove_waiting();
                }
                Job::Adopt(found) => self.adopt(*found),
                Job::Retry if self.owed => {}
                Job::Retry => self.remove_waiting(),
                Job::Answer(sender) => {
                    // Nobody waits any more once the time is up.
                    let _ = sender.send(());
                }
            }
        }
    }

    /// Takes over `found`, or drops it, lock and all, if its board was not given back or the file
    /// no longer holds one this build can load.
    fn adopt(&mut self, found: Found) {
        // The next clear would remove the only trace of a board nobody has seen.
        if !found.was_given_back() {
            return;
        }
        // The file may have changed since. One that merely cannot be read now stays ours: free,
        // another window could discard it.
        let judged = guarded(|| {
            #[cfg(test)]
            self.shared.fault();
            Ok(match found.load() {
                Ok(_) => Some(found.is_only_a_copy()),
                Err(OpenError::Load(_) | OpenError::TooLarge) => None,
                Err(_) => Some(false),
            })
        });
        if judged == Ok(None) {
            return;
        }
        let name = found.name().map(str::to_owned);
        let (entry, files) = found.into_parts();
        // Otherwise a copy written here could replace a file that was not read, be taken for older
        // than one by a later scan, or fail over a link. The next copy then makes its own entry.
        if judged == Ok(Some(true)) {
            let only = None;
            self.current = Some(Held { entry, name, only });
        } else {
            let only = Some(files);
            self.adopted = Some(Held { entry, name, only });
        }
    }

    /// Tries to remove every waiting entry, or what may go of it: the rest is free for the next
    /// scan to offer. One that fails keeps its lock and its place.
    fn remove_waiting(&mut self) {
        let mut stuck = None;
        self.waiting.retain(|held| {
            let removed = guarded(|| {
                #[cfg(test)]
                self.shared.fault();
                match &held.only {
                    Some(files) => held.entry.remove_only(files),
                    None => held.entry.remove(),
                }
                .map_err(|e| e.to_string())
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
        prepare(folder, "recovery").map_err(|e| e.to_string())?;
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
                only: None,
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
    use std::cell::{Cell, RefCell};
    use std::fs::{self, File, TryLockError};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    use super::{Job, Keeper, Shared, Status, Work, Worker, guarded};
    use crate::board::{Board, DiskStamp};
    use crate::crash::is_caught;
    use crate::recovery::found::ORIGINALS;
    use crate::recovery::{Found, Origin, scan};
    use crate::writes::{InFlight, started};

    const LONG: Duration = Duration::from_secs(20);

    fn worker(folder: &Path) -> Worker {
        Worker {
            folder: Some(folder.to_path_buf()),
            shared: Arc::default(),
            current: None,
            adopted: None,
            waiting: Vec::new(),
            owed: false,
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
            _write: InFlight::start(),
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

    fn until(what: &str, mut done: impl FnMut() -> bool) {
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

    /// Scans until an entry is offered. A child another test is just starting may hold its lock a
    /// moment longer.
    fn offered(folder: &Path) -> Found {
        let mut offer = None;
        until("the entry is free", || {
            offer = scan(folder).unwrap().offers.pop();
            offer.is_some()
        });
        offer.unwrap()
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

    // Here the test is the thread. A clear among the jobs would remove the entry before the new
    // board is in it.
    #[test]
    fn replace_asks_for_one_copy_and_only_that_one_is_wanted() {
        let keeper = Keeper::new(None);
        let (sender, jobs) = mpsc::channel();
        *keeper.jobs() = Some(sender);
        keeper.shared.state().failure = Some("before".to_owned());
        let Work { board, origin, .. } = work("running");
        assert!(keeper.copy(board, origin));
        let Work { board, origin, .. } = work("new");
        keeper.replace(board, origin);
        let asked: Vec<Job> = jobs.try_iter().collect();
        let [Job::Copy(running), Job::Copy(new)] = &asked[..] else {
            panic!("not two copies alone: {} jobs", asked.len())
        };
        assert_eq!(new.origin.name.as_deref(), Some("new"));
        assert!(!keeper.shared.wants(running.turn), "not withdrawn");
        assert!(keeper.shared.wants(new.turn), "withdrawn too");
        // The withdrawn copy ends last here, and is not heard any more.
        keeper.shared.ended(new.turn, Ok(()));
        keeper.shared.ended(running.turn, Err("late".to_owned()));
        assert_eq!(keeper.status(), Status::Idle);
    }

    // A clear that withdrew nothing and yet came after the copy in the queue would remove it, though
    // its board is still unsaved.
    #[test]
    fn a_clear_on_another_thread_is_queued_after_only_what_it_withdrew() {
        for round in 0..5_000 {
            let keeper = Keeper::new(None);
            let (sender, jobs) = mpsc::channel();
            *keeper.jobs() = Some(sender);
            let done = AtomicBool::new(false);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        keeper.clear();
                    }
                });
                for _ in 0..20 {
                    let Work { board, origin, .. } = work("new");
                    assert!(keeper.copy(board, origin), "refused");
                    // As the thread does once it has copied.
                    keeper.shared.state().copies = 0;
                }
                done.store(true, Ordering::Relaxed);
            });
            let mut clears = 0;
            for job in jobs.try_iter() {
                match job {
                    Job::Clear => clears += 1,
                    Job::Copy(work) => assert_eq!(work.turn, clears, "round {round}"),
                    Job::Adopt(_) | Job::Retry | Job::Answer(_) => {
                        panic!("a job nobody asked for");
                    }
                }
            }
        }
    }

    // The board shown now was not copied, and a retry queued behind the withdrawn copy would remove
    // what may be the only trace of it.
    #[test]
    fn a_withdrawn_copy_leaves_the_hold_on_removals() {
        let dir = tempfile::tempdir().unwrap();
        let mut worker = worker(dir.path());
        worker.copy(work("waits"), || true).unwrap();
        let waits = worker.current.take().unwrap();
        let copy = waits.entry.copy();
        worker.waiting.push(waits);
        {
            let mut state = worker.shared.state();
            // Only the first copy is of this turn, and it is the one that fails.
            (state.turn, state.copies, state.fault) = (1, 2, true);
        }
        let shared = Arc::clone(&worker.shared);
        let failing = Work {
            turn: 1,
            ..work("fails")
        };
        let (sender, jobs) = mpsc::channel();
        for job in [
            Job::Copy(Box::new(failing)),
            Job::Copy(Box::new(work("withdrawn"))),
            Job::Retry,
        ] {
            sender.send(job).unwrap();
        }
        drop(sender);
        worker.run(&jobs);
        assert_eq!(shared.state().copies, 0, "not every copy ended");
        assert!(shared.state().failure.is_some(), "the first did not fail");
        assert!(copy.is_file(), "the only trace of the work is gone");
    }

    #[test]
    fn a_copy_is_counted_as_a_write_from_when_it_is_asked_for() {
        let keeper = Keeper::new(None);
        let (sender, jobs) = mpsc::channel();
        *keeper.jobs() = Some(sender);
        let ask = |name| {
            let Work { board, origin, .. } = work(name);
            (board, origin)
        };
        let (board, origin) = ask("first");
        assert!(keeper.copy(board, origin), "refused");
        assert_eq!(started::alive(), 1, "copy");
        let (board, origin) = ask("second");
        keeper.replace(board, origin);
        assert_eq!(started::alive(), 2, "replace");
        keeper.finish(Some(ask("third")), Duration::ZERO);
        assert_eq!(started::alive(), 3, "finish");
        // Nothing but a copy is waited for.
        keeper.clear();
        keeper.retry();
        assert_eq!(started::alive(), 3, "other work");
        drop(jobs);
        assert_eq!(started::alive(), 0, "jobs nobody does");
    }

    #[test]
    fn a_copy_that_no_thread_takes_is_not_counted() {
        let keeper = Keeper::new(None);
        let (sender, jobs) = mpsc::channel();
        drop(jobs);
        *keeper.jobs() = Some(sender);
        let Work { board, origin, .. } = work("lost");
        assert!(keeper.copy(board, origin), "refused");
        assert!(matches!(keeper.status(), Status::Failed(_)));
        assert_eq!(started::alive(), 0);
    }

    // The save beside the rename counts by itself, so there the copy's own count makes two.
    #[test]
    fn a_copy_is_counted_until_its_file_is_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let counts = RefCell::new(Vec::new());
        let wanted = || {
            counts.borrow_mut().push(started::alive());
            true
        };
        worker(dir.path()).copy(work("first"), wanted).unwrap();
        assert_eq!(counts.take(), [1, 2]);
        assert_eq!(started::alive(), 0);
    }

    #[test]
    fn a_copy_that_fails_panics_or_is_withdrawn_is_counted_no_longer() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        for (folder, turn, fault) in [
            (dir.path().join("made"), 0, false),
            (file, 0, false),
            (dir.path().join("panics"), 0, true),
            (dir.path().join("withdrawn"), 1, false),
        ] {
            let worker = worker(&folder);
            {
                let mut state = worker.shared.state();
                (state.copies, state.turn, state.fault) = (1, turn, fault);
            }
            let shared = Arc::clone(&worker.shared);
            let (sender, jobs) = mpsc::channel();
            sender.send(Job::Copy(Box::new(work("x")))).unwrap();
            drop(sender);
            assert_eq!(started::alive(), 1, "{folder:?}");
            worker.run(&jobs);
            assert_eq!(started::alive(), 0, "{folder:?}");
            let state = shared.state();
            assert_eq!(state.copies, 0, "{folder:?}");
            assert!(!state.fault, "{folder:?}: no panic");
            let fails = folder.ends_with("file") || fault;
            assert_eq!(state.failure.is_some(), fails, "{folder:?}");
        }
    }

    #[test]
    fn a_job_is_marked_as_caught() {
        assert_eq!(guarded(|| Ok(is_caught())), Ok(true));
        assert!(!is_caught(), "after the job");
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

    #[test]
    fn a_panic_during_an_adoption_keeps_the_entry_and_its_lock() {
        let dir = tempfile::tempdir().unwrap();
        let earlier = Keeper::new(Some(dir.path().to_path_buf()));
        copied(&earlier, "adopted");
        drop(earlier);
        let offer = offered(dir.path());
        offer.restore().unwrap();

        let keeper = Keeper::new(Some(dir.path().to_path_buf()));
        keeper.shared.state().fault = true;
        keeper.adopt(offer);
        assert_eq!(keeper.finish(None, LONG), Status::Idle);
        assert!(!keeper.shared.state().fault, "no panic");
        assert_eq!(locks(dir.path()), [true]);

        assert_eq!(copied(&keeper, "next"), Status::Idle);
        let texts = texts(dir.path());
        for name in ["\"adopted\"", "\"next\""] {
            assert!(texts.iter().any(|text| text.contains(name)), "{texts:?}");
        }
        assert_eq!(locks(dir.path()), [true, true]);
    }

    // The original may be on a share that hangs, which would stop every later copy.
    #[test]
    fn an_adoption_does_not_look_at_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("mine.board");
        fs::write(&original, "mine").unwrap();
        let folder = dir.path().join("recovery");
        let mut earlier = worker(&folder);
        let stamp = DiskStamp::of(&original).unwrap().unwrap();
        let from_file = Work {
            origin: Origin::of_file(original, stamp.target().to_path_buf(), stamp),
            ..work("")
        };
        earlier.copy(from_file, || true).unwrap();
        drop(earlier);
        let offer = offered(&folder);
        offer.restore().unwrap();
        let before = ORIGINALS.get();
        assert_eq!(before, 1, "giving the board back looks once");
        let mut worker = worker(&folder);
        worker.adopt(offer);
        assert!(worker.current.is_some(), "not taken over");
        assert_eq!(ORIGINALS.get(), before);
    }

    // Here the test is the thread, so it can look while the answer is still due.
    #[test]
    fn finish_asks_in_order_and_holds_nobody_up_while_it_waits() {
        let keeper = Keeper::new(None);
        let (sender, jobs) = mpsc::channel();
        *keeper.jobs() = Some(sender);
        let Work { board, origin, .. } = work("last");
        std::thread::scope(|scope| {
            let finish = scope.spawn(|| keeper.finish(Some((board, origin)), LONG * 3));
            let next = || jobs.recv_timeout(LONG).unwrap();
            let Job::Copy(work) = next() else {
                panic!("no copy first")
            };
            assert!(matches!(next(), Job::Retry), "no retry second");
            let Job::Answer(answer) = next() else {
                panic!("no answer last")
            };
            until("the jobs are free", || keeper.jobs.try_lock().is_ok());
            assert_eq!(keeper.status(), Status::Working);
            keeper.shared.ended(work.turn, Ok(()));
            answer.send(()).unwrap();
            assert_eq!(finish.join().unwrap(), Status::Idle);
        });
    }
}
