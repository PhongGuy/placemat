//! `install`: the refusal order, the re-hash, the AppImage swap, the NSIS hand-off, the bundle.

use crate::support::{leftovers, stage};
use placemat_core::update::{
    InstallError, InstallKind, Installed, Reason, Relaunch, Staged, install as install_since,
};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const NEW: &[u8] = b"new build";
#[cfg(unix)]
const NEWER: &[u8] = b"a newer build still";
const BAD: &[u8] = b"bad build";
const SETUP: &str = "placemat-update-99.0.0-setup.exe";

fn executable(dir: &Path, name: &str) -> PathBuf {
    let target = dir.join(name);
    std::fs::write(&target, b"old").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    target
}

/// Installs over an install that is still what it was at launch.
fn install(kind: &InstallKind, staged: Staged) -> Result<Relaunch, InstallError> {
    install_since(kind, staged, &Installed::look(kind))
}

#[cfg(unix)]
fn mode(p: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(p).unwrap().permissions().mode() & 0o7777
}

#[test]
fn install_swaps_the_appimage_and_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let target = executable(dir.path(), "Placemat.AppImage");
    let st = stage(dir.path(), "appimage", NEW);
    assert_eq!(
        install(&InstallKind::AppImage(target.clone()), st),
        Ok(Relaunch::Restart(target.clone()))
    );
    assert_eq!(std::fs::read(&target).unwrap(), NEW);
    #[cfg(unix)]
    assert_eq!(mode(&target), 0o755);
    assert_eq!(leftovers(dir.path()), ["Placemat.AppImage"]);
}

#[test]
fn install_hands_off_the_nsis_installer() {
    let dir = tempfile::tempdir().unwrap();
    let st = stage(dir.path(), "nsis", NEW);
    let program = dir.path().join(SETUP);
    let args = vec![OsString::from("/P")];
    assert_eq!(
        install(&InstallKind::WindowsNsis, st),
        Ok(Relaunch::Installer {
            program: program.clone(),
            args
        })
    );
    assert_eq!(std::fs::read(&program).unwrap(), NEW);
    assert_eq!(leftovers(dir.path()), [SETUP]);
}

#[test]
fn install_refuses_not_owned_before_format() {
    let dir = tempfile::tempdir().unwrap();
    for reason in [
        Reason::SystemPackage,
        Reason::SourceBuild,
        Reason::Translocated,
    ] {
        let st = stage(dir.path(), "appimage", NEW);
        assert_eq!(
            install(&InstallKind::NotOwned(reason), st),
            Err(InstallError::NotOwned(reason))
        );
        assert!(leftovers(dir.path()).is_empty(), "{reason:?}");
    }
}

#[test]
fn install_refuses_wrong_format() {
    let dir = tempfile::tempdir().unwrap();
    let target = executable(dir.path(), "Placemat.AppImage");
    let st = stage(dir.path(), "app", NEW);
    assert_eq!(
        install(&InstallKind::AppImage(target.clone()), st),
        Err(InstallError::WrongFormat)
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
    assert_eq!(leftovers(dir.path()), ["Placemat.AppImage"]);
    let st = stage(dir.path(), "appimage", NEW);
    assert_eq!(
        install(&InstallKind::WindowsNsis, st),
        Err(InstallError::WrongFormat)
    );
    assert_eq!(leftovers(dir.path()), ["Placemat.AppImage"]);
}

// The bytes change after the download verified them; each kind must notice before acting.
#[test]
fn install_rehashes_and_refuses_changed_file() {
    let dir = tempfile::tempdir().unwrap();
    let target = executable(dir.path(), "Placemat.AppImage");
    let st = stage(dir.path(), "appimage", NEW);
    std::fs::write(st.path(), BAD).unwrap();
    assert_eq!(
        install(&InstallKind::AppImage(target.clone()), st),
        Err(InstallError::HashMismatch)
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
    assert_eq!(leftovers(dir.path()), ["Placemat.AppImage"]);

    let dir = tempfile::tempdir().unwrap();
    let st = stage(dir.path(), "nsis", NEW);
    std::fs::write(st.path(), [NEW, b"!"].concat()).unwrap();
    assert_eq!(
        install(&InstallKind::WindowsNsis, st),
        Err(InstallError::HashMismatch)
    );
    assert!(
        leftovers(dir.path()).is_empty(),
        "{:?}",
        leftovers(dir.path())
    );

    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Placemat.app");
    std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
    std::fs::write(bundle.join("Contents/MacOS/placemat"), b"old exe").unwrap();
    let st = stage(dir.path(), "app", NEW);
    std::fs::write(st.path(), BAD).unwrap();
    assert_eq!(
        install(&InstallKind::MacApp(bundle.clone()), st),
        Err(InstallError::HashMismatch)
    );
    assert_eq!(
        std::fs::read(bundle.join("Contents/MacOS/placemat")).unwrap(),
        b"old exe"
    );
    assert_eq!(leftovers(dir.path()), ["Placemat.app"]);
}

// The link points at identical bytes, so only the lstat rule can refuse it.
#[cfg(unix)]
#[test]
fn install_refuses_symlinked_stage() {
    for format in ["appimage", "nsis"] {
        let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let target = executable(dir.path(), "Placemat.AppImage");
        let st = stage(dir.path(), format, NEW);
        let twin = outside.path().join("twin");
        std::fs::write(&twin, NEW).unwrap();
        std::fs::remove_file(st.path()).unwrap();
        std::os::unix::fs::symlink(&twin, st.path()).unwrap();
        let kind = match format {
            "appimage" => InstallKind::AppImage(target.clone()),
            _ => InstallKind::WindowsNsis,
        };
        let got = install(&kind, st);
        assert!(
            matches!(got, Err(InstallError::Io { .. })),
            "{format}: {got:?}"
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"old", "{format}");
        assert_eq!(
            std::fs::read(&twin).unwrap(),
            NEW,
            "{format}: the link was followed"
        );
        assert_eq!(leftovers(dir.path()), ["Placemat.AppImage"], "{format}");
    }
}

#[test]
fn install_refuses_stage_elsewhere() {
    let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let target = executable(dir.path(), "Placemat.AppImage");
    let st = stage(other.path(), "appimage", NEW);
    let got = install(&InstallKind::AppImage(target.clone()), st);
    assert!(matches!(got, Err(InstallError::Io { .. })), "{got:?}");
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
    assert!(
        leftovers(other.path()).is_empty(),
        "{:?}",
        leftovers(other.path())
    );
}

#[cfg(unix)]
#[test]
fn install_masks_special_bits() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let target = executable(dir.path(), "Placemat.AppImage");
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o7755)).unwrap();
    let st = stage(dir.path(), "appimage", NEW);
    install(&InstallKind::AppImage(target.clone()), st).unwrap();
    assert_eq!(mode(&target), 0o755);
}

