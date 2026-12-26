//! The keeper of the current board's copy: callers hand it work and one thread does all file
//! work, in order.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use super::Origin;
use super::entry::{Entry, prepare};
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

/// Keeps a private copy of one unsaved board, replaced by each [`copy`](Self::copy). All file
/// work happens on its own thread, which ends when the keeper is dropped.
#[derive(Debug)]
pub struct Keeper {
    folder: Option<PathBuf>,
    shared: Arc<Shared>,
    /// The way to the thread, once the first copy has started it.
    jobs: Mutex<Option<Sender<Work>>>,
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
        if let Err(reason) = self.send(work) {
            self.shared.ended(Err(reason));
        }
        true
    }

    /// How copying goes. A failure stays until a later copy succeeds.
    pub fn status(&self) -> Status {
        let state = self.shared.state();
        match &state.failure {
            _ if state.copies > 0 => Status::Working,
            Some(reason) => Status::Failed(reason.clone()),
            None => Status::Idle,
        }
    }

    /// Hands `work` to the thread, starting it first if there is none.
    fn send(&self, work: Work) -> Result<(), String> {
        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        let sender = match &*jobs {
            Some(sender) => sender,
            None => {
                let (sender, receiver) = mpsc::channel();
                let worker = Worker {
                    folder: self.folder.clone(),
                    shared: Arc::clone(&self.shared),
                    current: None,
                };
                std::thread::Builder::new()
                    .name("recovery".to_owned())
                    .spawn(move || worker.run(&receiver))
                    .map_err(|e| format!("cannot start the recovery thread: {e}"))?;
                jobs.insert(sender)
            }
        };
        sender
            .send(work)
            .map_err(|_| "the recovery thread has stopped".to_owned())
    }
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
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a copy asked for in `turn` is still wanted.
    fn wants(&self, turn: u64) -> bool {
        self.state().turn == turn
    }

    /// Records how a copy ended.
    fn ended(&self, result: Result<(), String>) {
        let mut state = self.state();
        state.copies -= 1;
        state.failure = result.err();
    }
}

/// The thread's own state.
struct Worker {
    folder: Option<PathBuf>,
    shared: Arc<Shared>,
    /// The entry each copy replaces, made by the first.
    current: Option<Entry>,
}

impl Worker {
    /// Works until the keeper is gone.
    fn run(mut self, jobs: &Receiver<Work>) {
        for work in jobs {
            let (shared, turn) = (Arc::clone(&self.shared), work.turn);
            let result = self.copy(work, || shared.wants(turn));
            shared.ended(result);
        }
    }

    /// Writes the copy into the current entry, made if there is none. `wanted` is asked before
    /// any work and again just before the old copy is replaced; `false` leaves that one there
    /// and is no failure.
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
        let entry = match &mut self.current {
            Some(entry) => entry,
            none => none.insert(Entry::create(folder).map_err(|e| e.to_string())?),
        };
        match save_bytes_exact(&entry.copy(), text.as_bytes(), wanted) {
            Ok(_) | Err(SaveError::Withdrawn) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}
