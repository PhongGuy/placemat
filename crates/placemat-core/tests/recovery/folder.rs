//! Where the recovery folder is, from a made-up environment.

use std::ffi::OsString;
use std::path::PathBuf;

use placemat_core::recovery::folder;
use placemat_core::update::Os;

/// An absolute path on the system the test runs on.
fn root(name: &str) -> PathBuf {
    PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" }).join(name)
}

/// The folder for `os` with home at `/home` and only `var` set, to `value`.
fn with(os: Os, var: &str, value: Option<OsString>) -> Option<PathBuf> {
    folder(
        os,
        |name| value.clone().filter(|_| name == var),
        Some(root("home")),
    )
}

#[test]
fn linux_uses_the_state_folder() {
    let state = with(Os::Linux, "XDG_STATE_HOME", Some(root("state").into()));
    assert_eq!(state, Some(root("state").join("dev.placemat.app/recovery")));
}

#[test]
fn linux_falls_back_to_home_when_the_variable_is_unset_empty_or_relative() {
    let want = root("home").join(".local/state/dev.placemat.app/recovery");
    for value in [None, Some(""), Some("state")] {
        let got = with(Os::Linux, "XDG_STATE_HOME", value.map(OsString::from));
        assert_eq!(got.as_ref(), Some(&want), "{value:?}");
    }
}

#[test]
fn macos_uses_application_support_and_no_variable() {
    let want = root("home").join("Library/Application Support/dev.placemat.app/recovery");
    let got = with(Os::Macos, "XDG_STATE_HOME", Some(root("state").into()));
    assert_eq!(got, Some(want));
}

#[test]
fn windows_uses_local_app_data_only() {
    let got = with(Os::Windows, "LOCALAPPDATA", Some(root("local").into()));
    assert_eq!(
        got,
        Some(root("local").join("dev.placemat.app").join("recovery"))
    );
    for value in [None, Some(""), Some("local")] {
        let got = with(Os::Windows, "LOCALAPPDATA", value.map(OsString::from));
        assert_eq!(got, None, "{value:?}");
    }
}

#[test]
fn a_missing_or_relative_home_is_no_folder() {
    for os in [Os::Linux, Os::Macos] {
        for home in [None, Some(PathBuf::from("home"))] {
            assert_eq!(folder(os, |_| None, home.clone()), None, "{os:?} {home:?}");
        }
    }
}
