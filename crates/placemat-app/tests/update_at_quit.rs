//! The updater through GPUI's own quit: who ended the app, and what that quit installs.

use std::ffi::OsString;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui_kit::{
    Context, Empty, IntoElement, Modifiers, MouseButton, Render, TestAppContext, VisualTestContext,
    Window, point, px, test::TestWindowExt as _,
};
use placemat_app::updates::{
    self, Launcher, Offer, OtherWindows, QuitBy, UpdateModel, Updater, Windows, quit_by,
};
use placemat_core::update::{Available, Claim, InstallKind, Staged, UpdateConfig, check, download};

use crate::question_util::Asked;
use crate::ready;
use crate::recovery_util::{click, shapes};
use crate::update_handoff::serve;
use crate::update_launch::lock_files;
use crate::update_quit::{BODY, Others, config_for, signed_for};

/// What was started: the program, its arguments and the board it was given.
type Start = (PathBuf, Vec<OsString>, Option<PathBuf>);

#[derive(Default)]
struct Starts(Mutex<Vec<Start>>);

impl Starts {
    fn add(&self, path: &Path, args: &[OsString], reopen: Option<&Path>) -> std::io::Result<()> {
        let start = (path.into(), args.to_vec(), reopen.map(Into::into));
        self.0.lock().unwrap().push(start);
        Ok(())
    }

    fn all(&self) -> Vec<Start> {
        self.0.lock().unwrap().clone()
    }
}

impl Launcher for Starts {
    fn restart(&self, path: &Path, reopen: Option<&Path>) -> std::io::Result<()> {
        self.add(path, &[], reopen)
    }

    fn start_installer(
        &self,
        program: &Path,
        args: &[OsString],
        reopen: Option<&Path>,
    ) -> std::io::Result<()> {
        self.add(program, args, reopen)
    }
}

/// The notice of an install of `kind` offering `body` as the 99.0.0 of a local feed, and that
/// feed's config.
fn offered(kind: InstallKind, body: &[u8]) -> (UpdateModel<Available, Staged>, UpdateConfig) {
    let (target, format) = match kind {
        InstallKind::WindowsNsis => ("app-windows-x86_64", "nsis"),
        InstallKind::MacApp(_) => ("app-macos-aarch64", "app"),
        InstallKind::AppImage(_) | InstallKind::NotOwned(_) | _ => ("app-linux-x86_64", "appimage"),
    };
    let pair =
        minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let url = format!("{base}/artifact");
    let (manifest, signature) = signed_for(target, format, "99.0.0", &url, body, &pair);
    let routes = vec![
        ("/latest.json", manifest),
        ("/latest.json.sig", signature),
        ("/artifact", body.to_vec()),
    ];
    serve(listener, routes);
    let cfg = config_for(target, &format!("{base}/latest.json"), &pair);

    let mut model = UpdateModel::<Available, Staged>::new(kind);
    let offer = check(&cfg).unwrap().unwrap();
    let offer = Offer::new(offer.version().to_owned(), offer.format(), offer);
    model.checked(Ok(Some(offer)));
    (model, cfg)
}

/// Starts an updater showing `model` as the app does, keeping held updates in `dir`. Returns what
/// it starts.
fn updater(
    model: UpdateModel<Available, Staged>,
    cfg: UpdateConfig,
    dir: &Path,
    cx: &mut TestAppContext,
) -> Arc<Starts> {
    updater_beside(Arc::new(Others(OtherWindows::None)), model, cfg, dir, cx)
}

/// [`updater`], looking for other windows through `windows`.
fn updater_beside(
    windows: Arc<dyn Windows>,
    model: UpdateModel<Available, Staged>,
    cfg: UpdateConfig,
    dir: &Path,
    cx: &mut TestAppContext,
) -> Arc<Starts> {
    let starts = Arc::new(Starts::default());
    let launcher = Arc::<Starts>::clone(&starts);
    updater_with(windows, launcher, model, cfg, dir, cx);
    starts
}

/// [`updater_beside`], starting what it installs through `launcher`.
fn updater_with(
    windows: Arc<dyn Windows>,
    launcher: Arc<dyn Launcher>,
    model: UpdateModel<Available, Staged>,
    cfg: UpdateConfig,
    dir: &Path,
    cx: &mut TestAppContext,
) {
    let updater = Updater::new(model, cfg, Some(dir.into()), launcher, windows);
    cx.update(|cx| {
        cx.set_global(updater);
        placemat_app::app::on_quit(cx);
    });
}

