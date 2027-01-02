//! Placemat under gpui-pilot's headless host: the launch glue an agent drives.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context as _, bail};
use gpui_kit::{AnyWindowHandle, App, AssetSource, Task};
use gpui_pilot_host::{Launch as PilotLaunch, PilotApp};
use placemat_app::launch::{self, Launch};
use placemat_app::updates::{self, OtherWindows, Windows};
use placemat_core::update::InstallKind;

/// Names how the launch's updater sees this process: unset or empty runs it as from source,
/// `appimage` as an AppImage install at the stand-in, `appimage-beside-a-window` as the same
/// with another window open until a file named `others-closed` is in the launch's data dir.
pub const INSTALL_VAR: &str = "PLACEMAT_PILOT_INSTALL";

/// Names who draws the launch's questions: unset or empty leaves them to the host, whose `dialog`
/// tool answers them, and `own` draws the app's own question view, as the app does on Linux.
pub const QUESTION_VAR: &str = "PLACEMAT_PILOT_QUESTION";

/// The stand-in's placeholder bytes; never executed.
pub const STAND_IN: &[u8] = b"placemat pilot stand-in, never run\n";

/// The stand-in's file name inside the launch's data dir.
const STAND_IN_NAME: &str = "Placemat.AppImage";

/// The file inside the launch's data dir that closes the pretended other window.
const OTHERS_CLOSED: &str = "others-closed";

/// Placemat's own startup, run inside the host; the launch's size and scale come from the pilot.
pub struct Placemat;

impl PilotApp for Placemat {
    fn assets(&self) -> Option<Arc<dyn AssetSource>> {
        Some(Arc::new(placemat_app::ui::AppAssets))
    }

    fn init(&self, cx: &mut App) {
        placemat_app::theme::init_kit(cx);
        placemat_app::theme::install(cx);
        placemat_app::viewer::init(cx);
        // The updater starts in `open`, where the launch's data dir is known.
        placemat_app::app::on_quit(cx);
    }

    /// Opens the window as the app's own command line would, so `launch.args` name the board;
    /// a refused launch resolves to its error without opening anything.
    fn open(&self, launch: PilotLaunch, cx: &mut App) -> Task<anyhow::Result<AnyWindowHandle>> {
        match prepare(&launch, cx) {
            Ok(path) => placemat_app::app::start(cx, path),
            Err(e) => Task::ready(Err(e)),
        }
    }
}

/// Parses the launch's args, installs the question view if [`QUESTION_VAR`] asks for it, sets up
/// recovery and crash reports in the launch's data dir and starts the updater as [`INSTALL_VAR`]
/// names; the board path to open, or Err naming what was refused.
fn prepare(launch: &PilotLaunch, cx: &mut App) -> anyhow::Result<Option<PathBuf>> {
    let path = match launch::parse(launch.args.iter().map(Into::into))? {
        Launch::Open { path } => path,
        other => bail!("the pilot host only opens the window, not {other:?}"),
    };
    match parse_question(std::env::var_os(QUESTION_VAR).as_deref())? {
        PilotQuestion::Host => {}
        PilotQuestion::Own => placemat_app::question::install(cx),
    }
    // Each launch has its own folders, so none ever sees the user's copies or crash reports.
    placemat_app::recovery::init_in(cx, Some(launch.data_dir.join("recovery")));
    placemat_app::crash::offer::init_in(cx, Some(launch.data_dir.join("crashes")));
    // The updater starts before the window, so its sweep of leftovers runs before `Hello`.
    let windows: Arc<dyn Windows> = match parse_install(std::env::var_os(INSTALL_VAR).as_deref())? {
        PilotInstall::Source => {
            updates::init(cx);
            return Ok(path);
        }
        PilotInstall::AppImage => Arc::new(updates::SystemWindows),
        PilotInstall::AppImageBesideAWindow => Arc::new(AnotherWindow {
            closed: launch.data_dir.join(OTHERS_CLOSED),
        }),
    };
    let kind = stand_in(&launch.data_dir, &std::env::current_exe()?)?;
    updates::init_as(cx, kind, Arc::new(NoRelaunch), windows);
    Ok(path)
}

/// The install the launch's updater runs as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PilotInstall {
    Source,
    AppImage,
    AppImageBesideAWindow,
}

