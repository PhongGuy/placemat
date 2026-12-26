//! `install`: the refusal order, the re-hash, the AppImage swap, the NSIS hand-off, the bundle.

use crate::support::{leftovers, stage};
use placemat_core::update::{InstallError, InstallKind, Reason, Relaunch, install};
#[cfg(target_os = "linux")]
use placemat_core::update::{Os, install_kind, staging_dir};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const NEW: &[u8] = b"new build";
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

// A link named `placemat` makes the image the command line, so an update must leave the link and
// change the file it points at, even when `$APPIMAGE` names the link.
#[cfg(target_os = "linux")]
#[test]
fn install_through_a_link_replaces_the_image_and_keeps_the_link() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (apps, bin, mount) = (root.join("apps"), root.join("bin"), root.join("mount"));
    for dir in [&apps, &bin, &mount] {
        std::fs::create_dir(dir).unwrap();
    }
    let image = executable(&apps, "placemat_x86_64.AppImage");
    let exe = executable(&mount, "placemat-app");
    let link = bin.join("placemat");
    std::os::unix::fs::symlink(&image, &link).unwrap();

    let named = link.canonicalize().unwrap();
    let kind = install_kind(Os::Linux, true, &exe, Some(&named), Some(&mount));
    assert_eq!(kind, InstallKind::AppImage(image.clone()));
    let st = stage(&staging_dir(&kind).unwrap(), "appimage", NEW);
    assert_eq!(install(&kind, st), Ok(Relaunch::Restart(image.clone())));

    assert_eq!(std::fs::read_link(&link).unwrap(), image);
    assert_eq!(std::fs::read(&link).unwrap(), NEW);
    assert_eq!(mode(&image), 0o755);
    assert_eq!(leftovers(&apps), ["placemat_x86_64.AppImage"]);
    assert_eq!(leftovers(&bin), ["placemat"]);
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
