//! Installing at quit: synchronous, only with a staged update, and relaunching only for
//! Restart now after a successful install.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use placemat_app::updates::{
    Handoff, Launcher, NoHandoff, Notice, Offer, OtherWindows, QuitInstall, StagedHandoff,
    UpdateModel, Windows, ask_restart, handoff_for, install_at_quit, installer_command,
    keep_for_later, relaunch_command,
};
use placemat_core::launch::REOPEN_VAR;
use placemat_core::update::{
    Format, InstallError, InstallKind, Os, Relaunch, UpdateConfig, build_config_with,
};
use sha2::Digest as _;

type Model = UpdateModel<&'static str, &'static str>;

#[derive(Debug, PartialEq, Eq)]
pub enum Call {
    Restart(PathBuf),
    Installer(PathBuf, Vec<OsString>),
}

#[derive(Default)]
pub struct FakeLauncher {
    pub calls: RefCell<Vec<Call>>,
    /// The board each call was given, in the order of `calls`.
    pub reopens: RefCell<Vec<Option<PathBuf>>>,
    fail: bool,
    /// Programs that do not start.
    refuses: Vec<&'static str>,
}

impl Launcher for FakeLauncher {
    fn restart(&self, path: &Path, reopen: Option<&Path>) -> std::io::Result<()> {
        self.reopens
            .borrow_mut()
            .push(reopen.map(Path::to_path_buf));
        self.calls
            .borrow_mut()
            .push(Call::Restart(path.to_path_buf()));
        if self.fail {
            return Err(std::io::Error::other("no shell"));
        }
        Ok(())
    }

    fn start_installer(
        &self,
        program: &Path,
        args: &[OsString],
        reopen: Option<&Path>,
    ) -> std::io::Result<()> {
        self.reopens
            .borrow_mut()
            .push(reopen.map(Path::to_path_buf));
        let call = Call::Installer(program.to_path_buf(), args.to_vec());
        self.calls.borrow_mut().push(call);
        if self.refuses.iter().any(|p| Path::new(p) == program) {
            return Err(std::io::Error::other("cannot start"));
        }
        Ok(())
    }
}

pub struct Others(pub OtherWindows);

impl Windows for Others {
    fn others(&self) -> OtherWindows {
        self.0
    }
}

/// Records holds; `left` are pending updates from other windows.
#[derive(Default)]
struct Left {
    left: RefCell<Vec<&'static str>>,
    held: RefCell<Vec<&'static str>>,
    discarded: RefCell<Vec<&'static str>>,
    refuses: bool,
}

impl Handoff<&'static str> for Left {
    fn waiting(&self) -> bool {
        !self.left.borrow().is_empty()
    }
    fn hold(&self, staged: &'static str) -> Result<(), InstallError> {
        if self.refuses {
            return Err(InstallError::HashMismatch);
        }
        self.held.borrow_mut().push(staged);
        self.left.borrow_mut().push(staged);
        Ok(())
    }
    fn candidates(&self, own: Option<&'static str>) -> Vec<&'static str> {
        self.left.borrow_mut().drain(..).chain(own).collect()
    }
    fn discard(&self, staged: &'static str) {
        self.discarded.borrow_mut().push(staged);
    }
}

/// Answers each look with the next entry.
struct Looks(RefCell<Vec<OtherWindows>>);
impl Windows for Looks {
    fn others(&self) -> OtherWindows {
        self.0.borrow_mut().remove(0)
    }
}

fn setup(name: &str) -> Result<Relaunch, InstallError> {
    Ok(Relaunch::Installer {
        program: PathBuf::from(name),
        args: vec![OsString::from("/P")],
    })
}

const TARGET: &str = "/opt/Placemat.AppImage";

fn appimage() -> InstallKind {
    InstallKind::AppImage(PathBuf::from(TARGET))
}

/// The board that is open when Restart now is pressed: an absolute path on every system.
fn board() -> PathBuf {
    std::path::absolute("my boards/a.board").unwrap()
}

/// A model holding a staged 1.2.0 for `kind`, offered as `format`, with Restart now pressed
/// when `restart`.
fn staged(kind: InstallKind, format: Format, restart: bool) -> Model {
    let mut m = Model::new(kind);
    m.checked(Ok(Some(Offer::new("1.2.0", format, "artifact"))));
    assert!(
        m.start_download().is_some(),
        "the fixture's kind accepts its format"
    );
    m.downloaded(Ok("staged-file"));
    if restart {
        assert!(m.restart_now(Some(board())), "a staged model restarts");
    }
    m
}

fn restarts() -> Result<Relaunch, InstallError> {
    Ok(Relaunch::Restart(PathBuf::from(TARGET)))
}

#[test]
fn quit_installs_synchronously_when_staged() {
    let mut m = staged(appimage(), Format::AppImage, false);
    let ran = Cell::new(false);
    let launcher = FakeLauncher::default();
    let install = |kind: &InstallKind, s: &str| {
        assert_eq!(kind, &appimage());
        assert_eq!(s, "staged-file");
        ran.set(true);
        restarts()
    };
    let got = install_at_quit(
        Some(&mut m),
        install,
        &launcher,
        &Others(OtherWindows::None),
        &NoHandoff,
    );
    assert!(ran.get(), "the install ran before install_at_quit returned");
    assert_eq!(got, QuitInstall::Installed);
    assert!(m.take_armed().is_none(), "the install is consumed");
}

#[test]
fn quit_without_staged_does_nothing() {
    let mut fresh = Model::new(appimage());
    let mut offered = Model::new(appimage());
    offered.checked(Ok(Some(Offer::new("1.2.0", Format::AppImage, "artifact"))));
    let mut downloading = Model::new(appimage());
    downloading.checked(Ok(Some(Offer::new("1.2.0", Format::AppImage, "artifact"))));
    assert!(
        downloading.start_download().is_some(),
        "an offered release downloads"
    );
    let launcher = FakeLauncher::default();
    for m in [&mut fresh, &mut offered, &mut downloading] {
        let got = install_at_quit(
            Some(m),
            |_, _| panic!("nothing is staged"),
            &launcher,
            &Others(OtherWindows::None),
            &NoHandoff,
        );
        assert_eq!(got, QuitInstall::Nothing);
    }
    assert!(launcher.calls.borrow().is_empty(), "something was launched");
}