/// Reads [`INSTALL_VAR`]: unset or empty is `Source`, `appimage` is `AppImage` and
/// `appimage-beside-a-window` is `AppImageBesideAWindow`; any other value, or one that is not
/// UTF-8, errs naming the variable.
fn parse_install(value: Option<&OsStr>) -> anyhow::Result<PilotInstall> {
    let Some(value) = value else {
        return Ok(PilotInstall::Source);
    };
    match value.to_str() {
        Some("") => Ok(PilotInstall::Source),
        Some("appimage") => Ok(PilotInstall::AppImage),
        Some("appimage-beside-a-window") => Ok(PilotInstall::AppImageBesideAWindow),
        Some(other) => bail!(
            "{INSTALL_VAR}={other:?} is neither empty, \"appimage\" nor \"appimage-beside-a-window\""
        ),
        None => bail!("{INSTALL_VAR}={value:?} is not UTF-8"),
    }
}

/// Who draws the launch's questions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PilotQuestion {
    Host,
    Own,
}

/// Reads [`QUESTION_VAR`]: unset or empty is `Host` and `own` is `Own`; any other value, or one
/// that is not UTF-8, errs naming the variable.
fn parse_question(value: Option<&OsStr>) -> anyhow::Result<PilotQuestion> {
    let Some(value) = value else {
        return Ok(PilotQuestion::Host);
    };
    match value.to_str() {
        Some("") => Ok(PilotQuestion::Host),
        Some("own") => Ok(PilotQuestion::Own),
        Some(other) => bail!("{QUESTION_VAR}={other:?} is neither empty nor \"own\""),
        None => bail!("{QUESTION_VAR}={value:?} is not UTF-8"),
    }
}

/// Writes [`STAND_IN`] (mode 0644) at `<canonical data_dir>/Placemat.AppImage` and returns
/// the AppImage install of that path. Writes nothing and errs when `data_dir` cannot be
/// canonicalized, the target exists as a symlink or anything but a regular file, or the
/// target is `exe`; an existing regular file is overwritten.
fn stand_in(data_dir: &Path, exe: &Path) -> anyhow::Result<InstallKind> {
    let dir = std::fs::canonicalize(data_dir).with_context(|| {
        format!(
            "the pilot data dir {} cannot be resolved",
            data_dir.display()
        )
    })?;
    let target = dir.join(STAND_IN_NAME);
    // A symlink's own metadata is not a file, so a link planted here is refused, not followed.
    match std::fs::symlink_metadata(&target) {
        Ok(meta) if !meta.is_file() => {
            bail!("{} exists and is not a regular file", target.display())
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("cannot inspect {}", target.display())),
    }
    // Overwriting the running host would break it; an exe that cannot be resolved is not it.
    if std::fs::canonicalize(exe).is_ok_and(|exe| exe == target) {
        bail!("{} is the pilot host's own executable", target.display());
    }
    std::fs::write(&target, STAND_IN)
        .with_context(|| format!("cannot write {}", target.display()))?;
    // `write` keeps an existing file's mode, so the mode is set either way.
    std::fs::set_permissions(&target, std::os::unix::fs::PermissionsExt::from_mode(0o644))
        .with_context(|| format!("cannot set the mode of {}", target.display()))?;
    Ok(InstallKind::AppImage(target))
}

/// Relaunches nothing: both methods return Err.
struct NoRelaunch;

impl updates::Launcher for NoRelaunch {
    fn restart(&self, path: &Path, reopen: Option<&Path>) -> std::io::Result<()> {
        Err(std::io::Error::other(format!(
            "the pilot never relaunches {} with {reopen:?}",
            path.display()
        )))
    }

    fn start_installer(
        &self,
        program: &Path,
        _args: &[OsString],
        _reopen: Option<&Path>,
    ) -> std::io::Result<()> {
        Err(std::io::Error::other(format!(
            "the pilot never starts the installer {}",
            program.display()
        )))
    }
}

/// Another Placemat window, open until the file `closed` exists.
struct AnotherWindow {
    closed: PathBuf,
}

