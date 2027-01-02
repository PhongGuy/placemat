//! The install at the quit counts as a write that a crash waits for. Here and not among the app's
//! other tests, since those save boards meanwhile and the count is the whole process's.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use placemat_app::updates::{
    self, OtherWindows, SystemLauncher, UpdateModel, Updater, Windows, mark_quit,
};
use placemat_core::update::{Available, InstallKind, Staged, build_config_with};
use placemat_core::writes::in_flight;

use crate::child::{note, play};
use crate::start::app;

/// The look for other windows, which is inside the quit's install: notes how many writes are
/// counted then, and panics from the second look on.
struct Looks {
    dir: PathBuf,
    looked: AtomicBool,
}

impl Windows for Looks {
    fn others(&self) -> OtherWindows {
        note(&self.dir, &format!("during: {}", in_flight()));
        assert!(!self.looked.swap(true, Ordering::SeqCst), "a planted panic");
        OtherWindows::Some
    }
}

pub fn quits_twice(dir: &Path) {
    let at = dir.to_path_buf();
    // An update another window left, or the quit would have nothing to look for.
    std::fs::create_dir(dir.join("placemat-pending-99.0.0")).unwrap();
    let setup = move |cx: &mut gpui_kit::App| {
        let pair = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)
            .unwrap();
        let key = STANDARD.encode(pair.pk.to_box().unwrap().to_string());
        let feed = Some("http://127.0.0.1:9/latest.json");
        let target = Some("app-windows-x86_64");
        let cfg = build_config_with(false, None, feed, Some(&key), "", "1.0.0", target).unwrap();
        let model = UpdateModel::<Available, Staged>::new(InstallKind::WindowsNsis);
        let windows = Arc::new(Looks {
            dir: at.clone(),
            looked: AtomicBool::new(false),
        });
        let folder = Some(at.clone());
        let launcher = Arc::new(SystemLauncher);
        cx.set_global(Updater::new(model, cfg, folder, launcher, windows));
        mark_quit(cx);
        for _ in 0..2 {
            let quit = catch_unwind(AssertUnwindSafe(|| updates::quit(cx)));
            note(&at, &format!("after: {}, {}", in_flight(), quit.is_ok()));
        }
    };
    app(dir, setup, async |cx| cx.update(|cx| cx.quit()));
}

pub fn an_install_at_the_quit_counts_as_a_write() {
    let ended = play("update::quits_twice");
    assert!(ended.status.success(), "{}", ended.status);
    let want = [
        "during: 1",
        "after: 0, true",
        "during: 1",
        "after: 0, false",
    ];
    assert_eq!(ended.notes[..4], want, "another count");
}
