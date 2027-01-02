//! The crash report an earlier run left: where it is, the look for it at the start, and the words
//! the window uses about it.

use std::io;
use std::path::{Path, PathBuf};

use gpui_kit::{App, Global};
use placemat_core::crash::{self as core, Kept, is_on, latest};
use placemat_core::update::Os;

use crate::recovery::reason;

/// What the row says of a report.
pub const OFFER: &str = "Placemat crashed earlier. A report is ready.";

/// What the start screen says while no reports are wanted.
pub const OFF: &str = "Crash reports are off.";

/// What happens to the text that the dialog shows.
pub const SENDS: &str = "Your browser sends this text to GitHub to fill in the form. Nothing is \
                         posted until you submit it.";

/// Where the app's crash reports are; `None` when this system names no folder.
#[derive(Debug)]
pub struct Crashes(pub(crate) Option<PathBuf>);

impl Global for Crashes {}

/// The user's own folder for crash reports, which the environment names. Touches no file.
pub fn folder() -> Option<PathBuf> {
    Os::current()
        .and_then(|os| core::folder(os, |name| std::env::var_os(name), std::env::home_dir()))
}

/// Has every window look for a report in the user's own folder. Touches no file.
pub fn init(cx: &mut App) {
    init_in(cx, folder());
}

/// Has every window look for a report in `folder`. Touches no file. Without this or [`init`] no
/// window looks anywhere.
pub fn init_in(cx: &mut App, folder: Option<PathBuf>) {
    cx.set_global(Crashes(folder));
}

/// What a look into the folder found.
#[derive(Debug)]
#[non_exhaustive]
pub struct Look {
    /// The newest report. Every other one is removed.
    pub report: Option<Kept>,
    /// Whether the user wants no reports.
    pub off: bool,
}

/// Looks for a report in `folder`; reads and removes files, so not for the window's thread. A
/// folder that cannot be looked through gives none, since nothing of the user's is lost with a
/// report.
pub fn look(folder: &Path) -> Look {
    Look {
        report: latest(folder).unwrap_or_default(),
        off: !is_on(folder),
    }
}

/// Says that reports could not be turned `on`, or off, because of `e`.
pub fn cannot_turn_text(on: bool, e: &io::Error) -> String {
    let to = if on { "on" } else { "off" };
    let why = reason(&e.to_string());
    format!("Crash reports could not be turned {to}: {why}.")
}
