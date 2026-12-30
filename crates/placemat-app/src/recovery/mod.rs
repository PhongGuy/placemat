//! The recovery copies: those an earlier run left, what the window says about each, and the keeper
//! of the shown board's own.

mod offers;
mod text;
mod turns;

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::{App, Global};
use placemat_core::board::{Board, LoadError, OpenError};
use placemat_core::recovery::{self as core, Found, Keeper, Origin, Stuck, scan};
use placemat_core::update::Os;

pub use offers::{Kind, Offer, Offers, StuckNotes};
pub use text::{
    AMONG_COPIES, BY_HAND, DISCARD_ANSWERS, age_text, copy_name, discard_question, gone_text,
    look_failed_text, moved_text, offer_text, read_failed_text, stuck_text,
};
pub(crate) use text::{shown_name, unread_text};
pub use turns::{Act, Shown, Turns};

/// How long a quit waits for the keeper's work.
const QUIT_WAIT: Duration = Duration::from_secs(3);

/// The app's recovery folder and the keeper of the current board's copy.
#[derive(Debug)]
pub struct Recovery {
    folder: Option<PathBuf>,
    keeper: Keeper,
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
    cx.set_global(Recovery { folder, keeper });
}

/// Lets go of the current board's copy, once the board is saved or given up. Does nothing before
/// recovery is set up.
pub fn clear(cx: &App) {
    if let Some(recovery) = cx.try_global::<Recovery>() {
        recovery.keeper.clear();
    }
}

/// Has `board`, which no file but a copy holds, copied at once over the current board's copy, and
/// removes nothing. Does nothing before recovery is set up.
pub fn replace(cx: &App, board: Board) {
    if let Some(recovery) = cx.try_global::<Recovery>() {
        recovery.keeper.replace(board, Origin::default());
    }
}

/// Asks for another try at the removals that failed, and returns the longest waiting one known so
/// far without waiting for that try. `None` before recovery is set up.
pub fn retry(cx: &App) -> Option<Stuck> {
    let keeper = &cx.try_global::<Recovery>()?.keeper;
    keeper.retry();
    keeper.stuck()
}

/// Gives the keeper up to 3 s to finish what it was asked for. Does nothing before recovery is set
/// up.
pub fn quit(cx: &App) {
    if let Some(recovery) = cx.try_global::<Recovery>() {
        // Nothing can be shown any more, and a copy that is still there is offered next time.
        let _ = recovery.keeper.finish(None, QUIT_WAIT);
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
