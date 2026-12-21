//! Which folders `placemat mcp` agrees to serve.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use placemat_cli::mcp::{RootRefusal, resolve_root};

fn resolve(arg: &Path, home: Option<&Path>) -> Result<PathBuf, RootRefusal> {
    resolve_root(arg.as_os_str(), home)
}

/// A folder holding `repo/` and `file.txt`.
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("repo")).unwrap();
    std::fs::write(dir.path().join("file.txt"), "x").unwrap();
    dir
}

#[test]
fn a_folder_resolves_to_its_canonical_path() {
    let dir = fixture();
    let repo = std::fs::canonicalize(dir.path().join("repo")).unwrap();
    assert_eq!(resolve(&dir.path().join("repo"), None), Ok(repo.clone()));
    assert_eq!(resolve(&dir.path().join("repo/../repo"), None), Ok(repo));
    // Cargo runs tests in the package folder, which `.` then names.
    let here = std::fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
    assert_eq!(resolve_root(OsStr::new("."), None), Ok(here));
}

#[test]
fn what_is_not_a_folder_is_refused() {
    let dir = fixture();
    assert_eq!(
        resolve(&dir.path().join("nope"), None),
        Err(RootRefusal::Missing)
    );
    assert_eq!(
        resolve_root(OsStr::new(""), None),
        Err(RootRefusal::Missing)
    );
    assert_eq!(
        resolve(&dir.path().join("file.txt"), None),
        Err(RootRefusal::NotAFolder)
    );
    #[cfg(unix)]
    assert_eq!(
        resolve_root(OsStr::new("/"), None),
        Err(RootRefusal::TooBroad)
    );
}

#[test]
fn the_home_folder_is_refused_but_not_a_folder_inside_it() {
    let home = fixture();
    assert_eq!(
        resolve(home.path(), Some(home.path())),
        Err(RootRefusal::Home)
    );
    assert!(resolve(&home.path().join("repo"), Some(home.path())).is_ok());
    assert!(resolve(home.path(), None).is_ok(), "no home is known");
    assert!(
        resolve(home.path(), Some(&home.path().join("gone"))).is_ok(),
        "the home does not resolve"
    );
}

#[test]
fn a_folder_that_contains_the_home_folder_is_refused() {
    let top = tempfile::tempdir().unwrap();
    let (users, home) = (top.path().join("users"), top.path().join("users/me"));
    // Shares the home folder's name as a prefix, so only whole path components may match.
    let sibling = top.path().join("users/me2");
    std::fs::create_dir_all(home.join("repo")).unwrap();
    std::fs::create_dir(&sibling).unwrap();
    for (root, refusal) in [
        (users.as_path(), Some(RootRefusal::ContainsHome)),
        (top.path(), Some(RootRefusal::ContainsHome)),
        (&home, Some(RootRefusal::Home)),
        (&sibling, None),
        (&home.join("repo"), None),
    ] {
        assert_eq!(resolve(root, Some(&home)).err(), refusal, "{root:?}");
    }
}

#[cfg(unix)]
#[test]
fn links_are_resolved_before_the_rules() {
    use std::os::unix::fs::symlink;
    let home = fixture();
    let other = tempfile::tempdir().unwrap();
    symlink(home.path(), other.path().join("home")).unwrap();
    symlink(home.path().join("repo"), other.path().join("repo")).unwrap();
    symlink(home.path().join("file.txt"), other.path().join("file")).unwrap();
    assert_eq!(
        resolve(&other.path().join("home"), Some(home.path())),
        Err(RootRefusal::Home)
    );
    assert_eq!(
        resolve(home.path(), Some(&other.path().join("home"))),
        Err(RootRefusal::Home)
    );
    let repo = std::fs::canonicalize(home.path().join("repo")).unwrap();
    assert_eq!(
        resolve(&other.path().join("repo"), Some(home.path())),
        Ok(repo)
    );
    assert_eq!(
        resolve(&other.path().join("file"), None),
        Err(RootRefusal::NotAFolder)
    );
}

#[test]
fn each_refusal_reads_as_the_table_says() {
    let arg = OsStr::new("x");
    assert_eq!(RootRefusal::Missing.describe(arg), r#"no such folder "x""#);
    assert_eq!(
        RootRefusal::NotAFolder.describe(arg),
        r#""x" is not a folder; mcp serves the boards under one folder"#
    );
    assert_eq!(
        RootRefusal::TooBroad.describe(arg),
        r#""x" is a whole file system; name a folder inside it"#
    );
    assert_eq!(
        RootRefusal::Home.describe(arg),
        r#""x" is your home folder; name a folder inside it"#
    );
    assert_eq!(
        RootRefusal::ContainsHome.describe(arg),
        r#""x" contains your home folder; name a folder inside it"#
    );
}
