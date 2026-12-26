//! What a relaunch drops from the AppImage it leaves: variables, list entries and its folder.

use placemat_core::update::{own_appdirs, relaunch_folder, without_appimage};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};

const RAW: &str = "/tmp/link/.mount_PlAbc";
const REAL: &str = "/var/tmp/.mount_PlAbc";

fn appdirs() -> Vec<PathBuf> {
    vec![PathBuf::from(RAW), PathBuf::from(REAL)]
}

/// What `without_appimage` does to one variable: `None` when it leaves it alone.
fn change(value: impl Into<OsString>, dirs: &[PathBuf]) -> Option<Option<OsString>> {
    let mut changes = without_appimage([("LIST".into(), value.into())], dirs);
    assert!(changes.len() <= 1, "{changes:?}");
    changes.pop().map(|(name, value)| {
        assert_eq!(name, "LIST", "a change names its variable");
        value
    })
}

#[test]
fn entries_from_the_image_go_and_the_rest_keep_their_order() {
    let rows: &[(&str, Option<&str>)] = &[
        // As an AppRun that prepends its own folders leaves them.
        ("/tmp/link/.mount_PlAbc/usr/bin:/b:/a:/b", Some("/b:/a:/b")),
        // Both spellings, the folder itself, a trailing slash, and one in the middle.
        ("/var/tmp/.mount_PlAbc/usr/lib:/a", Some("/a")),
        ("/a:/tmp/link/.mount_PlAbc:/b", Some("/a:/b")),
        ("/a:/tmp/link/.mount_PlAbc/", Some("/a")),
        // The user's own empty entries stay beside a real one.
        ("/tmp/link/.mount_PlAbc/x:/a::/b:", Some("/a::/b:")),
        // Nothing of the user's is left: an empty entry alone would mean the current folder.
        ("/tmp/link/.mount_PlAbc/usr/lib:", None),
        ("/tmp/link/.mount_PlAbc/usr", None),
        ("/tmp/link/.mount_PlAbc/a:/var/tmp/.mount_PlAbc/b", None),
    ];
    for (value, want) in rows {
        let want = Some(want.map(OsString::from));
        assert_eq!(change(*value, &appdirs()), want, "{value}");
    }
}

#[test]
fn a_value_that_names_no_entry_of_the_image_is_left_alone() {
    for value in [
        "",
        ":",
        "/a::/b:",
        // A sibling that only shares the prefix, and a parent.
        "/tmp/link/.mount_PlAbcd/usr/bin:/a",
        "/tmp/link:/var/tmp",
        // Named inside an entry rather than at its start.
        "--root=/tmp/link/.mount_PlAbc/usr",
        "/a/tmp/link/.mount_PlAbc",
    ] {
        assert_eq!(change(value, &appdirs()), None, "{value:?}");
    }
}

#[test]
fn a_mount_path_holding_a_colon_is_one_entry() {
    let dirs = [PathBuf::from("/tmp/a:b/.mount_X")];
    let got = change("/tmp/a:b/.mount_X/usr/lib:/c:/tmp/a:b/.mount_X:/d", &dirs);
    assert_eq!(got, Some(Some("/c:/d".into())));
    assert_eq!(change("/tmp/a:b/.mount_Xy:/c", &dirs), None);
}

#[test]
fn bytes_that_are_not_utf8_survive() {
    let bytes = |b: &[u8]| OsString::from_vec(b.to_vec());
    let dirs = [PathBuf::from(bytes(b"/tmp/\xff/.mount_X"))];
    let got = change(bytes(b"/tmp/\xff/.mount_X/usr:/\xfe/a"), &dirs);
    assert_eq!(got, Some(Some(bytes(b"/\xfe/a"))));
    assert_eq!(change(bytes(b"/tmp/\xfe/.mount_X/usr"), &dirs), None);
}

