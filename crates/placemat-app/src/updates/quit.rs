//! Installing the staged update as the app quits, then relaunching when the user asked.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use placemat_core::launch::REOPEN_VAR;
use placemat_core::update::{
    self, Available, InstallError, InstallKind, Installed, Os, Relaunch, Staged, UpdateConfig,
};

use super::model::UpdateModel;
use super::quit_by::QuitBy;
use super::windows::{OtherWindows, Windows};

/// Starts the processes that follow an install; tests pass a fake.
pub trait Launcher {
    /// Starts the app at `path` once this process has exited, opening the board `reopen`.
    fn restart(&self, path: &Path, reopen: Option<&Path>) -> std::io::Result<()>;
    /// Starts the installer `program` with `args` now; the app it relaunches opens the board
    /// `reopen`.
    fn start_installer(
        &self,
        program: &Path,
        args: &[OsString],
        reopen: Option<&Path>,
    ) -> std::io::Result<()>;
}

/// Where a held update goes and what a quit may install; tests pass a fake.
pub trait Handoff<S> {
    /// Whether another window may have left an update.
    fn waiting(&self) -> bool;
    /// Leaves `staged` for a later window.
    fn hold(&self, staged: S) -> Result<(), InstallError>;
    /// What may be installed, best first, `own` included.
    fn candidates(&self, own: Option<S>) -> Vec<S>;
    /// Removes a candidate that another one has made needless.
    fn discard(&self, staged: S);
}

/// For installs that leave nothing to another window: only a window's own update counts.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoHandoff;

impl<S> Handoff<S> for NoHandoff {
    fn waiting(&self) -> bool {
        false
    }

    fn hold(&self, _staged: S) -> Result<(), InstallError> {
        Err(InstallError::WrongFormat)
    }

    fn candidates(&self, own: Option<S>) -> Vec<S> {
        own.into_iter().collect()
    }

    fn discard(&self, _staged: S) {}
}

/// Keeps held updates as signed folders in the staging directory, each checked again before it
/// may be installed.
#[derive(Debug, Clone)]
pub struct StagedHandoff {
    dir: PathBuf,
    cfg: UpdateConfig,
}

impl StagedHandoff {
    /// A handoff through `dir`, where updates are staged, accepting what `cfg` accepts.
    pub fn new(dir: PathBuf, cfg: UpdateConfig) -> Self {
        Self { dir, cfg }
    }
}

impl Handoff<Staged> for StagedHandoff {
    fn waiting(&self) -> bool {
        update::has_pending(&self.dir)
    }

    fn hold(&self, staged: Staged) -> Result<(), InstallError> {
        update::hold(staged, &self.cfg)
    }

    fn candidates(&self, own: Option<Staged>) -> Vec<Staged> {
        update::candidates(own, &self.dir, &self.cfg)
    }

    fn discard(&self, staged: Staged) {
        update::discard_staged(staged);
    }
}

/// The handoff `quit` uses for an install of `kind`: the real one for a Windows install,
/// staging in `dir`, else none.
pub fn handoff_for(
    kind: &InstallKind,
    dir: PathBuf,
    cfg: &UpdateConfig,
) -> Box<dyn Handoff<Staged>> {
    if *kind == InstallKind::WindowsNsis {
        Box::new(StagedHandoff::new(dir, cfg.clone()))
    } else {
        Box::new(NoHandoff)
    }
}

// Long enough for a normal quit; a pid that never exits (or was reused) must not keep the
// new version from starting.
const RELAUNCH_WAIT: Duration = Duration::from_secs(30);

/// The launcher that starts real processes.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemLauncher;