impl Windows for AnotherWindow {
    fn others(&self) -> OtherWindows {
        if self.closed.exists() {
            OtherWindows::None
        } else {
            OtherWindows::Some
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::path::{Path, PathBuf};

    use placemat_app::updates::Launcher as _;
    use placemat_core::update::InstallKind;

    use super::*;

    const NOT_THE_EXE: &str = "/nonexistent/placemat-pilot";

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    /// A fresh `<tmp>/data` dir and the target inside it.
    fn data_dir() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        std::fs::create_dir(&data).unwrap();
        let target = data.join(STAND_IN_NAME);
        (tmp, data, target)
    }

    #[test]
    fn stand_in_writes_a_0644_placeholder_at_the_canonical_target() {
        let (_tmp, data, _) = data_dir();
        let kind = stand_in(&data.join("..").join("data"), Path::new(NOT_THE_EXE)).unwrap();
        let target = std::fs::canonicalize(&data).unwrap().join(STAND_IN_NAME);
        assert_eq!(kind, InstallKind::AppImage(target.clone()));
        assert!(std::fs::symlink_metadata(&target).unwrap().is_file());
        assert_eq!(std::fs::read(&target).unwrap(), STAND_IN);
        assert_eq!(mode(&target), 0o644);
    }

    #[test]
    fn stand_in_overwrites_a_regular_file_left_by_a_kept_launch() {
        let (_tmp, data, target) = data_dir();
        std::fs::write(&target, b"installed artifact").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        stand_in(&data, Path::new(NOT_THE_EXE)).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), STAND_IN);
        assert_eq!(mode(&target), 0o644);
    }

    #[test]
    fn stand_in_refuses_a_symlink_and_leaves_its_target_alone() {
        let (tmp, data, target) = data_dir();
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::write(&elsewhere, b"keep").unwrap();
        symlink(&elsewhere, &target).unwrap();
        assert!(stand_in(&data, Path::new(NOT_THE_EXE)).is_err());
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"keep");
        assert!(
            std::fs::symlink_metadata(&target)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn stand_in_refuses_a_directory() {
        let (_tmp, data, target) = data_dir();
        std::fs::create_dir(&target).unwrap();
        assert!(stand_in(&data, Path::new(NOT_THE_EXE)).is_err());
        assert!(target.is_dir());
    }

    #[test]
    fn stand_in_refuses_the_host_executable_however_it_is_spelled() {
        let (_tmp, data, target) = data_dir();
        std::fs::write(&target, b"exe").unwrap();
        let exe = data.join("..").join("data").join(STAND_IN_NAME);
        assert!(stand_in(&data, &exe).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"exe");
    }

    #[test]
    fn stand_in_refuses_a_missing_data_dir() {
        let (tmp, _, _) = data_dir();
        assert!(stand_in(&tmp.path().join("missing"), Path::new(NOT_THE_EXE)).is_err());
    }

    #[test]
    fn the_install_variable_selects_the_updater() {
        assert_eq!(parse_install(None).unwrap(), PilotInstall::Source);
        assert_eq!(
            parse_install(Some(OsStr::new(""))).unwrap(),
            PilotInstall::Source
        );
        assert_eq!(
            parse_install(Some(OsStr::new("appimage"))).unwrap(),
            PilotInstall::AppImage
        );
        assert_eq!(
            parse_install(Some(OsStr::new("appimage-beside-a-window"))).unwrap(),
            PilotInstall::AppImageBesideAWindow
        );
    }

    #[test]
    fn another_window_is_open_until_the_file_appears() {
        let (_tmp, data, _) = data_dir();
        let window = AnotherWindow {
            closed: data.join(OTHERS_CLOSED),
        };
        assert_eq!(window.others(), OtherWindows::Some);
        std::fs::write(data.join("others-closed"), b"").unwrap();
        assert_eq!(window.others(), OtherWindows::None);
    }

    #[test]
    fn an_unknown_install_variable_fails_naming_the_value() {
        for bad in ["AppImage", "dmg", " appimage", "appimage-beside"] {
            let err = parse_install(Some(OsStr::new(bad)))
                .unwrap_err()
                .to_string();
            assert!(err.contains(&format!("{INSTALL_VAR}={bad:?}")), "{err}");
            assert!(err.contains("\"appimage-beside-a-window\""), "{err}");
        }
        let err = parse_install(Some(OsStr::from_bytes(b"\xffappimage")))
            .unwrap_err()
            .to_string();
        assert!(err.contains(INSTALL_VAR), "{err}");
    }

    #[test]
    fn no_relaunch_refuses_both_launches() {
        assert!(NoRelaunch.restart(Path::new("/bin/true"), None).is_err());
        assert!(
            NoRelaunch
                .start_installer(Path::new("/bin/true"), &[], None)
                .is_err()
        );
    }
}
