//! What the app is handed, and where the app is looked for.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use placemat_cli::{app_args, sibling_app};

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
