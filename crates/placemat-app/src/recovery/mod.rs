//! The recovery copies: those an earlier run left, what the window says about each, and the keeper
//! of the shown board's own.

mod offers;
mod text;
mod turns;

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, App, EntityId, Global, WeakEntity};
use placemat_core::board::{Board, LoadError, OpenError};
use placemat_core::edit::StateId;
use placemat_core::recovery::{self as core, Found, Keeper, Origin, Status, Stuck, scan};
use placemat_core::update::Os;

use crate::main_view::MainView;

pub use offers::{Kind, Offer, Offers, StuckNotes};
pub use text::{
    AMONG_COPIES, BY_HAND, DISCARD_ANSWERS, age_text, cannot_keep_text, copy_name,
    discard_question, gone_text, look_failed_text, moved_text, offer_text, read_failed_text,
    stuck_text,
};
pub(crate) use text::{reason, shown_name, unread_text};
pub use turns::{Act, Shown, Turns};

/// How long a quit waits for the keeper's work.
const QUIT_WAIT: Duration = Duration::from_secs(3);

/// The app's recovery folder and the keeper of the current board's copy.
#[derive(Debug)]
pub struct Recovery {
    folder: Option<PathBuf>,
    keeper: Keeper,
    turns: Turns<CopyKey>,
    /// The view whose board the quit copies, and its window.
    view: Option<(AnyWindowHandle, WeakEntity<MainView>)>,
}

/// What one copy holds: a state of one shown board, and what its last line says of the file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct CopyKey {
    pub editor: EntityId,
    pub state: StateId,
    pub origin: Origin,
}

/// What one turn found, for the window to say.
#[derive(Debug)]
pub(crate) struct Turned {
    /// The copy that has waited longest to be removed.
    pub stuck: Option<Stuck>,
    /// How copying went up to this turn, before what the turn itself asked for.
    pub status: Status,
    /// Whether a copy of the shown board is known to be made. An idle keeper alone does not say so.
    pub has_copy: bool,
}

impl Global for Recovery {}

impl Recovery {
    /// The folder the copies are in; `None` when this system names none.
    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// The keeper of the current board's copy.
    pub fn keeper(&self) -> &Keeper {
        &self.keeper
    }
}

/// Sets up recovery in the user's own folder, which the environment names. Touches no file.
pub fn init(cx: &mut App) {
    let folder = Os::current()
        .and_then(|os| core::folder(os, |name| std::env::var_os(name), std::env::home_dir()));
    init_in(cx, folder);
}

/// Sets up recovery in `folder`. Touches no file, so a missing folder stays missing.
pub fn init_in(cx: &mut App, folder: Option<PathBuf>) {
    let keeper = Keeper::new(folder.clone());
    cx.set_global(Recovery {
        folder,
        keeper,
        turns: Turns::default(),
        view: None,
    });
}

/// Has the quit copy the board that `view` shows in `window`. A process has one such view, and the
/// keeper holds one board. Does nothing before recovery is set up.
pub(crate) fn watch(cx: &mut App, window: AnyWindowHandle, view: WeakEntity<MainView>) {
    if let Some(recovery) = recovery_mut(cx) {
        recovery.view = Some((window, view));
    }
}

/// Lets go of the current board's copy, once the board is saved or given up. Does nothing before
/// recovery is set up.
pub fn clear(cx: &mut App) {
    if let Some(recovery) = recovery_mut(cx) {
        recovery.keeper.clear();
        recovery.turns.forget();
    }
}

/// Has `board`, which no file but a copy holds, copied at once over the current board's copy, and
/// removes nothing. Does nothing before recovery is set up.
pub fn replace(cx: &mut App, board: Board) {
    if let Some(recovery) = recovery_mut(cx) {
        recovery.keeper.replace(board, Origin::default());
        recovery.turns.forget();
    }
}

/// Lets go of the current board's copy and goes on in the one `found` holds, whose board was given
/// back and is shown now. Before recovery is set up it only lets go of `found`.
pub fn adopt(cx: &mut App, found: Found) {
    if let Some(recovery) = recovery_mut(cx) {
        recovery.keeper.adopt(found);
        recovery.turns.forget();
    }
}

/// One turn of the timer: asks for another try at the removals that failed, then lets go of the
/// copy or makes a new one, as `shown` needs. `board` clones the shown board and runs only for a
/// copy. `None` before recovery is set up.
pub(crate) fn turn(
    cx: &mut App,
    shown: &Shown<CopyKey>,
    board: impl FnOnce(&App) -> Option<Board>,
) -> Option<Turned> {
    let stuck = retry(cx);
    let recovery = recovery_mut(cx)?;
    let status = recovery.keeper.status();
    match recovery.turns.turn(&status, shown) {
        Act::Nothing => {}
        Act::Clear => clear(cx),
        Act::Copy => {
            let board = board(cx);
            let recovery = recovery_mut(cx)?;
            let asked = match (shown, board) {
                (Shown::Unsaved(key), Some(board)) => {
                    recovery.keeper.copy(board, key.origin.clone())
                }
                _ => false,
            };
            // A copy nobody makes must not count as made at the next turn.
            if !asked {
                recovery.turns.forget();
            }
        }
    }
    let has_copy = recovery_mut(cx)?.turns.has_copy();
    Some(Turned {
        stuck,
        status,
        has_copy,
    })
}