#[test]
fn quit_without_global_does_nothing() {
    let launcher = FakeLauncher::default();
    let got = install_at_quit(
        None::<&mut Model>,
        |_, _| panic!("no updater"),
        &launcher,
        &Others(OtherWindows::None),
        &NoHandoff,
    );
    assert_eq!(got, QuitInstall::Nothing);
    assert!(launcher.calls.borrow().is_empty(), "something was launched");
}

#[test]
fn quit_relaunches_only_on_restart_and_success() {
    for restart in [false, true] {
        let mut m = staged(appimage(), Format::AppImage, restart);
        let launcher = FakeLauncher::default();
        let got = install_at_quit(
            Some(&mut m),
            |_, _| restarts(),
            &launcher,
            &Others(OtherWindows::None),
            &NoHandoff,
        );
        assert_eq!(got, QuitInstall::Installed);
        let want = if restart {
            vec![Call::Restart(PathBuf::from(TARGET))]
        } else {
            vec![]
        };
        assert_eq!(*launcher.calls.borrow(), want, "restart = {restart}");
    }
}

#[test]
fn quit_install_failure_launches_nothing() {
    let mut m = staged(appimage(), Format::AppImage, true);
    let launcher = FakeLauncher::default();
    let got = install_at_quit(
        Some(&mut m),
        |_, _| Err(InstallError::HashMismatch),
        &launcher,
        &Others(OtherWindows::None),
        &NoHandoff,
    );
    assert_eq!(
        got,
        QuitInstall::InstallFailed(InstallError::HashMismatch.to_string())
    );
    assert!(
        launcher.calls.borrow().is_empty(),
        "a failed install launched"
    );
}

#[test]
fn a_failed_relaunch_is_reported_after_the_install() {
    let mut m = staged(appimage(), Format::AppImage, true);
    let launcher = FakeLauncher {
        fail: true,
        ..FakeLauncher::default()
    };
    let got = install_at_quit(
        Some(&mut m),
        |_, _| restarts(),
        &launcher,
        &Others(OtherWindows::None),
        &NoHandoff,
    );
    assert!(matches!(got, QuitInstall::RelaunchFailed(_)), "{got:?}");
    assert_eq!(
        *launcher.calls.borrow(),
        vec![Call::Restart(PathBuf::from(TARGET))]
    );
}

#[test]
fn nsis_restart_appends_r_plain_quit_does_not() {
    let program = PathBuf::from(r"C:\Temp\placemat-update-1.2.0-setup.exe");
    for (restart, want) in [(false, vec!["/P"]), (true, vec!["/P", "/R"])] {
        let mut m = staged(InstallKind::WindowsNsis, Format::Nsis, restart);
        let launcher = FakeLauncher::default();
        let p = program.clone();
        let install = move |_: &InstallKind, _: &str| {
            Ok(Relaunch::Installer {
                program: p.clone(),
                args: vec![OsString::from("/P")],
            })
        };
        assert_eq!(
            install_at_quit(
                Some(&mut m),
                install,
                &launcher,
                &Others(OtherWindows::None),
                &NoHandoff,
            ),
            QuitInstall::Installed
        );
        let want = want.into_iter().map(OsString::from).collect();
        let calls = vec![Call::Installer(program.clone(), want)];
        assert_eq!(*launcher.calls.borrow(), calls, "restart = {restart}");
    }
}

#[test]
fn only_a_restart_passes_the_board_on() {
    // A plain quit relaunches no AppImage at all, and starts the Windows setup without a board.
    for (kind, format, restart, want) in [
        (appimage(), Format::AppImage, false, vec![]),
        (appimage(), Format::AppImage, true, vec![Some(board())]),
        (InstallKind::WindowsNsis, Format::Nsis, false, vec![None]),
        (
            InstallKind::WindowsNsis,
            Format::Nsis,
            true,
            vec![Some(board())],
        ),
    ] {
        let case = format!("{kind:?}, restart = {restart}");
        let mut m = staged(kind, format, restart);
        let launcher = FakeLauncher::default();
        let install = |kind: &InstallKind, _: &str| {
            if *kind == InstallKind::WindowsNsis {
                setup("setup.exe")
            } else {
                restarts()
            }
        };
        let alone = Others(OtherWindows::None);
        let got = install_at_quit(Some(&mut m), install, &launcher, &alone, &NoHandoff);
        assert_eq!(got, QuitInstall::Installed, "{case}");
        assert_eq!(*launcher.reopens.borrow(), want, "{case}");
    }
}

#[test]
fn a_restart_without_a_saved_board_passes_none_on() {
    let mut m = staged(InstallKind::WindowsNsis, Format::Nsis, false);
    let alone = Others(OtherWindows::None);
    assert!(ask_restart(&mut m, &alone, None));
    let launcher = FakeLauncher::default();
    install_at_quit(Some(&mut m), |_, s| setup(s), &launcher, &alone, &NoHandoff);
    assert_eq!(*launcher.reopens.borrow(), [None]);
}

#[test]
fn every_setup_a_restart_tries_gets_the_board() {
    let mut m = staged(InstallKind::WindowsNsis, Format::Nsis, true);
    let left = left(&["from another"]);
    let launcher = FakeLauncher {
        refuses: vec!["from another"],
        ..FakeLauncher::default()
    };
    let alone = Others(OtherWindows::None);
    let got = install_at_quit(Some(&mut m), |_, s| setup(s), &launcher, &alone, &left);
    assert_eq!(got, QuitInstall::Installed);
    assert_eq!(launcher.calls.borrow().len(), 2);
    assert_eq!(*launcher.reopens.borrow(), [Some(board()), Some(board())]);
}