impl Launcher for SystemLauncher {
    fn restart(&self, path: &Path, reopen: Option<&Path>) -> std::io::Result<()> {
        let os = Os::current().ok_or_else(|| std::io::Error::other("unsupported system"))?;
        let (folder, changes) = surroundings();
        let pid = std::process::id();
        let mut command = relaunch_command(path, pid, os, RELAUNCH_WAIT, &folder, reopen)
            .ok_or_else(|| std::io::Error::other("this system relaunches through its installer"))?;
        // Set on the shell itself, so it and its `sleep` stop using the old image's libraries.
        for (name, value) in changes {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        detach(&mut command);
        command.spawn().map(drop)
    }

    fn start_installer(
        &self,
        program: &Path,
        args: &[OsString],
        reopen: Option<&Path>,
    ) -> std::io::Result<()> {
        installer_command(program, args, reopen).spawn().map(drop)
    }
}

/// The folder the new app starts in, and the variables to set, or remove when `None`, so that
/// it keeps nothing of the AppImage this process runs from.
#[cfg(target_os = "linux")]
fn surroundings() -> (PathBuf, Vec<(OsString, Option<OsString>)>) {
    use placemat_core::update::{own_appdirs, relaunch_folder, without_appimage};
    use std::env::{current_dir, current_exe, var_os, vars_os};

    let appdirs = match (current_exe(), var_os("APPDIR")) {
        (Ok(exe), Some(appdir)) => own_appdirs(&exe, Path::new(&appdir)),
        _ => Vec::new(),
    };
    // For a current folder inside the image: `$OWD` is the one the user started it from.
    let named = ["OWD", "HOME"].into_iter().filter_map(var_os);
    let candidates = current_dir().into_iter().chain(named.map(PathBuf::from));
    let folder = relaunch_folder(candidates, &appdirs);
    (folder, without_appimage(vars_os(), &appdirs))
}

/// Only Linux has AppImages, so nothing changes and the folder is not used.
#[cfg(not(target_os = "linux"))]
fn surroundings() -> (PathBuf, Vec<(OsString, Option<OsString>)>) {
    (PathBuf::from("/"), Vec::new())
}

// Every process the updater starts, the installer and the relaunch alike, runs with no stdio
// and on Unix in its own process group, so it outlives this process and its terminal.
fn detach(command: &mut Command) {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
}

/// The command that starts the installer `program` with `args`, detached from this
/// process's stdio. An absolute `reopen` travels in [`REOPEN_VAR`], which the app it relaunches
/// inherits; without one the variable is removed.
pub fn installer_command(program: &Path, args: &[OsString], reopen: Option<&Path>) -> Command {
    let mut command = Command::new(program);
    command.args(args);
    // Removed rather than left alone: this process may still hold the board of its own update.
    match absolute(reopen) {
        Some(board) => command.env(REOPEN_VAR, board),
        None => command.env_remove(REOPEN_VAR),
    };
    detach(&mut command);
    command
}

// An absolute path starts with `/`, `\\` or a drive, so neither `open` nor the app can read a
// board's name as an option, and it means the same file from whatever folder the app starts in.
fn absolute(reopen: Option<&Path>) -> Option<&Path> {
    reopen.filter(|board| board.is_absolute())
}

/// A shell command that waits for process `pid` to exit, at most `wait`, then starts the
/// install at `path`: on Linux the AppImage itself, in `folder` or else `/`, holding none of
/// the descriptors 3 to 9; on macOS the bundle through `open`, with `folder` unused.
/// The app opens the board `reopen` when that is absolute; any other path is left out.
/// `None` on Windows, where the NSIS installer relaunches the app.
pub fn relaunch_command(
    path: &Path,
    pid: u32,
    os: Os,
    wait: Duration,
    folder: &Path,
    reopen: Option<&Path>,
) -> Option<Command> {
    // The AppImage runtime keeps the old image mounted while anyone holds its pipe, so the
    // waiting shell lets go of it first. dash takes one-digit descriptors only.
    let (before, start) = match os {
        Os::Linux => (
            "exec 3<&- 4<&- 5<&- 6<&- 7<&- 8<&- 9<&-; ",
            "cd -- \"$3\" 2>/dev/null || cd /; exec \"$1\" ${4+\"$4\"}",
        ),
        // Without `-n` a Placemat that is still open is brought forward and the board is lost.
        Os::Macos => ("", "exec /usr/bin/open -n \"$1\" ${3+--args \"$3\"}"),
        Os::Windows | _ => return None,
    };
    // Every value travels as an argument ($0 pid, $1 path, $2 ticks of 100 ms, then on Linux
    // $3 folder and $4 board, on macOS $3 board; the board may be absent), so nothing is ever
    // formatted into the script text.
    let script = format!(
        "{before}i=0; n=$2; while [ \"$i\" -lt \"$n\" ] && kill -0 \"$0\" 2>/dev/null; \
         do sleep 0.1; i=$((i+1)); done; {start}"
    );
    let ticks = wait.as_millis() / 100;
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(script)
        .arg(pid.to_string())
        .arg(path)
        .arg(ticks.to_string());
    if os == Os::Linux {
        // The shell waits in `/`, so its own folder does not keep the old mount busy.
        command.arg(folder).current_dir("/");
    }
    command.args(absolute(reopen));
    Some(command)
}

/// What the quit-time install did.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuitInstall {
    /// There was no update to install, or no updater runs.
    Nothing,
    /// Other windows are open, so nothing was installed or started and the update is left to them.
    Held,
    /// The system ended the app, so nothing was started and the update waits for a later quit.
    Kept,
    /// The update could not be kept for the other windows, or for the next quit when the system
    /// ended the app; it is offered again.
    HoldFailed(String),
    /// An update was installed, or another window had already replaced the install, which stays;
    /// relaunched if asked. On Windows, the update's setup was started.
    Installed,
    /// The install failed with this message; nothing was launched.
    InstallFailed(String),
    /// The next process did not start, with this message: the new version of an AppImage or a
    /// macOS app, which is installed, or the Windows setup, so nothing is installed.
    RelaunchFailed(String),
}

