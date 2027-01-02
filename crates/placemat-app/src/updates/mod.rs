//! The in-app updater: one notice offering a newer release, staged on Install and swapped
//! in at quit.

mod dialog;
mod model;
mod notes;
mod quit;
mod quit_by;
mod text;
mod windows;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, AppContext as _, BorrowAppContext as _, Global, Task};
use placemat_core::update::{
    self, Available, Claim, InstallKind, Installed, Os, Reason, ReleaseNotes, Staged, UpdateConfig,
    install_kind, staging_dir, sweep_pending, sweep_staged,
};
use placemat_core::writes::InFlight;

use crate::console;

pub use dialog::open_notes;
pub use model::{Armed, Failed, Notice, Offer, UpdateModel};
pub use notes::{Notes, NotesView};
pub use quit::{
    Handoff, Launcher, NoHandoff, QuitInstall, StagedHandoff, SystemLauncher, ask_restart,
    handoff_for, install_at_quit, install_from, installer_command, keep_for_later,
    relaunch_command,
};
pub use quit_by::{QuitBy, mark_quit, quit_app, quit_by};
pub use text::{
    GroupLines, ItemLines, NotesBody, NoticeButton, ReleaseLines, issue_id, item_id, notes_body,
    notice_buttons, notice_text, release_id,
};
#[cfg(windows)]
pub use windows::others_named;
pub use windows::{OtherWindows, SystemWindows, Windows, others_in};

/// How long the checker waits between feed checks.
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

// The pilot seam fakes an install kind, so a release binary must never carry it. Kept on one
// line because the seam's drift guard greps for it.
#[cfg(feature = "pilot")]
#[rustfmt::skip]
const _: () = assert!(!update::RELEASE_BUILD, "the pilot seam is not for release builds");

/// The running updater: the notice model, the offer's release notes, the config its checks
/// use, the staging claim from the first Install, what was installed at launch, where
/// updates are staged and held, and the tick loop. It exists only when update checks are enabled.
pub struct Updater {
    model: UpdateModel<Available, Staged>,
    notes: Notes<Available, ReleaseNotes>,
    cfg: UpdateConfig,
    claim: Option<Arc<Claim>>,
    at_launch: Installed,
    dir: Option<PathBuf>,
    launcher: Arc<dyn Launcher>,
    windows: Arc<dyn Windows>,
    _ticks: Task<()>,
}

impl Global for Updater {}

impl Updater {
    /// An updater showing `model`, relaunching through `launcher` and looking for other windows
    /// through `windows`. Looks at the install now, so that quit can tell whether another window
    /// replaced it; `dir` is where updates are staged and held. Starts no checks.
    pub fn new(
        model: UpdateModel<Available, Staged>,
        cfg: UpdateConfig,
        dir: Option<PathBuf>,
        launcher: Arc<dyn Launcher>,
        windows: Arc<dyn Windows>,
    ) -> Self {
        Self {
            at_launch: Installed::look(model.kind()),
            model,
            notes: Notes::new(),
            cfg,
            claim: None,
            dir,
            launcher,
            windows,
            _ticks: Task::ready(()),
        }
    }

    /// The notice model the main view renders.
    pub fn model(&self) -> &UpdateModel<Available, Staged> {
        &self.model
    }

    /// The offered version's release notes, as far as they are fetched.
    pub fn notes(&self) -> &Notes<Available, ReleaseNotes> {
        &self.notes
    }

    /// The version of this build, which the notes dialog lists releases after.
    pub fn installed(&self) -> &str {
        self.cfg.current_version()
    }
}

/// How this process is installed, judged from its canonical executable, `$APPIMAGE` and
/// `$APPDIR`; an unknown system or executable path is `Unrecognised`.
pub fn local_kind() -> InstallKind {
    let exe = std::env::current_exe().and_then(std::fs::canonicalize);
    let (Some(os), Ok(exe)) = (Os::current(), exe) else {
        return InstallKind::NotOwned(Reason::Unrecognised);
    };
    let env_path = |name| std::env::var_os(name).and_then(|p| std::fs::canonicalize(p).ok());
    let (appimage, appdir) = (env_path("APPIMAGE"), env_path("APPDIR"));
    install_kind(
        os,
        update::RELEASE_BUILD,
        &exe,
        appimage.as_deref(),
        appdir.as_deref(),
    )
}

/// Removes staged downloads and `.part` files left beside the install `kind` by an earlier
/// session, and on Windows the updates held for a later window that are not newer than this
/// build; nothing for an install the updater does not own.
pub fn sweep_at_launch(kind: &InstallKind) {
    if let Ok(dir) = staging_dir(kind) {
        sweep_in(&dir, kind);
    }
}

