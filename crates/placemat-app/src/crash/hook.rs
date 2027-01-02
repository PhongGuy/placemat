//! Has a report written at every panic that may be a crash, and holds the panicking thread until
//! the writes under way are done. The hook cannot tell a crash, and often nothing runs after it.

use std::cell::Cell;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Mutex, OnceLock, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use placemat_core::crash::{Kept, Place, TAKEN_BACK, Thread, is_caught, is_on, write};
use placemat_core::writes::in_flight;

use super::notes::{Mine, Note, Notes, Pace};

/// How long a thread waits for the helper.
const ANSWER: Duration = Duration::from_millis(250);
/// How long a panic waits for the writes under way.
const WAIT: Duration = Duration::from_millis(1800);
const POLL: Duration = Duration::from_millis(5);
/// How long after a failed removal the next try comes, and how many more there are.
const AGAIN: Duration = Duration::from_secs(1);
const TRIES: u32 = 3;
/// How many threads may ask the helper at once. More give up at once.
const QUEUE: usize = 8;

/// What std panics with just before it aborts, because nothing can catch the panic any more.
const ABORTS: [&str; 2] = [
    "panic in a function that cannot unwind",
    "panic in a destructor during cleanup",
];

/// The way to the helper, the one thread that touches the reports' files. Empty before [`install`];
/// `None` without a folder, or when the thread did not start.
static HELPER: OnceLock<Option<SyncSender<Ask>>> = OnceLock::new();
/// Only ever tried, so that no panic waits for another thread's.
static PACE: Mutex<Pace> = Mutex::new(Pace::new());

/// What a thread is to the hook.
#[derive(Clone, Copy)]
enum Role {
    Main,
    Background,
    Helper,
}

thread_local! {
    // Not a thread id: asking for one panics at the very end of a thread.
    static ROLE: Cell<Role> = const { Cell::new(Role::Background) };
    static MINE: Cell<Mine> = const { Cell::new(Mine::new()) };
}

enum Ask {
    /// Write the report of this panic, then answer.
    Write(Note, SyncSender<()>),
    /// Remove the report written last, then answer.
    TakeBack(SyncSender<()>),
}

/// Has every panic from now on reported into `folder`, or only wait for writes without one. Called
/// once, on the main thread; later calls do nothing.
pub fn install(folder: Option<PathBuf>) {
    if HELPER.get().is_some() {
        return;
    }
    // The thread starts now, since a dying process should not have to start one.
    let helper = folder.and_then(|folder| {
        let (asks, asked) = sync_channel(QUEUE);
        thread::Builder::new()
            .name("crash-report".to_owned())
            .spawn(move || help(&folder, &asked))
            .ok()?;
        Some(asks)
    });
    if HELPER.set(helper).is_ok() {
        ROLE.set(Role::Main);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // The report comes first: printing may block, and the process may end in it.
            on_panic(info);
            previous(info);
        }));
    }
}

fn on_panic(info: &PanicHookInfo<'_>) {
    let Some(helper) = HELPER.get() else {
        return;
    };
    let now = Instant::now();
    let thread = match ROLE.try_with(Cell::get).unwrap_or(Role::Background) {
        Role::Main => Thread::Main,
        Role::Background => Thread::Background,
        Role::Helper => return,
    };
    // The text is compared and never kept: a panic's message can quote a board.
    let aborts = info
        .payload_as_str()
        .is_some_and(|text| ABORTS.contains(&text));
    let to_send = if aborts {
        let unknown = Note {
            thread,
            place: None,
            at: now,
        };
        mine(|mine| mine.at_abort(thread, now)).unwrap_or(Some(unknown))
    } else {
        let place = info.location();
        let note = Note {
            thread,
            place: place.map(|at| Place::new(at.file(), at.line(), at.column())),
            at: now,
        };
        if is_caught() {
            mine(|mine| mine.unsent(note));
            return;
        }
        if pace(|pace| pace.writes(now)).unwrap_or(true) {
            mine(|mine| mine.sent(now));
            Some(note)
        } else {
            mine(|mine| mine.unsent(note));
            None
        }
    };
    if let (Some(note), Some(helper)) = (to_send, helper) {
        ask(helper, |done| Ask::Write(note, done));
    }
    wait_for_writes();
}

