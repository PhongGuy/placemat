//! What the app is handed, and where the app is looked for.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use placemat_cli::{app_args, sibling_app};
// The image tables spell unix paths, so they and their imports are unix-only.
#[cfg(unix)]
use placemat_cli::{AppStart, app_start, app_start_from_env};

#[test]
fn the_app_gets_nothing_or_a_separator_and_the_path() {
    assert_eq!(app_args(None), Vec::<OsString>::new());
    assert_eq!(
        app_args(Some(Path::new("/b/-x.board"))),
        vec![OsString::from("--"), OsString::from("/b/-x.board")]
    );
}

#[test]
fn the_app_is_the_one_file_beside_the_command_line() {
    let cli = Path::new("/opt/placemat/bin/placemat");
    assert_eq!(
        sibling_app(cli, false),
        Some(PathBuf::from("/opt/placemat/bin/placemat-app"))
    );
    assert_eq!(
        sibling_app(cli, true),
        Some(PathBuf::from("/opt/placemat/bin/placemat-app.exe"))
    );
    assert_eq!(sibling_app(Path::new("/"), false), None);
    assert_eq!(sibling_app(Path::new(""), false), None);
    // A bare name has an empty parent; an answer here would be a name a spawn finds on PATH.
    assert_eq!(sibling_app(Path::new("placemat"), false), None);
    assert_eq!(sibling_app(Path::new("placemat"), true), None);
}

#[cfg(unix)]
#[test]
fn open_restarts_the_image_only_from_inside_it() {
    let cli = Path::new("/tmp/.mount_placemAbC/usr/bin/placemat");
    let appdir = Path::new("/tmp/.mount_placemAbC");
    let image = Path::new("/home/u/Placemat.AppImage");
    let sibling = Some(AppStart::Sibling(PathBuf::from(
        "/tmp/.mount_placemAbC/usr/bin/placemat-app",
    )));
    let restart = Some(AppStart::Image(image.to_path_buf()));
    type Row<'a> = (&'a str, Option<&'a Path>, Option<(&'a Path, bool)>, bool);
    let rows: [Row<'_>; 9] = [
        ("no variables", None, None, false),
        ("inside the image", Some(appdir), Some((image, true)), true),
        ("APPIMAGE without APPDIR", None, Some((image, true)), false),
        ("APPDIR without APPIMAGE", Some(appdir), None, false),
        // Inherited from a terminal that is itself an AppImage.
        (
            "a stale pair from another image",
            Some(Path::new("/tmp/.mount_termXyZ")),
            Some((Path::new("/opt/Terminal.AppImage"), true)),
            false,
        ),
        (
            "an APPDIR that only starts with the same letters",
            Some(Path::new("/tmp/.mount_placemAb")),
            Some((image, true)),
            false,
        ),
        (
            "APPIMAGE is a folder or is gone",
            Some(appdir),
            Some((image, false)),
            false,
        ),
        (
            "a relative APPIMAGE",
            Some(appdir),
            Some((Path::new("Placemat.AppImage"), true)),
            false,
        ),
        // The runtime builds APPDIR from TMPDIR without resolving links; compared as given
        // it misses the canonical command line, which is why the caller resolves it first.
        (
            "APPDIR as the runtime spells it under a linked temp dir",
            Some(Path::new("/var/tmp-link/.mount_placemAbC")),
            Some((image, true)),
            false,
        ),
    ];
    for (name, appdir, appimage, restarts) in rows {
        let want = if restarts { &restart } else { &sibling };
        assert_eq!(&app_start(cli, appdir, appimage, false), want, "{name}");
    }
    assert_eq!(
        app_start(cli, None, None, true),
        Some(AppStart::Sibling(PathBuf::from(
            "/tmp/.mount_placemAbC/usr/bin/placemat-app.exe"
        )))
    );
    assert_eq!(app_start(Path::new("placemat"), None, None, false), None);
}

#[cfg(unix)]
#[test]
fn the_variables_are_read_against_the_file_system() {
    let dir = tempfile::tempdir().unwrap();
    let real = std::fs::canonicalize(dir.path()).unwrap();
    let mount = real.join("tmp/.mount_placemAbC");
    std::fs::create_dir_all(mount.join("usr/bin")).unwrap();
    let cli = mount.join("usr/bin/placemat");
    std::fs::write(&cli, "").unwrap();
    let image = real.join("Placemat.AppImage");
    std::fs::write(&image, "").unwrap();
    // A temp dir reached through a link: the runtime names APPDIR through it, unresolved.
    std::os::unix::fs::symlink(real.join("tmp"), real.join("tmp-link")).unwrap();
    let linked = real.join("tmp-link/.mount_placemAbC");
    let image_link = real.join("image-link");
    std::os::unix::fs::symlink(&image, &image_link).unwrap();

    let sibling = Some(AppStart::Sibling(mount.join("usr/bin/placemat-app")));
    let (cli, mount, image) = (cli.as_path(), mount.as_path(), image.as_path());
    let (linked, image_link) = (linked.as_path(), image_link.as_path());
    let restart = |image: &Path| Some(AppStart::Image(image.to_path_buf()));
    let from = |appdir: Option<&Path>, appimage: Option<&Path>| {
        app_start_from_env(
            cli,
            appdir.map(Path::as_os_str),
            appimage.map(Path::as_os_str),
            false,
        )
    };
    let gone = real.join("gone");
    let gone_image = real.join("gone.AppImage");
    assert_eq!(
        from(Some(mount), Some(image)),
        restart(image),
        "a canonical APPDIR"
    );
    assert_eq!(
        from(Some(linked), Some(image)),
        restart(image),
        "APPDIR through a link"
    );
    // The same pair compared as given would pick the app inside the mount, which dies there.
    assert_eq!(
        app_start(cli, Some(linked), Some((image, true)), false),
        sibling
    );
    assert_eq!(
        from(Some(mount), Some(image_link)),
        restart(image_link),
        "APPIMAGE through a link, kept as given"
    );
    assert_eq!(from(None, None), sibling, "no variables");
    assert_eq!(
        from(Some(gone.as_path()), Some(image)),
        sibling,
        "APPDIR does not resolve"
    );
    assert_eq!(
        from(Some(Path::new("")), Some(image)),
        sibling,
        "an empty APPDIR"
    );
    assert_eq!(
        from(Some(mount), Some(real.as_path())),
        sibling,
        "APPIMAGE is a folder"
    );
    assert_eq!(
        from(Some(mount), Some(gone_image.as_path())),
        sibling,
        "APPIMAGE is gone"
    );
    assert_eq!(
        from(Some(mount), Some(Path::new(""))),
        sibling,
        "an empty APPIMAGE"
    );
}