// A non-empty directory where the AppImage belongs makes the rename fail with an I/O error.
#[cfg(unix)]
#[test]
fn install_failed_swap_keeps_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let blocked = dir.path().join("Placemat.AppImage");
    std::fs::create_dir_all(blocked.join("inside")).unwrap();
    let st = stage(dir.path(), "appimage", NEW);
    let got = install(&InstallKind::AppImage(blocked.clone()), st);
    assert!(matches!(got, Err(InstallError::Io { .. })), "{got:?}");
    assert!(blocked.join("inside").is_dir());
    assert_eq!(leftovers(dir.path()), ["Placemat.AppImage"]);
}

#[cfg(unix)]
#[test]
fn install_into_a_read_only_directory_is_not_writable() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let target = executable(dir.path(), "Placemat.AppImage");
    let st = stage(dir.path(), "appimage", NEW);
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
    let root = std::fs::write(dir.path().join("probe"), b"").is_ok();
    let got = (!root).then(|| install(&InstallKind::AppImage(target.clone()), st));
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    if let Some(got) = got {
        assert_eq!(
            got,
            Err(InstallError::NotWritable(dir.path().to_path_buf()))
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
    }
}

/// A bundle tarball holding `files` (name, body) in `Contents/MacOS`, each mode 0755.
#[cfg(unix)]
fn bundle_tarball(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write as _;
    let mut b = tar::Builder::new(Vec::new());
    for d in [
        "Placemat.app/",
        "Placemat.app/Contents/",
        "Placemat.app/Contents/MacOS/",
    ] {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Directory);
        h.set_mode(0o755);
        h.set_size(0);
        b.append_data(&mut h, d, std::io::empty()).unwrap();
    }
    for (name, body) in files {
        let mut h = tar::Header::new_gnu();
        h.set_mode(0o755);
        h.set_size(body.len() as u64);
        b.append_data(&mut h, format!("Placemat.app/Contents/MacOS/{name}"), *body)
            .unwrap();
    }
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&b.into_inner().unwrap()).unwrap();
    gz.finish().unwrap()
}

// The installed bundle is v0.2.0's, with the GUI at `placemat`; the tarball is the split one.
#[cfg(unix)]
#[test]
fn install_mac_app_swaps_in_a_bundle_holding_both_executables() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Placemat.app");
    let macos = bundle.join("Contents/MacOS");
    std::fs::create_dir_all(&macos).unwrap();
    std::fs::write(macos.join("placemat"), b"old gui").unwrap();
    let tarball = bundle_tarball(&[
        ("placemat-app", &b"new gui"[..]),
        ("placemat", &b"new cli"[..]),
    ]);
    let st = stage(dir.path(), "app", &tarball);
    assert_eq!(
        install(&InstallKind::MacApp(bundle.clone()), st),
        Ok(Relaunch::Restart(bundle.clone()))
    );
    assert_eq!(
        std::fs::read(macos.join("placemat-app")).unwrap(),
        b"new gui"
    );
    assert_eq!(std::fs::read(macos.join("placemat")).unwrap(), b"new cli");
    assert_eq!(mode(&macos.join("placemat-app")), 0o755);
    assert_eq!(leftovers(dir.path()), ["Placemat.app"]);
}