/// The body of [`sweep_at_launch`], for an install `kind` that stages in `dir`.
pub fn sweep_in(dir: &Path, kind: &InstallKind) {
    sweep_staged(dir);
    if *kind == InstallKind::WindowsNsis {
        sweep_pending(dir, env!("CARGO_PKG_VERSION"));
    }
}

/// The claim this process stages under: the one in `slot` if an earlier Install took it,
/// else a new claim on `dir`, stored in `slot`. Errors (no `dir`, as for an install the updater
/// does not own, or one where the lock file cannot be created) leave `slot` empty.
pub fn staging_claim(
    slot: &mut Option<Arc<Claim>>,
    dir: Option<&Path>,
) -> Result<Arc<Claim>, String> {
    if let Some(claim) = slot {
        return Ok(Arc::clone(claim));
    }
    let dir = dir.ok_or("this install has no folder to stage an update in")?;
    let claim = Arc::new(Claim::new(dir).map_err(|e| e.to_string())?);
    *slot = Some(Arc::clone(&claim));
    Ok(claim)
}

/// Sweeps leftovers, then, when checks are enabled, sets the `Updater` global and starts
/// the checker: once now and every 24 hours, failures logged and retried at the next tick.
pub fn init(cx: &mut App) {
    start(
        cx,
        local_kind(),
        Arc::new(SystemLauncher),
        Arc::new(SystemWindows),
    );
}

/// Starts the updater as if this process were installed as `kind`, relaunching through
/// `launcher` and looking for other windows through `windows`; otherwise the same as [`init`].
#[cfg(feature = "pilot")]
pub fn init_as(
    cx: &mut App,
    kind: InstallKind,
    launcher: Arc<dyn Launcher>,
    windows: Arc<dyn Windows>,
) {
    start(cx, kind, launcher, windows);
}

/// The body of [`init`], with the install kind, the quit-time launcher and the look for other
/// windows supplied.
fn start(cx: &mut App, kind: InstallKind, launcher: Arc<dyn Launcher>, windows: Arc<dyn Windows>) {
    sweep_at_launch(&kind);
    // Disabled (opt-out, a source build without the test feed, no keys, no target) shows nothing.
    let Ok(cfg) = update::build_config() else {
        return;
    };
    // The global exists before the loop first runs, so the launch check is not skipped.
    let dir = staging_dir(&kind).ok();
    let model = UpdateModel::new(kind);
    cx.set_global(Updater::new(model, cfg, dir, launcher, windows));
    // Annotated: the loop's type is `!`, and edition 2024 does not fall back to `()`.
    let ticks: Task<()> = cx.spawn(async move |cx| {
        loop {
            let cfg = cx.update(|cx| {
                cx.try_global::<Updater>()
                    .filter(|u| u.model.should_check())
                    .map(|u| u.cfg.clone())
            });
            if let Some(cfg) = cfg {
                let found = cx
                    .background_spawn(async move { update::check(&cfg) })
                    .await;
                if let Err(e) = &found {
                    console::err(format_args!("placemat: update check failed: {e}"));
                }
                // The notes payload is taken before the release moves into the offer; the cache
                // hears of it only when the model took the offer.
                let listed = found.as_ref().ok().and_then(Option::as_ref).map(|a| {
                    let fetch = a
                        .notes_asset()
                        .is_some_and(|n| n.is_ok())
                        .then(|| a.clone());
                    (a.version().to_owned(), fetch)
                });
                let offer =
                    found.map(|f| f.map(|a| Offer::new(a.version().to_owned(), a.format(), a)));
                cx.update(|cx| {
                    cx.update_global::<Updater, _>(|u, _| {
                        if u.model.checked(offer)
                            && let Some((version, fetch)) = listed
                        {
                            u.notes.offered(&version, fetch);
                        }
                    });
                });
            }
            cx.background_executor().timer(CHECK_EVERY).await;
        }
    });
    cx.global_mut::<Updater>()._ticks = ticks;
}

