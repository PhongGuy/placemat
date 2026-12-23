//! `install_kind`, `accepts` and `staging_dir`: pure tables, every OS judged on this host.

use placemat_core::update::{
    Format, InstallError, InstallKind as K, Os, Reason as R, install_kind, staging_dir,
};
use std::path::{Path, PathBuf};

const MAC_APP: &str = "/Applications/Placemat.app/Contents/MacOS/placemat";
const MOUNT: &str = "/tmp/.mount_PlAbc/usr/bin/placemat";
const APPIMAGE: Option<&str> = Some("/home/u/Apps/Placemat.AppImage");

/// `$APPIMAGE` and `$APPDIR`.
type Env = (Option<&'static str>, Option<&'static str>);
/// What the AppImage runtime sets for `MOUNT`.
const IMAGE: Env = (APPIMAGE, Some("/tmp/.mount_PlAbc"));
const UNSET: Env = (None, None);

#[test]
fn install_kind_table() {
    use Os::{Linux, Macos, Windows};
    let p = PathBuf::from;
    let rows: Vec<(Os, bool, &str, Env, K)> = vec![
        // Not a release build: never owned, whatever the layout.
        (Linux, false, MOUNT, IMAGE, K::NotOwned(R::SourceBuild)),
        (
            Linux,
            false,
            "/usr/bin/placemat",
            UNSET,
            K::NotOwned(R::SourceBuild),
        ),
        (Macos, false, MAC_APP, UNSET, K::NotOwned(R::SourceBuild)),
        (
            Windows,
            false,
            r"C:\Program Files\Placemat\placemat.exe",
            UNSET,
            K::NotOwned(R::SourceBuild),
        ),
        // Not absolute, or holding a `.` or `..` segment.
        (Linux, true, "placemat", IMAGE, K::NotOwned(R::Unrecognised)),
        (
            Linux,
            true,
            "tmp/.mount_PlAbc/usr/bin/placemat",
            (APPIMAGE, Some("tmp/.mount_PlAbc")),
            K::NotOwned(R::Unrecognised),
        ),
        (
            Linux,
            true,
            "/tmp/./.mount_PlAbc/usr/bin/placemat",
            IMAGE,
            K::NotOwned(R::Unrecognised),
        ),
        (
            Macos,
            true,
            "/Applications/../Volumes/X/Placemat.app/Contents/MacOS/placemat",
            UNSET,
            K::NotOwned(R::Unrecognised),
        ),
        (
            Windows,
            true,
            "placemat.exe",
            UNSET,
            K::NotOwned(R::Unrecognised),
        ),
        (
            Windows,
            true,
            r"C:\Placemat\..\placemat.exe",
            UNSET,
            K::NotOwned(R::Unrecognised),
        ),
        // The .deb, under /usr but not /usr/local, even with $APPIMAGE set.
        (
            Linux,
            true,
            "/usr/bin/placemat",
            UNSET,
            K::NotOwned(R::SystemPackage),
        ),
        (
            Linux,
            true,
            "//usr/bin/placemat",
            UNSET,
            K::NotOwned(R::SystemPackage),
        ),
        (
            Linux,
            true,
            "/usr/bin/placemat",
            IMAGE,
            K::NotOwned(R::SystemPackage),
        ),
        (
            Linux,
            true,
            "/usr/bin/placemat",
            (APPIMAGE, Some("/usr")),
            K::NotOwned(R::SystemPackage),
        ),
        (
            Linux,
            true,
            "/usr/local/bin/placemat",
            UNSET,
            K::NotOwned(R::Unrecognised),
        ),
        // A mounted dmg and a translocated copy win over their bundle.
        (
            Macos,
            true,
            "/Volumes/Placemat/Placemat.app/Contents/MacOS/placemat",
            UNSET,
            K::NotOwned(R::ReadOnlyVolume),
        ),
        (
            Macos,
            true,
            "//Volumes/Placemat/Placemat.app/Contents/MacOS/placemat",
            UNSET,
            K::NotOwned(R::ReadOnlyVolume),
        ),
        (
            Macos,
            true,
            "/private/var/folders/ab/T/AppTranslocation/1234/d/Placemat.app/Contents/MacOS/placemat",
            UNSET,
            K::NotOwned(R::Translocated),
        ),
        // The owned layouts.
        (
            Linux,
            true,
            MOUNT,
            IMAGE,
            K::AppImage(p("/home/u/Apps/Placemat.AppImage")),
        ),
        (
            Macos,
            true,
            MAC_APP,
            UNSET,
            K::MacApp(p("/Applications/Placemat.app")),
        ),
        (
            Macos,
            true,
            MAC_APP,
            IMAGE,
            K::MacApp(p("/Applications/Placemat.app")),
        ),
        (
            Macos,
            true,
            MAC_APP,
            (APPIMAGE, Some("/Applications/Placemat.app")),
            K::MacApp(p("/Applications/Placemat.app")),
        ),
        (
            Windows,
            true,
            r"C:\Users\u\AppData\Local\Placemat\placemat.exe",
            UNSET,
            K::WindowsNsis,
        ),
        (
            Windows,
            true,
            r"\\server\share\Placemat\placemat.exe",
            UNSET,
            K::WindowsNsis,
        ),
        (
            Windows,
            true,
            "C:/Placemat/placemat.exe",
            UNSET,
            K::WindowsNsis,
        ),
        // The same layouts with the GUI under its new name.
        (
            Linux,
            true,
            "/tmp/.mount_PlAbc/usr/bin/placemat-app",
            IMAGE,
            K::AppImage(p("/home/u/Apps/Placemat.AppImage")),
        ),
        (
            Linux,
            true,
            "/usr/bin/placemat-app",
            UNSET,
            K::NotOwned(R::SystemPackage),
        ),
        (
            Macos,
            true,
            "/Applications/Placemat.app/Contents/MacOS/placemat-app",
            UNSET,
            K::MacApp(p("/Applications/Placemat.app")),
        ),
        (
            Windows,
            true,
            r"C:\Users\u\AppData\Local\Placemat\placemat-app.exe",
            UNSET,
            K::WindowsNsis,
        ),
        // An AppImage unpacked by its runtime instead of mounted.
        (
            Linux,
            true,
            "/tmp/appimage_extracted_0a1b/usr/bin/placemat-app",
            (APPIMAGE, Some("/tmp/appimage_extracted_0a1b")),
            K::AppImage(p("/home/u/Apps/Placemat.AppImage")),
        ),
        // Variables inherited from another AppImage, or naming no folder that holds the app.
        (
            Linux,
            true,
            "/home/u/placemat/usr/bin/placemat-app",
            (
                Some("/home/u/Apps/Terminal.AppImage"),
                Some("/tmp/.mount_TeXyz"),
            ),
            K::NotOwned(R::Unrecognised),
        ),
        (
            Linux,
            true,
            MOUNT,
            (APPIMAGE, None),
            K::NotOwned(R::Unrecognised),
        ),
        (
            Linux,
            true,
            MOUNT,
            (APPIMAGE, Some("/tmp/.mount_PlA")),
            K::NotOwned(R::Unrecognised),
        ),
        (
            Linux,
            true,
            MOUNT,
            (APPIMAGE, Some(MOUNT)),
            K::NotOwned(R::Unrecognised),
        ),
        (
            Linux,
            true,
            MOUNT,
            (APPIMAGE, Some("/")),
            K::NotOwned(R::Unrecognised),
        ),
        (
            Linux,
            true,
            MOUNT,
            (APPIMAGE, Some("")),
            K::NotOwned(R::Unrecognised),
        ),
        // An AppImage unpacked by hand has no image file to replace, even if the folder is set.
        (
            Linux,
            true,
            "/home/u/squashfs-root/usr/bin/placemat-app",
            (None, Some("/home/u/squashfs-root")),
            K::NotOwned(R::Unrecognised),
        ),
        // Anything else.
        (
            Linux,
            true,
            "/home/u/bin/placemat",
            UNSET,
            K::NotOwned(R::Unrecognised),
        ),
        (
            Macos,
            true,
            "/Users/u/bin/placemat",
            UNSET,
            K::NotOwned(R::Unrecognised),
        ),
        (
            Macos,
            true,
            "/Applications/Placemat.app/placemat",
            UNSET,
            K::NotOwned(R::Unrecognised),
        ),
    ];
    // Every row is judged before the assertion, so one run names every wrong one.
    let wrong: Vec<String> = rows
        .into_iter()
        .filter_map(|(os, release, exe, (appimage, appdir), want)| {
            let got = install_kind(
                os,
                release,
                Path::new(exe),
                appimage.map(Path::new),
                appdir.map(Path::new),
            );
            (got != want).then(|| {
                format!(
                    "{os:?} release={release} {exe} {appimage:?} {appdir:?}: {got:?}, not {want:?}"
                )
            })
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn accepts_table() {
    let kinds = [
        (
            K::AppImage("/a/Placemat.AppImage".into()),
            Some(Format::AppImage),
        ),
        (
            K::MacApp("/Applications/Placemat.app".into()),
            Some(Format::App),
        ),
        (K::WindowsNsis, Some(Format::Nsis)),
        (K::NotOwned(R::SourceBuild), None),
    ];
    for (kind, fit) in kinds {
        for format in [Format::AppImage, Format::App, Format::Nsis] {
            assert_eq!(
                kind.accepts(format),
                fit == Some(format),
                "{kind:?} {format:?}"
            );
        }
    }
}

#[test]
fn staging_dir_is_beside_the_install() {
    assert_eq!(
        staging_dir(&K::AppImage("/opt/apps/Placemat.AppImage".into())),
        Ok(PathBuf::from("/opt/apps"))
    );
    assert_eq!(
        staging_dir(&K::MacApp("/Applications/Placemat.app".into())),
        Ok(PathBuf::from("/Applications"))
    );
    assert_eq!(staging_dir(&K::WindowsNsis), Ok(std::env::temp_dir()));
    assert_eq!(
        staging_dir(&K::AppImage("Placemat.AppImage".into())),
        Err(InstallError::NotOwned(R::Unrecognised))
    );
    for r in [
        R::SourceBuild,
        R::SystemPackage,
        R::ReadOnlyVolume,
        R::Translocated,
        R::Unrecognised,
    ] {
        assert_eq!(
            staging_dir(&K::NotOwned(r)),
            Err(InstallError::NotOwned(r)),
            "{r:?}"
        );
    }
}

#[test]
fn reasons_name_what_the_user_does() {
    assert_eq!(
        R::SystemPackage.to_string(),
        "this copy was installed by your package manager; download the new .deb"
    );
    assert_eq!(
        R::ReadOnlyVolume.to_string(),
        "this copy runs from the disk image; move Placemat to Applications first"
    );
    assert_eq!(
        R::Translocated.to_string(),
        "macOS runs this copy from a temporary location; move Placemat to Applications first"
    );
}