// Two windows start on the same version. The second to quit holds the older update.
#[cfg(unix)]
#[test]
fn an_appimage_another_window_updated_stays_and_still_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let target = executable(dir.path(), "Placemat.AppImage");
    let kind = InstallKind::AppImage(target.clone());
    let at_launch = Installed::look(&kind);
    let older = stage(dir.path(), "appimage", NEW);
    install_since(&kind, stage(dir.path(), "appimage", NEWER), &at_launch).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), NEWER);

    let got = install_since(&kind, older, &at_launch);
    assert_eq!(got, Ok(Relaunch::Restart(target.clone())));
    assert_eq!(std::fs::read(&target).unwrap(), NEWER);
    assert_eq!(leftovers(dir.path()), ["Placemat.AppImage"]);
}

#[cfg(unix)]
#[test]
fn a_bundle_another_window_updated_stays_and_still_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Placemat.app");
    let exe = bundle.join("Contents/MacOS/placemat");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, b"old").unwrap();
    let kind = InstallKind::MacApp(bundle.clone());
    let at_launch = Installed::look(&kind);
    let update = |body: &[u8]| stage(dir.path(), "app", &bundle_tarball(&[("placemat", body)]));
    let older = update(NEW);
    install_since(&kind, update(NEWER), &at_launch).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), NEWER);

    let got = install_since(&kind, older, &at_launch);
    assert_eq!(got, Ok(Relaunch::Restart(bundle.clone())));
    assert_eq!(std::fs::read(&exe).unwrap(), NEWER);
    assert_eq!(leftovers(dir.path()), ["Placemat.app"]);
}

// A file added at the top of the bundle moves the folder's own time, and is no update.
#[cfg(unix)]
#[test]
fn a_bundle_whose_folder_only_changed_is_updated() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Placemat.app");
    std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
    let kind = InstallKind::MacApp(bundle.clone());
    let at_launch = Installed::look(&kind);
    let old = std::time::SystemTime::UNIX_EPOCH;
    std::fs::write(bundle.join("Icon"), b"").unwrap();
    std::fs::File::open(&bundle)
        .unwrap()
        .set_modified(old)
        .unwrap();

    let st = stage(dir.path(), "app", &bundle_tarball(&[("placemat", NEW)]));
    install_since(&kind, st, &at_launch).unwrap();
    let exe = bundle.join("Contents/MacOS/placemat");
    assert_eq!(std::fs::read(exe).unwrap(), NEW);
}

// Whoever wrote over the file in place kept its inode, so its length must count too.
#[cfg(unix)]
#[test]
fn an_appimage_written_over_in_place_stays() {
    let dir = tempfile::tempdir().unwrap();
    let target = executable(dir.path(), "Placemat.AppImage");
    let kind = InstallKind::AppImage(target.clone());
    let at_launch = Installed::look(&kind);
    std::fs::write(&target, NEWER).unwrap();
    install_since(&kind, stage(dir.path(), "appimage", NEW), &at_launch).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), NEWER);
}

// Same file, same length: only the modification time tells that it was written over.
#[cfg(unix)]
#[test]
fn an_appimage_written_over_with_the_same_length_stays() {
    let dir = tempfile::tempdir().unwrap();
    let target = executable(dir.path(), "Placemat.AppImage");
    let kind = InstallKind::AppImage(target.clone());
    let at_launch = Installed::look(&kind);
    std::fs::write(&target, b"own").unwrap();
    std::fs::File::open(&target)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    install_since(&kind, stage(dir.path(), "appimage", NEW), &at_launch).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"own");
}

// Nothing is there to restart, so an install removed since launch must not pass for an update.
#[cfg(unix)]
#[test]
fn an_appimage_missing_at_quit_is_a_failed_install() {
    let dir = tempfile::tempdir().unwrap();
    let target = executable(dir.path(), "Placemat.AppImage");
    let kind = InstallKind::AppImage(target.clone());
    let at_launch = Installed::look(&kind);
    std::fs::remove_file(&target).unwrap();
    let got = install_since(&kind, stage(dir.path(), "appimage", NEW), &at_launch);
    assert!(matches!(got, Err(InstallError::Io { .. })), "{got:?}");
    assert!(leftovers(dir.path()).is_empty());
}

// A look that failed proves nothing, so the update goes in as it always has.
#[test]
fn an_install_that_could_not_be_looked_at_is_updated() {
    let dir = tempfile::tempdir().unwrap();
    let kind = InstallKind::AppImage(dir.path().join("Placemat.AppImage"));
    let at_launch = Installed::look(&kind);
    let target = executable(dir.path(), "Placemat.AppImage");
    install_since(&kind, stage(dir.path(), "appimage", NEW), &at_launch).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), NEW);
}