#[test]
fn a_held_update_does_not_keep_the_board() {
    let mut m = staged(InstallKind::WindowsNsis, Format::Nsis, true);
    let left = Left::default();
    let launcher = FakeLauncher::default();
    let beside = Others(OtherWindows::Some);
    let got = install_at_quit(Some(&mut m), |_, s| setup(s), &launcher, &beside, &left);
    assert_eq!(got, QuitInstall::Held);
    assert!(launcher.reopens.borrow().is_empty());
    // The last window installs it by a plain quit, which knows nothing of that board.
    assert_eq!(
        quit(&left, &launcher, OtherWindows::None),
        QuitInstall::Installed
    );
    assert_eq!(*launcher.reopens.borrow(), [None]);
}

#[test]
fn a_refused_restart_then_a_plain_quit_passes_no_board_on() {
    let mut m = staged(InstallKind::WindowsNsis, Format::Nsis, false);
    let beside = Others(OtherWindows::Some);
    assert!(!ask_restart(&mut m, &beside, Some(board())));
    let launcher = FakeLauncher::default();
    let alone = Others(OtherWindows::None);
    install_at_quit(Some(&mut m), |_, s| setup(s), &launcher, &alone, &NoHandoff);
    assert_eq!(*launcher.reopens.borrow(), [None]);
}

#[test]
fn an_update_is_held_while_another_window_is_open() {
    for restart in [false, true] {
        let mut m = staged(InstallKind::WindowsNsis, Format::Nsis, restart);
        let launcher = FakeLauncher::default();
        let left = Left::default();
        let got = install_at_quit(
            Some(&mut m),
            |_, _| panic!("a held update was installed"),
            &launcher,
            &Others(OtherWindows::Some),
            &left,
        );
        assert_eq!(got, QuitInstall::Held);
        assert!(launcher.calls.borrow().is_empty(), "something was launched");
        assert_eq!(*left.held.borrow(), ["staged-file"]);
    }
}

// The installer looks again itself, so a listing that failed must not block updates for good.
#[test]
fn an_unknown_answer_installs() {
    let mut m = staged(appimage(), Format::AppImage, false);
    let launcher = FakeLauncher::default();
    let windows = Others(OtherWindows::Unknown);
    let got = install_at_quit(
        Some(&mut m),
        |_, _| restarts(),
        &launcher,
        &windows,
        &NoHandoff,
    );
    assert_eq!(got, QuitInstall::Installed);
}

#[test]
fn a_quit_with_nothing_staged_does_not_look_for_windows() {
    struct Never;
    impl Windows for Never {
        fn others(&self) -> OtherWindows {
            panic!("looked for windows")
        }
    }
    let mut m = Model::new(InstallKind::WindowsNsis);
    let got = install_at_quit(
        Some(&mut m),
        |_, _| panic!("nothing is staged"),
        &FakeLauncher::default(),
        &Never,
        &NoHandoff,
    );
    assert_eq!(got, QuitInstall::Nothing);
}

// The refusal must come before the relaunch is recorded: nothing takes that record back.
#[test]
fn a_refused_restart_then_a_plain_quit_does_not_relaunch() {
    let mut m = staged(appimage(), Format::AppImage, false);
    let refused = ask_restart(&mut m, &Others(OtherWindows::Some), Some(board()));
    assert!(!refused);
    assert_eq!(m.notice(), Some(Notice::OthersOpen("1.2.0")));
    let launcher = FakeLauncher::default();
    let windows = Others(OtherWindows::None);
    let got = install_at_quit(
        Some(&mut m),
        |_, _| restarts(),
        &launcher,
        &windows,
        &NoHandoff,
    );
    assert_eq!(got, QuitInstall::Installed);
    assert!(
        launcher.calls.borrow().is_empty(),
        "a plain quit relaunched"
    );
}

#[test]
fn a_restart_goes_ahead_once_no_other_window_is_known() {
    for answer in [OtherWindows::None, OtherWindows::Unknown] {
        let mut m = staged(appimage(), Format::AppImage, false);
        assert!(!ask_restart(&mut m, &Others(OtherWindows::Some), None));
        assert!(ask_restart(&mut m, &Others(answer), None), "{answer:?}");
        assert_eq!(m.notice(), Some(Notice::Ready("1.2.0")), "{answer:?}");
        assert!(m.take_armed().is_some_and(|a| a.restart), "{answer:?}");
    }
}

#[test]
fn the_last_window_installs_what_another_left() {
    let mut m = Model::new(InstallKind::WindowsNsis);
    let left = Left {
        left: RefCell::new(vec!["from another"]),
        ..Left::default()
    };
    let launcher = FakeLauncher::default();
    let looks = Looks(RefCell::new(vec![OtherWindows::None]));
    let got = install_at_quit(Some(&mut m), |_, s| setup(s), &launcher, &looks, &left);
    assert_eq!(got, QuitInstall::Installed);
    assert_eq!(
        *launcher.calls.borrow(),
        [Call::Installer(
            PathBuf::from("from another"),
            vec![OsString::from("/P")]
        )]
    );
}