/// An [`updater`] for `kind` with 99.0.0 downloaded into `dir`. Returns what it starts, and the
/// claim to hold until the quit.
fn downloaded(kind: InstallKind, dir: &Path, cx: &mut TestAppContext) -> (Arc<Starts>, Claim) {
    downloaded_as(BODY, kind, dir, cx)
}

/// [`downloaded`] with `body` as the update's file.
fn downloaded_as(
    body: &[u8],
    kind: InstallKind,
    dir: &Path,
    cx: &mut TestAppContext,
) -> (Arc<Starts>, Claim) {
    let (mut model, cfg) = offered(kind, body);
    let offer = model.start_download().unwrap();
    let claim = Claim::new(dir).unwrap();
    model.downloaded(Ok(download(&offer, &claim, |_, _| {}).unwrap()));
    (updater(model, cfg, dir, cx), claim)
}

/// An updater with 99.0.0 downloaded into `dir`, looking for other windows through `windows` and
/// starting its setup through `launcher`. Returns the claim to hold until the quit.
pub fn ready_to_restart(
    windows: Arc<dyn Windows>,
    launcher: Arc<dyn Launcher>,
    dir: &Path,
    cx: &mut TestAppContext,
) -> Claim {
    let (mut model, cfg) = offered(InstallKind::WindowsNsis, BODY);
    let offer = model.start_download().unwrap();
    let claim = Claim::new(dir).unwrap();
    model.downloaded(Ok(download(&offer, &claim, |_, _| {}).unwrap()));
    updater_with(windows, launcher, model, cfg, dir, cx);
    claim
}

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The app's own window with no board in it, once it is open.
fn main_window(cx: &mut TestAppContext) -> VisualTestContext {
    let opening = cx.update(|cx| {
        placemat_app::theme::init_kit(cx);
        placemat_app::theme::install(cx);
        placemat_app::viewer::init(cx);
        placemat_app::app::on_quit(cx);
        placemat_app::app::start(cx, None)
    });
    cx.run_until_parked();
    let window = ready(opening).unwrap();
    let window = VisualTestContext::from_window(window, cx);
    window.run_until_parked();
    window
}

#[gpui_kit::test]
fn a_quit_nobody_asked_for_is_the_systems(cx: &mut TestAppContext) {
    main_window(cx);
    assert_eq!(cx.read(quit_by), QuitBy::System);
    // GPUI runs this very call when the session ends, and drops the windows without closing them.
    cx.quit();
    assert_eq!(cx.read(quit_by), QuitBy::System);
}

#[gpui_kit::test]
fn the_quit_command_is_the_apps(cx: &mut TestAppContext) {
    let mut window = main_window(cx);
    window.simulate_keystrokes("secondary-q");
    assert_eq!(cx.read(quit_by), QuitBy::App);
}

