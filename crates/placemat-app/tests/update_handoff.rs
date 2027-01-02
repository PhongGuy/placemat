//! A held update from one window to the next, over the real download, signature and files.

use std::ffi::OsString;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::path::Path;

use placemat_app::updates::{Offer, OtherWindows, QuitBy, QuitInstall, UpdateModel, install_from};
use placemat_core::update::{
    Available, Claim, InstallKind, Installed, Staged, UpdateConfig, check, download,
};

use crate::update_quit::{BODY, Call, FakeLauncher, Others, config, signed};

/// Answers each request with the body `routes` lists for its path, for as long as the test runs.
pub fn serve(listener: TcpListener, routes: Vec<(&'static str, Vec<u8>)>) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(&stream);
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            // The headers end at a line holding nothing but its line break.
            let mut header = String::new();
            while reader.read_line(&mut header).unwrap() > 2 {
                header.clear();
            }
            let path = request.split_whitespace().nth(1).unwrap();
            let (_, body) = routes.iter().find(|(p, _)| *p == path).unwrap();
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let answer = [head.as_bytes(), body].concat();
            (&stream).write_all(&answer).unwrap();
        }
    });
}

/// A window on Windows with 99.0.0 of the feed `cfg` reads downloaded into `dir`, and the claim to
/// hold until its quit.
fn downloaded(dir: &Path, cfg: &UpdateConfig) -> (UpdateModel<Available, Staged>, Claim) {
    let offer = check(cfg).unwrap().unwrap();
    let mut model = UpdateModel::new(InstallKind::WindowsNsis);
    let offer = Offer::new(offer.version().to_owned(), offer.format(), offer);
    model.checked(Ok(Some(offer)));
    let offer = model.start_download().unwrap();
    let claim = Claim::new(dir).unwrap();
    model.downloaded(Ok(download(&offer, &claim, |_, _| {}).unwrap()));
    (model, claim)
}

// The first window leaves it beside the second or, alone, because the session ended.
#[test]
fn an_update_one_window_leaves_is_installed_by_the_next_to_quit_alone() {
    let pair =
        minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (manifest, signature) = signed("99.0.0", &format!("{base}/artifact"), &pair);
    let routes = vec![
        ("/latest.json", manifest),
        ("/latest.json.sig", signature),
        ("/artifact", BODY.to_vec()),
    ];
    serve(listener, routes);
    let cfg = config(&format!("{base}/latest.json"), &pair);
    let looked = Installed::look(&InstallKind::WindowsNsis);
    for (by, others, left) in [
        (QuitBy::App, OtherWindows::Some, QuitInstall::Held),
        (QuitBy::System, OtherWindows::None, QuitInstall::Kept),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::default();
        let quit = |by, model: &mut _, others| {
            let staging = Some(dir.path().to_path_buf());
            install_from(
                by,
                staging,
                &cfg,
                model,
                &looked,
                &launcher,
                &Others(others),
            )
        };
        let (mut first, claim) = downloaded(dir.path(), &cfg);
        assert_eq!(quit(by, &mut first, others), left);
        assert!(launcher.calls.borrow().is_empty(), "something was launched");
        drop(claim);

        // The next window never heard of it. A session end leaves it where it is.
        let mut next = UpdateModel::<Available, Staged>::new(InstallKind::WindowsNsis);
        let got = quit(QuitBy::System, &mut next, OtherWindows::None);
        assert_eq!(got, QuitInstall::Nothing);
        let got = quit(QuitBy::App, &mut next, OtherWindows::None);
        assert_eq!(got, QuitInstall::Installed);
        let folder = dir.path().join("placemat-pending-99.0.0");
        let program = folder.join("placemat-update-99.0.0-setup.exe");
        assert_eq!(std::fs::read(&program).unwrap(), BODY);
        let calls = [Call::Installer(program, vec![OsString::from("/P")])];
        assert_eq!(*launcher.calls.borrow(), calls);
    }
}