#[test]
fn the_other_window_closing_during_the_hold_installs_the_held_update_once() {
    // This window's own restart still counts after the hold, so its board goes with the setup.
    for (restart, args, reopen) in [
        (false, vec!["/P"], None),
        (true, vec!["/P", "/R"], Some(board())),
    ] {
        let mut m = staged(InstallKind::WindowsNsis, Format::Nsis, restart);
        let left = Left::default();
        let launcher = FakeLauncher::default();
        let looks = Looks(RefCell::new(vec![OtherWindows::Some, OtherWindows::None]));
        let got = install_at_quit(Some(&mut m), |_, s| setup(s), &launcher, &looks, &left);
        assert_eq!(got, QuitInstall::Installed, "restart = {restart}");
        assert_eq!(*left.held.borrow(), ["staged-file"], "restart = {restart}");
        assert_eq!(launcher.calls.borrow().len(), 1, "restart = {restart}");
        let args = args.into_iter().map(OsString::from).collect();
        let call = Call::Installer(PathBuf::from("staged-file"), args);
        assert_eq!(*launcher.calls.borrow(), [call], "restart = {restart}");
        assert_eq!(*launcher.reopens.borrow(), [reopen], "restart = {restart}");
    }
}

// The update is safe on disk by then, and a window was open a moment before.
#[test]
fn a_failed_look_after_the_hold_leaves_the_update_held() {
    let mut m = staged(InstallKind::WindowsNsis, Format::Nsis, false);
    let left = Left::default();
    let launcher = FakeLauncher::default();
    let looks = Looks(RefCell::new(vec![
        OtherWindows::Some,
        OtherWindows::Unknown,
    ]));
    let got = install_at_quit(Some(&mut m), |_, s| setup(s), &launcher, &looks, &left);
    assert_eq!(got, QuitInstall::Held);
    assert_eq!(*left.held.borrow(), ["staged-file"]);
    assert!(launcher.calls.borrow().is_empty(), "something was launched");
}

#[test]
fn a_candidate_that_fails_gives_way_to_the_next() {
    let mut m = staged(InstallKind::WindowsNsis, Format::Nsis, true);
    let left = Left {
        left: RefCell::new(vec!["damaged"]),
        ..Left::default()
    };
    let launcher = FakeLauncher::default();
    let looks = Looks(RefCell::new(vec![OtherWindows::None]));
    let install = |_: &InstallKind, s: &'static str| match s {
        "damaged" => Err(InstallError::HashMismatch),
        good => setup(good),
    };
    let got = install_at_quit(Some(&mut m), install, &launcher, &looks, &left);
    assert_eq!(got, QuitInstall::Installed);
    let args = vec![OsString::from("/P"), OsString::from("/R")];
    assert_eq!(
        *launcher.calls.borrow(),
        [Call::Installer(PathBuf::from("staged-file"), args)]
    );
}

#[test]
fn a_hold_that_fails_is_reported_and_starts_nothing() {
    let mut m = staged(InstallKind::WindowsNsis, Format::Nsis, false);
    let left = Left {
        refuses: true,
        ..Left::default()
    };
    let launcher = FakeLauncher::default();
    let looks = Looks(RefCell::new(vec![OtherWindows::Some]));
    let got = install_at_quit(
        Some(&mut m),
        |_, _| panic!("installed"),
        &launcher,
        &looks,
        &left,
    );
    assert_eq!(
        got,
        QuitInstall::HoldFailed(InstallError::HashMismatch.to_string())
    );
    assert!(launcher.calls.borrow().is_empty());
}

fn quit(left: &Left, launcher: &FakeLauncher, look: OtherWindows) -> QuitInstall {
    let mut m = Model::new(InstallKind::WindowsNsis);
    let looks = Looks(RefCell::new(vec![look]));
    install_at_quit(Some(&mut m), |_, s| setup(s), launcher, &looks, left)
}

fn left(names: &[&'static str]) -> Left {
    Left {
        left: RefCell::new(names.to_vec()),
        ..Left::default()
    }
}

#[test]
fn a_setup_that_does_not_start_gives_way_and_the_rest_are_discarded() {
    let left = left(&["first", "second", "third"]);
    let launcher = FakeLauncher {
        refuses: vec!["first"],
        ..FakeLauncher::default()
    };
    assert_eq!(
        quit(&left, &launcher, OtherWindows::None),
        QuitInstall::Installed
    );
    assert_eq!(launcher.calls.borrow().len(), 2, "first, then second");
    assert_eq!(*left.discarded.borrow(), ["third"]);
}

#[test]
fn when_every_candidate_fails_the_last_failure_is_the_answer() {
    let left = left(&["first", "second"]);
    let launcher = FakeLauncher {
        refuses: vec!["first", "second"],
        ..FakeLauncher::default()
    };
    let got = quit(&left, &launcher, OtherWindows::None);
    assert_eq!(got, QuitInstall::RelaunchFailed("cannot start".into()));
}

#[test]
fn nothing_that_verifies_is_nothing_to_install() {
    /// Something waits, but none of it may be installed.
    struct Junk;
    impl Handoff<&'static str> for Junk {
        fn waiting(&self) -> bool {
            true
        }
        fn hold(&self, _: &'static str) -> Result<(), InstallError> {
            panic!("held")
        }
        fn candidates(&self, _: Option<&'static str>) -> Vec<&'static str> {
            Vec::new()
        }
        fn discard(&self, _: &'static str) {
            panic!("discarded")
        }
    }
    let mut m = Model::new(InstallKind::WindowsNsis);
    let looks = Looks(RefCell::new(vec![OtherWindows::None]));
    let launcher = FakeLauncher::default();
    let got = install_at_quit(
        Some(&mut m),
        |_, _| panic!("installed"),
        &launcher,
        &looks,
        &Junk,
    );
    assert_eq!(got, QuitInstall::Nothing);
}

#[test]
fn a_window_without_an_update_leaves_the_waiting_one_alone() {
    let left = left(&["from another"]);
    let launcher = FakeLauncher::default();
    assert_eq!(
        quit(&left, &launcher, OtherWindows::Some),
        QuitInstall::Held
    );
    assert!(left.held.borrow().is_empty());
    assert_eq!(*left.left.borrow(), ["from another"]);
    assert!(launcher.calls.borrow().is_empty());
}

#[test]
fn a_kept_update_waits_and_nothing_starts() {
    for restart in [false, true] {
        let mut m = staged(InstallKind::WindowsNsis, Format::Nsis, restart);
        let left = Left::default();
        assert_eq!(keep_for_later(&mut m, &left), QuitInstall::Kept);
        assert_eq!(*left.held.borrow(), ["staged-file"]);
        assert!(m.take_armed().is_none(), "kept once");
        // The next plain quit installs it, and knows nothing of an earlier restart.
        let launcher = FakeLauncher::default();
        let got = quit(&left, &launcher, OtherWindows::None);
        assert_eq!(got, QuitInstall::Installed);
        let call = Call::Installer("staged-file".into(), vec!["/P".into()]);
        assert_eq!(*launcher.calls.borrow(), [call]);
        assert_eq!(*launcher.reopens.borrow(), [None]);
    }
}

#[test]
fn keeping_reports_a_failure_and_ignores_having_nothing() {
    let mut m = staged(InstallKind::WindowsNsis, Format::Nsis, false);
    let left = Left {
        refuses: true,
        ..Left::default()
    };
    let why = InstallError::HashMismatch.to_string();
    assert_eq!(keep_for_later(&mut m, &left), QuitInstall::HoldFailed(why));
    let mut m = Model::new(InstallKind::WindowsNsis);
    assert_eq!(keep_for_later(&mut m, &left), QuitInstall::Nothing);
}

/// A well-formed public key line, with nothing signed by it here.
const KEY_LINE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDQwNzg2RTk3RUEyNjRCQzUKUldURlN5YnFsMjU0UUNFdy9pcDlBaWEyaGQ5WFd2L0tsckE2KzhQd0RFa0ZVMTJaVTllbDhMVngK";

#[test]
fn only_a_windows_install_leaves_its_update_for_another_window() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("placemat-pending-99.0.0")).unwrap();
    let feed = Some("http://127.0.0.1:1/latest.json");
    let target = Some("app-windows-x86_64");
    let cfg = build_config_with(false, None, feed, Some(KEY_LINE), "", "1.0.0", target).unwrap();
    let waits = |kind| handoff_for(&kind, dir.path().to_path_buf(), &cfg).waiting();
    assert!(waits(InstallKind::WindowsNsis));
    assert!(!waits(appimage()));
}

