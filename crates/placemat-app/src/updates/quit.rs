//! Installing the staged update as the app quits, then relaunching when the user asked.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use placemat_core::update::{InstallError, InstallKind, Os, Relaunch};

use super::model::UpdateModel;
use super::windows::{OtherWindows, Windows};

/// Starts the processes that follow an install; tests pass a fake.
pub trait Launcher {
    /// Starts the app at `path` once this process has exited.
    fn restart(&self, path: &Path) -> std::io::Result<()>;
    /// Starts the installer `program` with `args` now.
    fn start_installer(&self, program: &Path, args: &[OsString]) -> std::io::Result<()>;
}

// Long enough for a normal quit; a pid that never exits (or was reused) must not keep the
// new version from starting.
const RELAUNCH_WAIT: Duration = Duration::from_secs(30);

/// The launcher that starts real processes.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemLauncher;

impl Launcher for SystemLauncher {
    fn restart(&self, path: &Path) -> std::io::Result<()> {
        let os = Os::current().ok_or_else(|| std::io::Error::other("unsupported system"))?;
        let (folder, changes) = surroundings();
        let mut command = relaunch_command(path, std::process::id(), os, RELAUNCH_WAIT, &folder)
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

    fn start_installer(&self, program: &Path, args: &[OsString]) -> std::io::Result<()> {
        installer_command(program, args).spawn().map(drop)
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
/// process's stdio.
pub fn installer_command(program: &Path, args: &[OsString]) -> Command {
    let mut command = Command::new(program);
    command.args(args);
    detach(&mut command);
    command
}

/// A shell command that waits for process `pid` to exit, at most `wait`, then starts the
/// install at `path`: on Linux the AppImage itself, in `folder` or else `/`, holding none of
/// the descriptors 3 to 9; on macOS the bundle through `open`, with `folder` unused.
/// `None` on Windows, where the NSIS installer relaunches the app.
pub fn relaunch_command(
    path: &Path,
    pid: u32,
    os: Os,
    wait: Duration,
    folder: &Path,
) -> Option<Command> {
    // The AppImage runtime keeps the old image mounted while anyone holds its pipe, so the
    // waiting shell lets go of it first. dash takes one-digit descriptors only.
    let (before, start) = match os {
        Os::Linux => (
            "exec 3<&- 4<&- 5<&- 6<&- 7<&- 8<&- 9<&-; ",
            "cd -- \"$3\" 2>/dev/null || cd /; exec \"$1\"",
        ),
        Os::Macos => ("", "exec /usr/bin/open \"$1\""),
        Os::Windows | _ => return None,
    };
    // Every value travels as an argument ($0 pid, $1 path, $2 ticks of 100 ms, $3 folder on
    // Linux), so nothing is ever formatted into the script text.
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
    Some(command)
}

/// What the quit-time install did.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuitInstall {
    /// No update was staged, or no updater runs.
    Nothing,
    /// Other windows are open, so nothing was installed or started and the update stays armed.
    Held,
    /// The staged update was installed, and relaunched if asked.
    Installed,
    /// The install failed with this message; nothing was launched.
    InstallFailed(String),
    /// The install succeeded but starting the next process failed with this message.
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

/// Marks the staged update for relaunch when no other window is open; false, with the notice
/// saying why and no mark left for a later plain quit, when one is.
pub fn ask_restart<A, S>(model: &mut UpdateModel<A, S>, windows: &dyn Windows) -> bool {
    // The look comes first, because nothing takes the relaunch mark back.
    clear_to_restart(model, windows) && model.restart_now()
}

/// Installs the update `model` holds armed, synchronously through `install`, then starts
/// what follows through `launcher`: the restart only when the user pressed Restart now, the
/// installer always (it is the install), given `/R` only to relaunch. `None` means no
/// updater runs, so nothing happens. While `windows` finds others open the update is held; it
/// is asked only when an update is staged.
pub fn install_at_quit<A, S>(
    model: Option<&mut UpdateModel<A, S>>,
    install: impl FnOnce(&InstallKind, S) -> Result<Relaunch, InstallError>,
    launcher: &dyn Launcher,
    windows: &dyn Windows,
) -> QuitInstall {
    let Some(model) = model else {
        return QuitInstall::Nothing;
    };
    // Looked at before the update is taken, so a held one stays armed.
    if model.is_ready() && windows.others() == OtherWindows::Some {
        return QuitInstall::Held;
    }
    let Some(armed) = model.take_armed() else {
        return QuitInstall::Nothing;
    };
    let relaunch = match install(model.kind(), armed.staged) {
        Ok(relaunch) => relaunch,
        Err(e) => return QuitInstall::InstallFailed(e.to_string()),
    };
    let launched = match relaunch {
        Relaunch::Restart(path) if armed.restart => launcher.restart(&path),
        Relaunch::Installer { program, mut args } => {
            if armed.restart {
                args.push(OsString::from("/R"));
            }
            launcher.start_installer(&program, &args)
        }
        Relaunch::Restart(_) | _ => Ok(()),
    };
    match launched {
        Ok(()) => QuitInstall::Installed,
        Err(e) => QuitInstall::RelaunchFailed(e.to_string()),
    }
}