/// Works on this thread's own panics. `None` while the thread is ending and has them no more.
fn mine<T>(work: impl FnOnce(&mut Mine) -> T) -> Option<T> {
    let done = MINE.try_with(|cell| {
        let mut mine = cell.take();
        let done = work(&mut mine);
        cell.set(mine);
        done
    });
    done.ok()
}

/// Works on the pace of panics, unless another thread keeps it through a few short tries.
fn pace<T>(work: impl FnOnce(&mut Pace) -> T) -> Option<T> {
    for _ in 0..5 {
        match PACE.try_lock() {
            Ok(mut pace) => return Some(work(&mut pace)),
            Err(TryLockError::Poisoned(pace)) => return Some(work(&mut pace.into_inner())),
            Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(1)),
        }
    }
    None
}

/// Asks the helper and waits for its answer, a short time only. One that is gone costs nothing.
fn ask(helper: &SyncSender<Ask>, what: impl FnOnce(SyncSender<()>) -> Ask) {
    let (done, answer) = sync_channel(1);
    if helper.try_send(what(done)).is_ok() {
        let _ = answer.recv_timeout(ANSWER);
    }
}

/// Holds this thread until no write is in flight, since the process may end right after.
fn wait_for_writes() {
    let start = Instant::now();
    if in_flight() == 0 || !pace(|pace| pace.waits(start)).unwrap_or(true) {
        return;
    }
    while in_flight() > 0 {
        if start.elapsed() >= WAIT {
            pace(|pace| pace.ran_out(Instant::now()));
            return;
        }
        thread::sleep(POLL);
    }
}

/// Takes back the report of a panic that the app outlived. For a quit that no crash made, so it
/// does nothing while this thread panics, or without [`install`].
pub fn quit() {
    // Unwinding can run the quit hook of an app that crashes.
    if let Some(helper) = HELPER.get().and_then(Option::as_ref)
        && !thread::panicking()
    {
        ask(helper, Ask::TakeBack);
    }
}

/// Writes the report of each panic that comes, unless reports are off, in place of the one before,
/// and removes the last one when the app lives on. A file that something holds open may refuse
/// that, so it is tried again a few times. Prints nothing: stderr may be what is stuck.
fn help(folder: &Path, asks: &Receiver<Ask>) {
    ROLE.set(Role::Helper);
    let mut notes = Notes::default();
    // More than one only while an older one could not be removed.
    let mut ours: Vec<Kept> = Vec::new();
    let mut back = Instant::now();
    let mut tries = TRIES;
    loop {
        let asked = if ours.is_empty() {
            asks.recv().map_err(RecvTimeoutError::from)
        } else {
            asks.recv_timeout(back.saturating_duration_since(Instant::now()))
        };
        let done = match asked {
            Ok(Ask::Write(note, done)) => {
                let report = notes.report(note);
                if is_on(folder)
                    && let Ok(kept) = write(folder, &report)
                {
                    // The new one is there before the old one goes, so an end between leaves one.
                    ours.retain(|older| older.remove().is_err());
                    ours.push(kept);
                }
                // Also after a failed write: the older report then stands for this panic too.
                back = Instant::now() + TAKEN_BACK;
                tries = TRIES;
                let _ = done.try_send(());
                continue;
            }
            Ok(Ask::TakeBack(done)) => Some(done),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        ours.retain(|kept| kept.remove().is_err());
        if tries == 0 {
            ours.clear();
        }
        tries = tries.saturating_sub(1);
        back = Instant::now() + AGAIN;
        if let Some(done) = done {
            let _ = done.try_send(());
        }
    }
}