/// What the updates of the tests over real files hold.
pub const BODY: &[u8] = b"a setup program";

/// The configuration of a 1.0.0 on Windows that reads `feed` and trusts `pair`.
pub fn config(feed: &str, pair: &minisign::KeyPair) -> UpdateConfig {
    config_for("app-windows-x86_64", feed, pair)
}

/// The configuration of a 1.0.0 for the manifest's `target` that reads `feed` and trusts `pair`.
pub fn config_for(target: &str, feed: &str, pair: &minisign::KeyPair) -> UpdateConfig {
    let key = STANDARD.encode(pair.pk.to_box().unwrap().to_string());
    let (feed, key, target) = (Some(feed), Some(&*key), Some(target));
    build_config_with(false, None, feed, key, "", "1.0.0", target).unwrap()
}

/// A manifest offering `BODY` at `url` as the setup of `version`, and its signature by `pair`.
pub fn signed(version: &str, url: &str, pair: &minisign::KeyPair) -> (Vec<u8>, Vec<u8>) {
    signed_for("app-windows-x86_64", "nsis", version, url, BODY, pair)
}

/// A manifest offering `body` at `url` as `version` for `target`, packaged as `format`, and its
/// signature by `pair`.
pub fn signed_for(
    target: &str,
    format: &str,
    version: &str,
    url: &str,
    body: &[u8],
    pair: &minisign::KeyPair,
) -> (Vec<u8>, Vec<u8>) {
    let manifest = format!(
        r#"{{"version":"{version}","targets":{{"{target}":{{"url":"{url}","format":"{format}","size":{},"sha256":"{}"}}}}}}"#,
        body.len(),
        hex::encode(sha2::Sha256::digest(body))
    );
    let signature =
        minisign::sign(Some(&pair.pk), &pair.sk, manifest.as_bytes(), None, None).unwrap();
    let signature = STANDARD.encode(signature.to_string());
    (manifest.into_bytes(), signature.into_bytes())
}

#[test]
fn a_discarded_update_leaves_no_folder_for_a_later_window() {
    let pair =
        minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519).unwrap();
    let cfg = config("http://127.0.0.1:1/latest.json", &pair);
    let dir = tempfile::tempdir().unwrap();
    let folder = |version: &str| dir.path().join(format!("placemat-pending-{version}"));
    for version in ["2.0.0", "3.0.0"] {
        let (manifest, signature) = signed(version, "http://127.0.0.1:1/a", &pair);
        std::fs::create_dir(folder(version)).unwrap();
        for (name, bytes) in [
            ("artifact.exe", BODY.to_vec()),
            ("latest.json", manifest),
            ("latest.json.sig", signature),
        ] {
            std::fs::write(folder(version).join(name), bytes).unwrap();
        }
    }
    let handoff = StagedHandoff::new(dir.path().to_path_buf(), cfg);
    let older = handoff.candidates(None).pop().unwrap();
    assert_eq!(older.version(), "2.0.0");
    handoff.discard(older);
    assert!(!folder("2.0.0").exists());
    assert!(folder("3.0.0").join("artifact.exe").exists());
}

