//! Has a report written at every panic that may be a crash, and holds the panicking thread until
//! the writes under way are done. The hook cannot tell a crash, and often nothing runs after it.

use std::cell::Cell;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Mutex, OnceLock, TryLockError};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use placemat_core::crash::{Kept, Place, Thread, is_caught, is_on, write};
use placemat_core::writes::in_flight;

use super::notes::{Mine, Note, Notes, Pace};

/// How long a thread waits for the helper.
const ANSWER: Duration = Duration::from_millis(250);
/// How long a panic waits for the writes under way.
const WAIT: Duration = Duration::from_millis(1800);
const POLL: Duration = Duration::from_millis(5);
/// How many threads may ask the helper at once. More give up at once.
const QUEUE: usize = 8;

/// What std panics with just before it aborts, because nothing can catch the panic any more.
const ABORTS: [&str; 2] = [
    "panic in a function that cannot unwind",
    "panic in a destructor during cleanup",
];

static INSTALLED: OnceLock<Installed> = OnceLock::new();
/// Only ever tried, so that no panic waits for another thread's.
static PACE: Mutex<Pace> = Mutex::new(Pace::new());

thread_local! {
    static MINE: Cell<Mine> = const { Cell::new(Mine::new()) };
}

struct Installed {
    main: ThreadId,
    /// `None` without a folder, or when its thread did not start.
    helper: Option<Helper>,
}

/// The one thread that touches the reports' files.
struct Helper {
    thread: ThreadId,
    asks: SyncSender<Ask>,
}

enum Ask {
    /// Write the report of this panic, then answer.
    Write(Note, SyncSender<()>),
}

/// Has every panic from now on reported into `folder`, or only wait for writes without one. Called
/// once, on the main thread; later calls do nothing.
pub fn install(folder: Option<PathBuf>) {
    if INSTALLED.get().is_some() {
        return;
    }
    // The thread starts now, since a dying process should not have to start one.
    let helper = folder.and_then(|folder| {
        let (asks, asked) = sync_channel(QUEUE);
        let thread = thread::Builder::new()
            .name("crash-report".to_owned())
            .spawn(move || help(&folder, &asked))
            .ok()?;
        let thread = thread.thread().id();
        Some(Helper { thread, asks })
    });
    let main = thread::current().id();
    if INSTALLED.set(Installed { main, helper }).is_ok() {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // The report comes first: printing may block, and the process may end in it.
            on_panic(info);
            previous(info);
        }));
    }
}

fn on_panic(info: &PanicHookInfo<'_>) {
    let Some(installed) = INSTALLED.get() else {
        return;
    };
    let (id, now) = (thread::current().id(), Instant::now());
    let helper = installed.helper.as_ref();
    if helper.is_some_and(|helper| helper.thread == id) {
        return;
    }
    let thread = if id == installed.main {
        Thread::Main
    } else {
        Thread::Background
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
fn ask(helper: &Helper, what: impl FnOnce(SyncSender<()>) -> Ask) {
    let (done, answer) = sync_channel(1);
    if helper.asks.try_send(what(done)).is_ok() {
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

/// Writes the report of each panic that comes, unless reports are off, in place of the one before.
/// Prints nothing: stderr may be what is stuck.
fn help(folder: &Path, asks: &Receiver<Ask>) {
    let mut notes = Notes::default();
    let mut ours: Option<Kept> = None;
    while let Ok(Ask::Write(note, done)) = asks.recv() {
        let report = notes.report(note);
        if is_on(folder)
            && let Ok(kept) = write(folder, &report)
            // The new one is there before the old one goes, so an end between leaves a report.
            && let Some(older) = ours.replace(kept)
        {
            let _ = older.remove();
        }
        let _ = done.try_send(());
    }
}