/// Has the state `key`, which the user chose to let go of, not copied again. Does nothing before
/// recovery is set up.
pub(crate) fn give_up(cx: &mut App, key: CopyKey) {
    if let Some(recovery) = recovery_mut(cx) {
        recovery.turns.give_up(key);
    }
}

/// Has the state that was given up copied again, since the app stays after all. Does nothing before
/// recovery is set up.
pub(crate) fn take_back(cx: &mut App) {
    if let Some(recovery) = recovery_mut(cx) {
        recovery.turns.take_back();
    }
}

/// The app's recovery, to change; `None` before it is set up.
fn recovery_mut(cx: &mut App) -> Option<&mut Recovery> {
    cx.has_global::<Recovery>()
        .then(|| cx.global_mut::<Recovery>())
}

/// Asks for another try at the removals that failed, and returns the longest waiting one known so
/// far without waiting for that try. `None` before recovery is set up.
pub fn retry(cx: &App) -> Option<Stuck> {
    let keeper = &cx.try_global::<Recovery>()?.keeper;
    keeper.retry();
    keeper.stuck()
}

/// Copies the shown board one last time if it is unsaved and was not given up, or lets go of its
/// copy if nothing is unsaved, and gives the keeper up to 3 s to finish. Text still open goes into
/// the board first. Does nothing before recovery is set up.
pub fn quit(cx: &mut App) {
    let last = last_copy(cx);
    if let Some(recovery) = cx.try_global::<Recovery>() {
        // Nothing can be shown any more, and a copy that is still there is offered next time.
        let _ = recovery.keeper.finish(last, QUIT_WAIT);
    }
}

/// The board to copy at the quit, after letting go of a copy that is not needed any more. `None`,
/// and nothing let go of, when the view is gone: then nothing says that its board was settled.
fn last_copy(cx: &mut App) -> Option<(Board, Origin)> {
    let (window, view) = cx.try_global::<Recovery>()?.view.clone()?;
    let (shown, board) = window
        .update(cx, |_, window, cx| {
            view.update(cx, |view, cx| view.last_copy(window, cx))
        })
        .ok()?
        .ok()?;
    match cx.try_global::<Recovery>()?.turns.at_quit(&shown) {
        Act::Nothing => None,
        Act::Clear => {
            clear(cx);
            None
        }
        Act::Copy => board,
    }
}

/// What a look into the recovery folder found.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct Look {
    /// The copies to offer, newest first, each locked while its offer lives.
    pub offers: Vec<Offer>,
    /// What to say about the copies, or the folder, that could not be opened.
    pub unread: Option<String>,
}

/// Looks for the copies in `folder` that no window owns, and checks each. Reads whole boards, so
/// it is not for the window's thread. A missing folder holds none and is not made.
pub fn look(folder: &Path) -> Look {
    match scan(folder) {
        Ok(scan) => Look {
            unread: unread_text(&scan.unread),
            offers: scan.offers.into_iter().filter_map(offer_of).collect(),
        },
        Err(e) => Look {
            offers: Vec::new(),
            unread: Some(look_failed_text(&e)),
        },
    }
}

/// The offer of `found`, by reading its copy. `None`, and its lock let go of, when the copy is
/// gone: an offer would say that it is kept.
pub fn offer_of(found: Found) -> Option<Offer> {
    let kind = match found.check() {
        Ok(()) => Kind::Ready,
        Err(e) if is_gone(&e) => return None,
        Err(e) => kind_of(&e),
    };
    Some(Offer::new(found, kind))
}

/// Whether the resolved path `target` lies directly in `folder`, which is resolved here. `false`
/// when the folder is missing or cannot be resolved.
pub fn holds(folder: &Path, target: &Path) -> bool {
    folder
        .canonicalize()
        .is_ok_and(|folder| target.parent() == Some(folder.as_path()))
}

/// Whether `e` says that the copy is no longer there.
pub(crate) fn is_gone(e: &OpenError) -> bool {
    matches!(e, OpenError::Io(e) if e.kind() == ErrorKind::NotFound)
}

/// What a copy that failed to be read with `e` is offered as. Asks nothing about a copy that is
/// gone, which [`is_gone`] tells first.
pub fn kind_of(e: &OpenError) -> Kind {
    if matches!(e, OpenError::Load(LoadError::Newer { .. })) {
        Kind::Newer
    } else if matches!(e, OpenError::Io(e) if e.kind() != ErrorKind::UnexpectedEof) {
        // The error may pass, and calling a good copy damaged would invite its Discard.
        Kind::Ready
    } else {
        Kind::Damaged
    }
}