#[test]
fn relaunch_scripts_are_exact() {
    let wait = "i=0; n=$2; while [ \"$i\" -lt \"$n\" ] && kill -0 \"$0\" 2>/dev/null; \
                do sleep 0.1; i=$((i+1)); done; ";
    let close = "exec 3<&- 4<&- 5<&- 6<&- 7<&- 8<&- 9<&-; ";
    let linux = format!("{close}{wait}cd -- \"$3\" 2>/dev/null || cd /; exec \"$1\" ${{4+\"$4\"}}");
    let macos = format!("{wait}exec /usr/bin/open -n \"$1\" ${{3+--args \"$3\"}}");
    let folder = Path::new("/home/u/repo");
    let half_minute = Duration::from_secs(30);
    let with = |os, reopen: Option<&Path>| {
        relaunch_command(Path::new(TARGET), 4242, os, half_minute, folder, reopen)
    };
    let command = |os| with(os, None);
    let args = |c: &std::process::Command| -> Vec<OsString> {
        assert_eq!(c.get_program(), "/bin/sh");
        c.get_args().map(OsString::from).collect()
    };

    let c = command(Os::Linux).expect("a Linux relaunch");
    let want = ["-c", &linux, "4242", TARGET, "300", "/home/u/repo"];
    assert_eq!(args(&c), want.map(OsString::from));
    assert_eq!(c.get_current_dir(), Some(Path::new("/")));

    let c = command(Os::Macos).expect("a macOS relaunch");
    let want = ["-c", &macos, "4242", TARGET, "300"];
    assert_eq!(args(&c), want.map(OsString::from));
    assert_eq!(c.get_current_dir(), None);

    assert!(command(Os::Windows).is_none(), "NSIS relaunches on Windows");

    // The board is one more argument after the others, never part of the script, and a path
    // that could be read as an option is left out.
    let board = board();
    for os in [Os::Linux, Os::Macos] {
        let without = args(&command(os).unwrap());
        let passed = args(&with(os, Some(&board)).unwrap());
        let (last, before) = passed.split_last().unwrap();
        assert_eq!((last, before), (&board.clone().into(), &*without), "{os:?}");
        for relative in ["", "a.board", "--help", "-n"] {
            let got = with(os, Some(Path::new(relative))).unwrap();
            assert_eq!(args(&got), without, "{os:?} {relative:?}");
        }
    }
}

/// The relaunch script run for real, with a stand-in app that writes down what it was given.
#[cfg(target_os = "linux")]
mod relaunch {
    use super::*;
    use placemat_app::updates::SystemLauncher;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    use std::process::Command;
    use std::time::Instant;

    // Moved into place whole, so a reader never sees half a report. Only builtins run before
    // the descriptors are read.
    const APP: &str = r#"#!/bin/sh
exec >"${0%/*}/part"
for fd in 3 9; do if [ -e "/proc/$$/fd/$fd" ]; then echo "fd $fd open"; fi; done
echo "folder $(pwd -P)"
for name in APPDIR APPIMAGE OWD LISTED; do
  eval "if [ -n \"\${$name+set}\" ]; then echo \"$name=\$$name\"; fi"
done
for arg do printf 'arg %s\n' "$arg"; done
mv "${0%/*}/part" "${0%/*}/report"
"#;

