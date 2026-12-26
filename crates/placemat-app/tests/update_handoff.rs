//! A held update from one window to the next, over the real download, signature and files.

use std::ffi::OsString;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;

use placemat_app::updates::{Offer, OtherWindows, QuitInstall, UpdateModel, install_from};
use placemat_core::update::{Available, Claim, InstallKind, Installed, Staged, check, download};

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

#[test]
fn an_update_held_by_one_window_is_installed_by_the_last() {
    let dir = tempfile::tempdir().unwrap();
    let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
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
    let staging = || Some(dir.path().to_path_buf());
    let launcher = FakeLauncher::default();
    let installed = Installed::look(&InstallKind::WindowsNsis);

    // The first window downloads the update and quits beside the second.
    let offer = check(&cfg).unwrap().unwrap();
    let mut first = UpdateModel::<Available, Staged>::new(InstallKind::WindowsNsis);
    let offer = Offer::new(offer.version().to_owned(), offer.format(), offer);
    first.checked(Ok(Some(offer)));
    let offer = first.start_download().unwrap();
    let claim = Claim::new(dir.path()).unwrap();
    first.downloaded(Ok(download(&offer, &claim, |_, _| {}).unwrap()));
    let beside = Others(OtherWindows::Some);
    let got = install_from(staging(), &cfg, &mut first, &installed, &launcher, &beside);
    assert_eq!(got, QuitInstall::Held);
    assert!(launcher.calls.borrow().is_empty(), "something was launched");
    drop(claim);

    // The second never heard of it, and is the last to quit.
    let mut last = UpdateModel::<Available, Staged>::new(InstallKind::WindowsNsis);
    let alone = Others(OtherWindows::None);
    let got = install_from(staging(), &cfg, &mut last, &installed, &launcher, &alone);
    assert_eq!(got, QuitInstall::Installed);
    let folder = dir.path().join("placemat-pending-99.0.0");
    let program = folder.join("placemat-update-99.0.0-setup.exe");
    assert_eq!(std::fs::read(&program).unwrap(), BODY);
    let calls = [Call::Installer(program, vec![OsString::from("/P")])];
    assert_eq!(*launcher.calls.borrow(), calls);
}