#[gpui_kit::test]
fn a_quit_cancelled_at_the_save_prompt_leaves_no_mark(cx: &mut TestAppContext) {
    let mut window = main_window(cx);
    // A new board with one rectangle on it is unsaved, so quitting asks first.
    window.simulate_keystrokes("secondary-n r");
    let (from, to) = (point(px(300.), px(300.)), point(px(420.), px(380.)));
    window.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    window.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    window.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    window.simulate_keystrokes("secondary-q");
    assert!(
        cx.has_pending_prompt(),
        "an unsaved board asks before the quit"
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(cx.read(quit_by), QuitBy::System);
}

/// Brings up the app's own question about the unsaved board with `ask`. Escape must keep the app
/// and the board from any answer, and Return must save before the app goes.
fn escape_stays_and_return_saves(
    cx: &mut TestAppContext,
    asked: &mut Asked,
    ask: fn(&mut VisualTestContext),
) {
    cx.update(placemat_app::question::install);
    let before = asked.state();
    for keys in [&["escape"][..], &["tab", "escape"], &["enter"]] {
        ask(&mut asked.window);
        asked.window.run_until_parked();
        assert!(is_asking(&mut asked.window), "nothing asked");
        for key in keys {
            asked.window.update(|window, cx| {
                window.render_frame(cx);
                window.press(key, cx);
            });
        }
        asked.window.run_until_parked();
        if keys.ends_with(&["enter"]) {
            break;
        }
        assert!(!is_asking(&mut asked.window), "{keys:?}");
        assert_eq!(asked.state(), before, "{keys:?}");
        assert_eq!(cx.read(quit_by), QuitBy::System, "{keys:?}");
    }
    assert_eq!(cx.read(quit_by), QuitBy::App, "still open");
    assert_eq!(shapes(&asked.file), 2, "left without saving");
}

fn is_asking(window: &mut VisualTestContext) -> bool {
    window.update(|window, _| window.has_active_prompt())
}

#[gpui_kit::test]
fn a_restart_saves_on_return_and_is_called_off_by_escape(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let mut asked = Asked::unasked(cx);
    let (starts, _claim) = downloaded(InstallKind::WindowsNsis, dir.path(), cx);
    escape_stays_and_return_saves(cx, &mut asked, |window| click(window, "update-restart"));
    cx.quit();
    let started = starts.all();
    assert_eq!(started.len(), 1, "{started:?}");
    assert_eq!(started[0].2.as_ref(), Some(&asked.file));
}

#[gpui_kit::test]
fn a_quit_saves_on_return_and_is_called_off_by_escape(cx: &mut TestAppContext) {
    let mut asked = Asked::unasked(cx);
    cx.update(placemat_app::app::on_quit);
    escape_stays_and_return_saves(cx, &mut asked, |window| {
        window.simulate_keystrokes("secondary-q");
    });
}

#[gpui_kit::test]
fn a_close_saves_on_return_and_is_called_off_by_escape(cx: &mut TestAppContext) {
    let mut asked = Asked::unasked(cx);
    cx.update(placemat_app::app::on_quit);
    escape_stays_and_return_saves(cx, &mut asked, |window| {
        assert!(!window.simulate_close(), "closed without asking");
    });
}

#[gpui_kit::test]
fn closing_the_window_is_the_apps(cx: &mut TestAppContext) {
    let mut window = main_window(cx);
    assert!(window.simulate_close(), "a window with no board may close");
    window.update(|window, _| window.remove_window());
    assert_eq!(cx.read(quit_by), QuitBy::App);
}

#[gpui_kit::test]
fn only_closing_the_last_window_is_a_quit(cx: &mut TestAppContext) {
    cx.update(placemat_app::app::on_quit);
    let first = cx.add_window(|_, _| Blank);
    let last = cx.add_window(|_, _| Blank);
    first
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    assert_eq!(cx.read(quit_by), QuitBy::System);
    last.update(cx, |_, window, _| window.remove_window())
        .unwrap();
    assert_eq!(cx.read(quit_by), QuitBy::App);
}

#[gpui_kit::test]
fn a_restart_with_nothing_to_install_is_no_quit(cx: &mut TestAppContext) {
    assert!(!cx.update(|cx| updates::restart_now(cx, None)));
    assert_eq!(cx.read(quit_by), QuitBy::System);
}

#[gpui_kit::test]
fn install_stages_in_the_updaters_own_folder(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (model, cfg) = offered(InstallKind::WindowsNsis, BODY);
    updater(model, cfg, dir.path(), cx);
    cx.update(updates::start_install);
    assert_eq!(
        lock_files(dir.path()),
        1,
        "the claim went to another folder"
    );
}

/// Where a held 99.0.0 waits in `dir`.
fn pending(dir: &Path) -> PathBuf {
    dir.join("placemat-pending-99.0.0")
}

#[gpui_kit::test]
fn on_windows_a_session_end_keeps_the_update_and_starts_no_setup(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (starts, _claim) = downloaded(InstallKind::WindowsNsis, dir.path(), cx);
    cx.quit();
    assert_eq!(starts.all(), []);
    let kept = std::fs::read(pending(dir.path()).join("artifact.exe"));
    assert_eq!(kept.unwrap(), BODY);
}

#[gpui_kit::test]
fn on_windows_the_apps_own_quit_starts_the_setup(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (starts, _claim) = downloaded(InstallKind::WindowsNsis, dir.path(), cx);
    cx.update(updates::quit_app);
    cx.quit();
    let setup = dir.path().join("placemat-update-99.0.0-setup.exe");
    assert_eq!(starts.all(), [(setup, vec!["/P".into()], None)]);
}

#[gpui_kit::test]
fn on_windows_restart_now_starts_the_setup_with_the_board(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (starts, _claim) = downloaded(InstallKind::WindowsNsis, dir.path(), cx);
    let board = dir.path().join("a.board");
    assert!(cx.update(|cx| updates::restart_now(cx, Some(board.clone()))));
    assert_eq!(cx.read(quit_by), QuitBy::App);
    cx.quit();
    let setup = dir.path().join("placemat-update-99.0.0-setup.exe");
    let args = vec!["/P".into(), "/R".into()];
    assert_eq!(starts.all(), [(setup, args, Some(board))]);
}

#[cfg(unix)]
mod appimage {
    use super::*;

    const NEWER: &[u8] = b"what another window installed";

    fn appimage(dir: &Path) -> (PathBuf, InstallKind) {
        let target = dir.join("Placemat.AppImage");
        std::fs::write(&target, b"old").unwrap();
        (target.clone(), InstallKind::AppImage(target))
    }

    /// Replaces `target` as another window's update does.
    fn update_elsewhere(target: &Path) {
        let new = target.with_extension("new");
        std::fs::write(&new, NEWER).unwrap();
        std::fs::rename(&new, target).unwrap();
    }

    #[gpui_kit::test]
    fn a_quit_updates_an_install_nobody_replaced(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (target, kind) = appimage(dir.path());
        let (starts, _claim) = downloaded(kind, dir.path(), cx);
        cx.quit();
        assert_eq!(std::fs::read(&target).unwrap(), BODY);
        assert_eq!(starts.all(), []);
    }

    #[gpui_kit::test]
    fn a_quit_leaves_what_another_window_installed(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (target, kind) = appimage(dir.path());
        let (starts, _claim) = downloaded(kind, dir.path(), cx);
        update_elsewhere(&target);
        cx.quit();
        assert_eq!(std::fs::read(&target).unwrap(), NEWER);
        assert_eq!(starts.all(), []);
    }

    #[gpui_kit::test]
    fn restart_now_starts_what_another_window_installed_with_the_board(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (target, kind) = appimage(dir.path());
        let (starts, _claim) = downloaded(kind, dir.path(), cx);
        update_elsewhere(&target);
        let board = dir.path().join("a.board");
        cx.update(|cx| updates::restart_now(cx, Some(board.clone())));
        cx.quit();
        assert_eq!(std::fs::read(&target).unwrap(), NEWER);
        assert_eq!(starts.all(), [(target, vec![], Some(board))]);
    }
}

#[cfg(unix)]
mod mac_app {
    use std::io::Write as _;

    use super::*;

    const EXE: &str = "Contents/MacOS/placemat-app";
    const NEWER: &[u8] = b"what another window installed";

    /// Puts a bundle whose app is `exe` at `bundle`.
    fn write_bundle(bundle: &Path, exe: &[u8]) {
        let path = bundle.join(EXE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, exe).unwrap();
    }

    /// The update's file: a bundle whose app is `BODY`.
    fn tarball() -> Vec<u8> {
        let mut archive = tar::Builder::new(Vec::new());
        // The updater makes no folder that the archive does not list.
        for folder in ["", "Contents/", "Contents/MacOS/"] {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Directory);
            header.set_mode(0o755);
            header.set_size(0);
            let path = format!("Placemat.app/{folder}");
            archive
                .append_data(&mut header, path, std::io::empty())
                .unwrap();
        }
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o755);
        header.set_size(BODY.len() as u64);
        archive
            .append_data(&mut header, format!("Placemat.app/{EXE}"), BODY)
            .unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&archive.into_inner().unwrap()).unwrap();
        gz.finish().unwrap()
    }

    /// Restart now with a board, with or without another window's update in between. Whichever
    /// bundle ends up installed is started with the board.
    fn restart(replaced: bool, cx: &mut TestAppContext) -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("Placemat.app");
        write_bundle(&bundle, b"old");
        let kind = InstallKind::MacApp(bundle.clone());
        let (starts, _claim) = downloaded_as(&tarball(), kind, dir.path(), cx);
        if replaced {
            // The old bundle is kept beside it, so the new folder cannot be given its inode.
            std::fs::rename(&bundle, dir.path().join("aside")).unwrap();
            write_bundle(&bundle, NEWER);
        }
        let board = dir.path().join("a.board");
        cx.update(|cx| updates::restart_now(cx, Some(board.clone())));
        cx.quit();
        let started = [(bundle.clone(), vec![], Some(board))];
        assert_eq!(starts.all(), started, "the bundle starts with the board");
        std::fs::read(bundle.join(EXE)).unwrap()
    }

    #[gpui_kit::test]
    fn restart_now_updates_a_bundle_nobody_replaced(cx: &mut TestAppContext) {
        assert_eq!(restart(false, cx), BODY);
    }

    #[gpui_kit::test]
    fn restart_now_starts_the_bundle_another_window_installed(cx: &mut TestAppContext) {
        assert_eq!(restart(true, cx), NEWER);
    }
}