    /// A folder with the stand-in app in it, and the canonical path of that folder.
    fn stand_in() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let app = root.join("app");
        // A child writes it: a file this process holds open for writing is passed on to whatever
        // another test starts just then, and Linux refuses to run a file someone can write to.
        let written = Command::new("/bin/sh")
            .args(["-c", "printf %s \"$2\" > \"$1\" && chmod 755 \"$1\"", "sh"])
            .arg(&app)
            .arg(APP)
            .status()
            .unwrap();
        assert!(written.success(), "the stand-in app was not written");
        (dir, root)
    }

    /// The pid of a process that has exited.
    fn gone() -> u32 {
        let mut child = Command::new("true").spawn().unwrap();
        child.wait().unwrap();
        child.id()
    }

    /// Runs `inner` from a shell holding descriptors 3 and 9 open, as the AppImage runtime
    /// leaves its pipe, and returns what the stand-in app in `root` reported.
    fn run_holding(inner: &Command, root: &Path) -> String {
        let mut outer = Command::new("/bin/sh");
        outer
            .args(["-c", "exec 3</dev/null 9</dev/null; exec \"$@\"", "sh"])
            .arg(inner.get_program())
            .args(inner.get_args())
            .env_remove("APPDIR")
            .env_remove("APPIMAGE")
            .env_remove("OWD");
        if let Some(dir) = inner.get_current_dir() {
            outer.current_dir(dir);
        }
        let status = outer.status().unwrap();
        assert!(status.success(), "{status}");
        std::fs::read_to_string(root.join("report")).unwrap()
    }

    #[test]
    fn the_new_app_gets_the_folder_and_no_inherited_descriptor() {
        let (_dir, root) = stand_in();
        let app = root.join("app");
        let folder = root.join("-a \"quoted\" $HOME folder");
        std::fs::create_dir(&folder).unwrap();

        let mut direct = Command::new(&app);
        direct.current_dir(&folder);
        let here = format!("folder {}\n", folder.display());
        let held = format!("fd 3 open\nfd 9 open\n{here}");
        assert_eq!(run_holding(&direct, &root), held, "the check sees both");

        let wait = Duration::from_secs(30);
        let relaunch = relaunch_command(&app, gone(), Os::Linux, wait, &folder, None).unwrap();
        assert_eq!(run_holding(&relaunch, &root), here);
    }

    #[test]
    fn the_new_app_starts_when_the_folder_is_gone() {
        let (_dir, root) = stand_in();
        let folder = root.join("gone");
        let wait = Duration::from_secs(30);
        let relaunch =
            relaunch_command(&root.join("app"), gone(), Os::Linux, wait, &folder, None).unwrap();
        assert_eq!(run_holding(&relaunch, &root), "folder /\n");
    }

    /// A board in `root` whose name a shell would split, expand or run, with a byte that is not
    /// UTF-8.
    fn odd_board(root: &Path) -> PathBuf {
        let name = b"-n  \"q\" 'q' $(touch ran) `touch ran` $HOME * ;\n&\xff.board";
        root.join(OsStr::from_bytes(name))
    }

    /// The bytes of `parts`, joined.
    fn bytes(parts: &[&OsStr]) -> Vec<u8> {
        parts.iter().flat_map(|p| p.as_bytes()).copied().collect()
    }

    #[test]
    fn the_new_app_gets_the_board_as_one_untouched_argument() {
        let (_dir, root) = stand_in();
        let board = odd_board(&root);
        let (app, wait) = (root.join("app"), Duration::from_secs(30));
        let relaunch = relaunch_command(&app, gone(), Os::Linux, wait, &root, Some(&board));
        let mut relaunch = relaunch.unwrap();
        for name in ["APPDIR", "APPIMAGE", "OWD"] {
            relaunch.env_remove(name);
        }
        assert!(relaunch.status().unwrap().success());
        let (n, folder, arg) = (OsStr::new("\n"), OsStr::new("folder "), OsStr::new("arg "));
        let want = bytes(&[folder, root.as_os_str(), n, arg, board.as_os_str(), n]);
        assert_eq!(std::fs::read(root.join("report")).unwrap(), want);
        assert!(!root.join("ran").exists(), "the name was run");
    }

    // macOS's `open` is replaced by the stand-in, so its arguments show here; the real one runs
    // in `open_delivery`, on macOS only.
    #[test]
    fn open_gets_the_board_after_args_and_nothing_extra_without_one() {
        let (_dir, root) = stand_in();
        let board = odd_board(&root);
        let bundle = Path::new("/Applications/My Placemat.app");
        let (n, arg) = (OsStr::new("\n"), OsStr::new("arg "));
        let (new, args) = (OsStr::new("arg -n\n"), OsStr::new("arg --args\n"));
        let alone = bytes(&[new, arg, bundle.as_os_str(), n]);
        let with_board = [alone.clone(), bytes(&[args, arg, board.as_os_str(), n])].concat();
        for (reopen, want) in [(None, alone), (Some(&*board), with_board)] {
            let wait = Duration::from_secs(30);
            let folder = Path::new("/");
            let relaunch = relaunch_command(bundle, gone(), Os::Macos, wait, folder, reopen);
            let relaunch = relaunch.unwrap();
            let given: Vec<OsString> = relaunch.get_args().map(OsString::from).collect();
            let script = given[1].to_str().unwrap();
            assert_eq!(script.matches("/usr/bin/open").count(), 1);
            let script = script.replace("/usr/bin/open", root.join("app").to_str().unwrap());
            let status = Command::new("/bin/sh")
                .arg("-c")
                .arg(script)
                .args(&given[2..])
                .status();
            assert!(status.unwrap().success());
            let report = std::fs::read(root.join("report")).unwrap();
            // What comes before is the folder and variables of this test's own process.
            let first = report.windows(4).position(|w| w == b"arg ").unwrap();
            assert_eq!(&report[first..], want, "{reopen:?}");
        }
    }

    // A pid that never exits (or was reused) must not keep the new version from starting.
    #[test]
    fn the_new_app_starts_when_the_wait_runs_out() {
        let (_dir, root) = stand_in();
        let mut alive = Command::new("sleep").arg("30").spawn().unwrap();
        let wait = Duration::from_millis(300);
        let relaunch =
            relaunch_command(&root.join("app"), alive.id(), Os::Linux, wait, &root, None);
        let started = Instant::now();
        let status = relaunch.unwrap().status();
        let waited = started.elapsed();
        alive.kill().unwrap();
        alive.wait().unwrap();
        assert!(status.unwrap().success());
        assert!(root.join("report").exists(), "the app never ran");
        assert!(waited >= wait, "{waited:?}");
        assert!(waited < Duration::from_secs(10), "not bounded: {waited:?}");
    }

    #[test]
    fn the_launcher_starts_the_setup_with_the_board() {
        let dir = tempfile::tempdir().unwrap();
        let (part, out) = (dir.path().join("part"), dir.path().join("out"));
        let board = odd_board(dir.path());
        let script = "printf %s \"$PLACEMAT_REOPEN\" > \"$0\" && mv \"$0\" \"$1\"";
        let args = ["-c".into(), script.into(), part.into(), out.clone().into()];
        SystemLauncher
            .start_installer(Path::new("/bin/sh"), &args, Some(&board))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !out.exists() {
            assert!(Instant::now() < deadline, "the setup never started");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(std::fs::read(&out).unwrap(), board.as_os_str().as_bytes());
    }

    const TARGET_VAR: &str = "PLACEMAT_TEST_RELAUNCH";
    const BOARD_VAR: &str = "PLACEMAT_TEST_RELAUNCH_BOARD";

    /// The old app of the test below, which runs this one from its stand-in image.
    #[test]
    #[ignore = "started by launcher_leaves_the_image_it_runs_from"]
    fn old_app() {
        if let Some(target) = std::env::var_os(TARGET_VAR) {
            let board = std::env::var_os(BOARD_VAR).map(PathBuf::from);
            SystemLauncher
                .restart(Path::new(&target), board.as_deref())
                .unwrap();
        }
    }

    #[test]
    fn launcher_leaves_the_image_it_runs_from() {
        let (_dir, root) = stand_in();
        let repo = root.join("repo");
        std::fs::create_dir(&repo).unwrap();
        let exe = std::fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
        // Beside the test program, so the image can hold it as a link rather than a copy.
        let image = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
        let usr = image.path().join("usr");
        std::fs::create_dir(&usr).unwrap();
        std::fs::hard_link(&exe, usr.join("old-app")).unwrap();
        let report = root.join("report");
        let board = root.join("a b.board");
        let arg = format!("arg {}\n", board.display());

        // The same program beneath its own $APPDIR, then beneath another AppImage's.
        let listed = format!("{}/lib:/b:/a", usr.display());
        for (appdir, want) in [
            (
                image.path(),
                format!("folder {}\nLISTED=/b:/a\n{arg}", repo.display()),
            ),
            (
                &*repo,
                format!(
                    "folder {}\nAPPDIR={}\nAPPIMAGE=/x.AppImage\nOWD={}\nLISTED={listed}\n{arg}",
                    usr.display(),
                    repo.display(),
                    repo.display(),
                ),
            ),
        ] {
            let status = Command::new(usr.join("old-app"))
                .args(["--exact", "update_quit::relaunch::old_app", "--ignored"])
                .current_dir(&usr)
                .env("APPDIR", appdir)
                .env("APPIMAGE", "/x.AppImage")
                .env("OWD", &repo)
                .env("LISTED", &listed)
                .env(TARGET_VAR, root.join("app"))
                .env(BOARD_VAR, &board)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "{status}");
            let deadline = Instant::now() + Duration::from_secs(20);
            while !report.exists() {
                assert!(Instant::now() < deadline, "the new app never started");
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(std::fs::read_to_string(&report).unwrap(), want);
            std::fs::remove_file(&report).unwrap();
        }
    }
}