#[test]
fn the_runtime_variables_go_and_the_others_are_not_reported() {
    let vars = [
        ("APPDIR", RAW),
        ("APPIMAGE", "/home/u/Placemat.AppImage"),
        ("ARGV0", "./Placemat.AppImage"),
        ("OWD", "/home/u/repo"),
        ("PYTHONHOME", "/tmp/link/.mount_PlAbc/usr/"),
        ("PATH", "/tmp/link/.mount_PlAbc/usr/bin/:/usr/bin"),
        ("PYTHONDONTWRITEBYTECODE", "1"),
        ("APPIMAGE_EXTRACT_AND_RUN", "1"),
        ("HOME", "/home/u"),
    ]
    .map(|(k, v)| (OsString::from(k), OsString::from(v)));
    let want = [
        ("APPDIR", None),
        ("APPIMAGE", None),
        ("ARGV0", None),
        ("OWD", None),
        ("PYTHONHOME", None),
        ("PATH", Some("/usr/bin")),
    ]
    .map(|(k, v)| (OsString::from(k), v.map(OsString::from)));
    assert_eq!(without_appimage(vars.clone(), &appdirs()), want);
    assert_eq!(without_appimage(vars, &[]), [], "outside an AppImage");
}

/// A folder holding `mount/usr/bin/app` and `link`, a symlink to `mount`.
fn mounted() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join("mount/usr/bin")).unwrap();
    std::fs::write(root.join("mount/usr/bin/app"), "").unwrap();
    std::os::unix::fs::symlink(root.join("mount"), root.join("link")).unwrap();
    (dir, root)
}

#[test]
fn appdir_counts_only_when_the_program_runs_beneath_it() {
    let (_dir, root) = mounted();
    let exe = root.join("mount/usr/bin/app");
    let (mount, link) = (root.join("mount"), root.join("link"));
    assert_eq!(own_appdirs(&exe, &link), [link.clone(), mount.clone()]);
    let once = std::slice::from_ref(&mount);
    assert_eq!(own_appdirs(&exe, &mount), once, "one spelling");
    let through_link = root.join("link/usr/bin/app");
    assert_eq!(own_appdirs(&through_link, &mount), once);

    // Path equality hides a doubled slash or a `.`, but list entries are matched on bytes.
    for spelled in ["//mount", "/./mount"] {
        let mut raw = root.clone().into_os_string();
        raw.push(spelled);
        let got = own_appdirs(&exe, Path::new(&raw));
        let got: Vec<&OsStr> = got.iter().map(|dir| dir.as_os_str()).collect();
        assert_eq!(got, [raw.as_os_str(), mount.as_os_str()], "{spelled}");
    }

    let other = root.join("other");
    std::fs::create_dir(&other).unwrap();
    let none: [PathBuf; 0] = [];
    let gone = root.join("gone");
    for appdir in [&other, &gone, &exe, Path::new("/"), Path::new("")] {
        assert_eq!(own_appdirs(&exe, appdir), none, "{appdir:?}");
    }
    assert_eq!(own_appdirs(&gone, &link), none, "a program that is gone");
}

#[test]
fn the_first_folder_outside_the_image_is_chosen() {
    let (_dir, root) = mounted();
    let dirs = [root.join("mount")];
    let (inside, home) = (root.join("mount/usr"), root.join("home"));
    std::fs::create_dir(&home).unwrap();
    let file = root.join("mount/usr/bin/app");
    let choose =
        |c: &[&Path], dirs: &[PathBuf]| relaunch_folder(c.iter().map(|p| p.to_path_buf()), dirs);
    let through_link = root.join("link/usr");
    let gone = root.join("gone");
    let relative = Path::new(OsStr::new("."));
    let skipped = [&*inside, &through_link, &dirs[0], &gone, relative];
    for skip in skipped {
        assert_eq!(choose(&[skip, &home], &dirs), home, "{skip:?}");
        assert_eq!(choose(&[skip], &dirs), Path::new("/"), "{skip:?} alone");
    }
    assert_eq!(choose(&[&file, &home], &[]), home, "a file is no folder");
    assert_eq!(choose(&[&inside, &home], &[]), inside, "no image to leave");
    assert_eq!(choose(&[], &dirs), Path::new("/"));
}
