//! The updater through GPUI's own quit: what it installs and what it starts.

use std::ffi::OsString;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui_kit::TestAppContext;
use placemat_app::updates::{self, Launcher, Offer, OtherWindows, UpdateModel, Updater};
use placemat_core::update::{Available, Claim, InstallKind, Staged, check, download};

use crate::update_handoff::serve;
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

/// Starts an updater for `kind` as the app does, keeping held updates in `dir`, with 99.0.0
/// downloaded there. Returns what it starts, and the claim to hold until the quit.
fn downloaded(kind: InstallKind, dir: &Path, cx: &mut TestAppContext) -> (Arc<Starts>, Claim) {
    let (target, format) = if kind == InstallKind::WindowsNsis {
        ("app-windows-x86_64", "nsis")
    } else {
        ("app-linux-x86_64", "appimage")
    };
    let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let url = format!("{base}/artifact");
    let (manifest, signature) = signed_for(target, format, "99.0.0", &url, &pair);
    let routes = vec![
        ("/latest.json", manifest),
        ("/latest.json.sig", signature),
        ("/artifact", BODY.to_vec()),
    ];
    serve(listener, routes);
    let cfg = config_for(target, &format!("{base}/latest.json"), &pair);

    let mut model = UpdateModel::<Available, Staged>::new(kind);
    let offer = check(&cfg).unwrap().unwrap();
    let offer = Offer::new(offer.version().to_owned(), offer.format(), offer);
    model.checked(Ok(Some(offer)));
    let offer = model.start_download().unwrap();
    let claim = Claim::new(dir).unwrap();
    model.downloaded(Ok(download(&offer, &claim, |_, _| {}).unwrap()));

    let starts = Arc::new(Starts::default());
    let alone = Arc::new(Others(OtherWindows::None));
    let launcher = Arc::<Starts>::clone(&starts);
    let updater = Updater::new(model, cfg, Some(dir.into()), launcher, alone);
    cx.update(|cx| {
        cx.set_global(updater);
        placemat_app::app::on_quit(cx);
    });
    (starts, claim)
}

#[gpui_kit::test]
fn on_windows_restart_now_starts_the_setup_with_the_board(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (starts, _claim) = downloaded(InstallKind::WindowsNsis, dir.path(), cx);
    let board = dir.path().join("a.board");
    cx.update(|cx| updates::restart_now(cx, Some(board.clone())));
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