/// Whether Restart now may go ahead: an update is staged and `windows` finds no others open.
/// `model` records the answer for its notice, and is not marked for relaunch.
pub(super) fn clear_to_restart<A, S>(model: &mut UpdateModel<A, S>, windows: &dyn Windows) -> bool {
    if !model.is_ready() {
        return false;
    }
    // A failed look does not refuse: the installer looks again before it writes anything.
    let open = windows.others() == OtherWindows::Some;
    model.others_open(open);
    !open
}

/// Marks the staged update for relaunch, with the board `reopen` to open again, when no other
/// window is open; false, with the notice saying why and no mark left for a later plain quit,
/// when one is.
pub fn ask_restart<A, S>(
    model: &mut UpdateModel<A, S>,
    windows: &dyn Windows,
    reopen: Option<PathBuf>,
) -> bool {
    // The look comes first, because nothing takes the relaunch mark back.
    clear_to_restart(model, windows) && model.restart_now(reopen)
}

/// Installs the best update there is, this window's own or one another window left, through
/// `install`, then starts what follows through `launcher`: the restart only when the user
/// pressed Restart now, the installer always (it is the install), given `/R` only to relaunch.
/// Each start gets the board Restart now was given. An update that fails gives way to the next,
/// and the last failure is the answer. While `windows` finds others open nothing is installed and
/// `handoff` keeps this window's update for them. `None` means no updater runs, so nothing
/// happens. An update whose install fails, or whose setup does not start, is used up and
/// downloaded again by a later session.
pub fn install_at_quit<A, S>(
    model: Option<&mut UpdateModel<A, S>>,
    mut install: impl FnMut(&InstallKind, S) -> Result<Relaunch, InstallError>,
    launcher: &dyn Launcher,
    windows: &dyn Windows,
    handoff: &dyn Handoff<S>,
) -> QuitInstall {
    let Some(model) = model else {
        return QuitInstall::Nothing;
    };
    // Listing the windows costs time, so a quit with nothing to install skips it.
    if !model.is_ready() && !handoff.waiting() {
        return QuitInstall::Nothing;
    }
    let (mut own, restart, reopen) = match model.take_armed() {
        Some(armed) => (Some(armed.staged), armed.restart, armed.reopen),
        None => (None, false, None),
    };
    if windows.others() == OtherWindows::Some {
        let Some(staged) = own.take() else {
            return QuitInstall::Held;
        };
        if let Err(e) = handoff.hold(staged) {
            return QuitInstall::HoldFailed(e.to_string());
        }
        // The others may have quit during the hold, before they could see the update. A failed
        // look goes no further: one was open a moment ago, and the update is safe on disk.
        if windows.others() != OtherWindows::None {
            return QuitInstall::Held;
        }
    }
    let mut outcome = QuitInstall::Nothing;
    let mut candidates = handoff.candidates(own).into_iter();
    while let Some(staged) = candidates.next() {
        outcome = match install(model.kind(), staged) {
            Ok(relaunch) => start(relaunch, restart, reopen.as_deref(), launcher),
            Err(e) => QuitInstall::InstallFailed(e.to_string()),
        };
        if outcome == QuitInstall::Installed {
            // A window opened and closed while the installer waits must not start an older one.
            candidates.for_each(|needless| handoff.discard(needless));
            break;
        }
    }
    outcome
}