#[test]
fn installer_command_runs_the_program_with_its_args() {
    let program = Path::new(r"C:\Temp\placemat-update-1.2.0-setup.exe");
    let args = [OsString::from("/P"), OsString::from("/R")];
    let c = installer_command(program, &args, None);
    assert_eq!(c.get_program(), program.as_os_str());
    let got: Vec<_> = c.get_args().collect();
    assert_eq!(got, ["/P", "/R"]);
}

#[test]
fn the_setup_gets_the_board_in_its_environment_or_the_variable_removed() {
    let reopen = |reopen: Option<&Path>| {
        let c = installer_command(Path::new("setup.exe"), &["/P".into(), "/R".into()], reopen);
        assert_eq!(c.get_args().collect::<Vec<_>>(), ["/P", "/R"], "{reopen:?}");
        let vars = c.get_envs();
        vars.map(|(name, value)| (name.to_owned(), value.map(OsString::from)))
            .collect::<Vec<_>>()
    };
    let name = OsString::from(REOPEN_VAR);
    let board = board();
    let set = [(name.clone(), Some(board.clone().into_os_string()))];
    assert_eq!(reopen(Some(&board)), set);
    // Removed, not left alone: this process may hold the one from the last update.
    let removed = [(name, None)];
    assert_eq!(reopen(None), removed);
    for relative in ["", "a.board", "--help"] {
        assert_eq!(reopen(Some(Path::new(relative))), removed, "{relative:?}");
    }
}

/// `open` run for real on a small bundle that writes its arguments down.
#[cfg(target_os = "macos")]
mod open_delivery {
    use super::*;
    use std::process::Command;
    use std::time::Instant;

    // It stays open for a while, so the second start meets a running copy. A compiled program,
    // because a script in a bundle can make an Apple silicon Mac ask for Rosetta.
    const APP: &str = r#"
fn main() {
    let exe = std::env::current_exe().unwrap();
    let root = exe.ancestors().nth(4).unwrap();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    std::fs::write(root.join("part"), format!("{:?}", args)).unwrap();
    std::fs::rename(root.join("part"), root.join("report")).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(20));
}
"#;
    const PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>stand-in</string>
<key>CFBundleIdentifier</key><string>dev.placemat.stand-in</string>
<key>CFBundleName</key><string>Stand In</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSUIElement</key><true/>
</dict></plist>
"#;

    /// Relaunches `bundle` with `reopen` and returns the arguments it reports in `root`.
    fn relaunched(bundle: &Path, root: &Path, reopen: Option<&Path>) -> String {
        let mut gone = Command::new("true").spawn().unwrap();
        gone.wait().unwrap();
        let (wait, folder) = (Duration::from_secs(30), Path::new("/"));
        let relaunch = relaunch_command(bundle, gone.id(), Os::Macos, wait, folder, reopen);
        let out = relaunch.unwrap().output().unwrap();
        let report = root.join("report");
        let deadline = Instant::now() + Duration::from_secs(30);
        while !report.exists() {
            assert!(
                Instant::now() < deadline,
                "the bundle never started: {out:?}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let args = std::fs::read_to_string(&report).unwrap();
        std::fs::remove_file(&report).unwrap();
        args
    }

    #[test]
    fn a_bundle_gets_the_board_even_while_another_copy_runs() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let bundle = root.join("Stand In.app");
        let programs = bundle.join("Contents/MacOS");
        std::fs::create_dir_all(&programs).unwrap();
        std::fs::write(bundle.join("Contents/Info.plist"), PLIST).unwrap();
        std::fs::write(root.join("app.rs"), APP).unwrap();
        let built = Command::new("rustc")
            .arg("-o")
            .args([programs.join("stand-in"), root.join("app.rs")])
            .status();
        assert!(built.unwrap().success(), "the stand-in did not compile");

        assert_eq!(relaunched(&bundle, &root, None), "[]");
        let board = root.join("-n  \"q\" $(touch ran) \u{f8}.board");
        let want = format!("{:?}", [board.as_os_str()]);
        assert_eq!(relaunched(&bundle, &root, Some(&board)), want);
    }
}

// The installer must not hold the app's terminal: all three standard streams are null.
// The shell's own fds ($$) are read before anything is redirected, so the probe holds
// whatever order the shell applies redirects and execs in.
#[cfg(target_os = "linux")]
#[test]
fn installer_command_starts_with_null_stdio() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("fds");
    let args = [
        OsString::from("-c"),
        OsString::from(
            "fds=$(readlink /proc/$$/fd/0 /proc/$$/fd/1 /proc/$$/fd/2); \
             printf '%s\\n' \"$fds\" > \"$0\"",
        ),
        out.clone().into_os_string(),
    ];
    let status = installer_command(Path::new("/bin/sh"), &args, None)
        .spawn()
        .unwrap()
        .wait()
        .unwrap();
    assert!(status.success(), "{status}");
    let fds = std::fs::read_to_string(&out).unwrap();
    let lines: Vec<_> = fds.lines().collect();
    assert_eq!(lines, ["/dev/null"; 3], "{fds:?}");
}