/// Installs a staged update, or on Windows one another window left, synchronously, relaunching
/// when asked; nothing without the global. While other windows are open it installs nothing and
/// on Windows keeps the update for them. On Windows a quit the app did not ask for starts no
/// setup and keeps the update for the next one. Runs from the quit hook's body.
pub fn quit(cx: &mut App) {
    if !cx.has_global::<Updater>() {
        return;
    }
    // A crash meanwhile must not cut the install in half.
    let _write = InFlight::start();
    let by = quit_by(cx);
    // The global keeps the claim, so a window starting meanwhile cannot sweep the staged file.
    let updater = cx.global_mut::<Updater>();
    let by_setup = *updater.model.kind() == InstallKind::WindowsNsis;
    match install_from(
        by,
        updater.dir.clone(),
        &updater.cfg,
        &mut updater.model,
        &updater.at_launch,
        updater.launcher.as_ref(),
        updater.windows.as_ref(),
    ) {
        QuitInstall::Nothing | QuitInstall::Installed => {}
        QuitInstall::Held => console::err(format_args!(
            "placemat: the update waits for the other windows"
        )),
        QuitInstall::Kept => {
            console::err(format_args!("placemat: the update waits for the next quit"))
        }
        QuitInstall::HoldFailed(e) if by_setup && by == QuitBy::System => console::err(
            format_args!("placemat: could not keep the update for the next quit: {e}"),
        ),
        QuitInstall::HoldFailed(e) => console::err(format_args!(
            "placemat: could not keep the update for the other windows: {e}"
        )),
        QuitInstall::InstallFailed(e) => {
            console::err(format_args!("placemat: update install failed: {e}"))
        }
        QuitInstall::RelaunchFailed(e) if by_setup => console::err(format_args!(
            "placemat: the update's setup did not start: {e}"
        )),
        QuitInstall::RelaunchFailed(e) => {
            console::err(format_args!("placemat: relaunch after update failed: {e}"))
        }
    }
}

/// Install or Retry: downloads the offered release in the background and records the
/// outcome; nothing unless an installable offer or a retryable failure is shown.
pub fn start_install(cx: &mut App) {
    if !cx.has_global::<Updater>() {
        return;
    }
    // The claim is taken only once an offer is downloading, so an Install with nothing to
    // download leaves no lock file behind.
    let started = cx.update_global::<Updater, _>(|u, _| {
        let payload = u.model.start_download()?;
        Some((payload, staging_claim(&mut u.claim, u.dir.as_deref())))
    });
    let Some((payload, claim)) = started else {
        return;
    };
    let claim = match claim {
        Ok(claim) => claim,
        Err(e) => {
            console::err(format_args!("placemat: update download: {e}"));
            cx.update_global::<Updater, _>(|u, _| u.model.downloaded(Err(Failed::Retryable)));
            return;
        }
    };
    cx.spawn(async move |cx| {
        let result = cx
            .background_spawn(async move { update::download(&payload, &claim, |_, _| {}) })
            .await;
        let outcome = result.map_err(|e| {
            console::err(format_args!("placemat: update download failed: {e}"));
            if e.is_retryable() {
                Failed::Retryable
            } else {
                Failed::Final
            }
        });
        cx.update(|cx| cx.update_global::<Updater, _>(|u, _| u.model.downloaded(outcome)));
    })
    .detach();
}

/// What's new: starts the notes fetch for the shown offer if it has not run, and records
/// its result, a failure as `None`; nothing without the global or with nothing to fetch.
pub fn start_notes(cx: &mut App) {
    if !cx.has_global::<Updater>() {
        return;
    }
    let Some((version, available)) = cx.update_global::<Updater, _>(|u, _| u.notes.start()) else {
        return;
    };
    cx.spawn(async move |cx| {
        let result = cx
            .background_spawn(async move { update::release_notes(&available) })
            .await;
        if let Err(e) = &result {
            console::err(format_args!("placemat: release notes failed: {e}"));
        }
        cx.update(|cx| {
            cx.update_global::<Updater, _>(|u, _| u.notes.finished(&version, result.ok()));
        });
    })
    .detach();
}

/// Later: hides the notice for the rest of the session.
pub fn dismiss(cx: &mut App) {
    if cx.has_global::<Updater>() {
        cx.update_global::<Updater, _>(|u, _| u.model.later());
    }
}

/// Whether Restart now may go ahead. With other windows open it may not, and the notice says
/// so until a later look finds none.
pub fn may_restart(cx: &mut App) -> bool {
    with_windows(cx, quit::clear_to_restart)
}

/// Restart now: asks quit to relaunch after the install and open the board `reopen` again, then
/// quits. With other windows open it does neither, and the notice says why. Returns whether it
/// quits.
pub fn restart_now(cx: &mut App, reopen: Option<PathBuf>) -> bool {
    // Looks again, since a window may have opened while the unsaved-changes question was up.
    let quits = with_windows(cx, |model, windows| ask_restart(model, windows, reopen));
    if quits {
        quit_app(cx);
    }
    quits
}

/// Runs `ask` on the model and the look for other windows; false without the global.
fn with_windows(
    cx: &mut App,
    ask: impl FnOnce(&mut UpdateModel<Available, Staged>, &dyn Windows) -> bool,
) -> bool {
    let Some(windows) = cx.try_global::<Updater>().map(|u| Arc::clone(&u.windows)) else {
        return false;
    };
    cx.update_global::<Updater, _>(|u, _| ask(&mut u.model, windows.as_ref()))
}

/// Opens the release page in the browser.
pub fn open_download_page(cx: &mut App) {
    cx.open_url(update::DOWNLOAD_PAGE);
}