/// Leaves this window's staged update through `handoff` for a later quit, and starts nothing.
/// `Nothing` without one, `Kept`, or `HoldFailed` with the reason.
pub fn keep_for_later<A, S>(
    model: &mut UpdateModel<A, S>,
    handoff: &dyn Handoff<S>,
) -> QuitInstall {
    // A restart asked for earlier is dropped with its board: the session's end is not that restart.
    let Some(armed) = model.take_armed() else {
        return QuitInstall::Nothing;
    };
    match handoff.hold(armed.staged) {
        Ok(()) => QuitInstall::Kept,
        Err(e) => QuitInstall::HoldFailed(e.to_string()),
    }
}

/// [`install_at_quit`] with the real install and the handoff for the model's kind, staging in
/// `dir`; without a `dir` nothing is left to another window. `installed` is the look taken at
/// launch: an install replaced since then stays, and is what a restart starts. On Windows a quit
/// `by` the system starts nothing and goes to [`keep_for_later`].
pub fn install_from(
    by: QuitBy,
    dir: Option<PathBuf>,
    cfg: &UpdateConfig,
    model: &mut UpdateModel<Available, Staged>,
    installed: &Installed,
    launcher: &dyn Launcher,
    windows: &dyn Windows,
) -> QuitInstall {
    let handoff = match dir {
        Some(dir) => handoff_for(model.kind(), dir, cfg),
        None => Box::new(NoHandoff),
    };
    // The end of the session may stop a setup started now halfway through the install.
    if by == QuitBy::System && *model.kind() == InstallKind::WindowsNsis {
        return keep_for_later(model, handoff.as_ref());
    }
    install_at_quit(
        Some(model),
        |kind, staged| update::install(kind, staged, installed),
        launcher,
        windows,
        handoff.as_ref(),
    )
}

/// Starts what follows an install, relaunching the app only when `restart`, to open `reopen`.
fn start(
    relaunch: Relaunch,
    restart: bool,
    reopen: Option<&Path>,
    launcher: &dyn Launcher,
) -> QuitInstall {
    let started = match relaunch {
        Relaunch::Restart(path) if restart => launcher.restart(&path, reopen),
        Relaunch::Installer { program, mut args } => {
            if restart {
                args.push(OsString::from("/R"));
            }
            launcher.start_installer(&program, &args, reopen)
        }
        Relaunch::Restart(_) | _ => Ok(()),
    };
    match started {
        Ok(()) => QuitInstall::Installed,
        Err(e) => QuitInstall::RelaunchFailed(e.to_string()),
    }
}
