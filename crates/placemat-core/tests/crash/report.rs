//! What a report says, and that it can say nothing else.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use placemat_core::crash::{Place, Report, SHORTLY, Thread, folder};
use placemat_core::update::Os;

/// The path a report shows for the source file `file`.
fn shown(file: &str) -> String {
    let text = Report::new(Thread::Main, Some(Place::new(file, 7, 9))).text();
    let line = text.lines().nth(2).unwrap();
    let place = line.strip_prefix("Where: ").unwrap();
    place.strip_suffix(":7:9 (main thread)").unwrap().to_owned()
}

#[test]
fn paths_of_a_builds_own_sources_are_kept_without_their_ids() {
    for (file, want) in [
        ("crates/placemat-core/src/board/load.rs", None),
        ("crates/placemat-app/src/main_view.rs", None),
        (
            "./crates/placemat-core/src/lib.rs",
            Some("crates/placemat-core/src/lib.rs"),
        ),
        (
            r"crates\placemat-app\src\main.rs",
            Some("crates/placemat-app/src/main.rs"),
        ),
        (
            r"crates/placemat-app\src/main.rs",
            Some("crates/placemat-app/src/main.rs"),
        ),
        ("library/core/src/option.rs", None),
        ("/cargo/git/6ca776f5fec491ee/a332fb9/src/lib.rs", None),
        ("/cargo/registry/gpui-0.3.0/src/app.rs", None),
        // Hex digits, but one too few for an id.
        ("/cargo/registry/1949cf8/a.rs", None),
        (
            "/cargo/registry/1949cf8c6b5b557f/async-task-4.8.0/src/task.rs",
            Some("/cargo/registry/async-task-4.8.0/src/task.rs"),
        ),
        (
            r"/cargo/registry/1949cf8c6b5b557f\gpui-0.3.0\src\app.rs",
            Some("/cargo/registry/gpui-0.3.0/src/app.rs"),
        ),
        (
            "/rustc/29483883eed69d5fb4db01964cdf2af4d86e9cb2/library/std/src/panicking.rs",
            Some("/rustc/library/std/src/panicking.rs"),
        ),
    ] {
        assert_eq!(shown(file), want.unwrap_or(file), "{file}");
    }
}

#[test]
fn any_other_path_is_left_out() {
    let long = format!("crates/{}.rs", "a".repeat(200));
    for file in [
        "",
        "src/main.rs",
        "/home/canary/.cargo/registry/src/index/gpui-0.3.0/src/app.rs",
        "/Users/canary/placemat/crates/placemat-app/src/main.rs",
        r"C:\Users\canary\placemat\crates\placemat-app\src\main.rs",
        r"\\canary\share\crates\a.rs",
        "crates/../canary/a.rs",
        "/cargo/registry/../../home/canary.rs",
        "/rustc/../canary.rs",
        "crates/caf\u{e9}/src/lib.rs",
        "crates/a b.rs",
        "crates/a\n.rs",
        "/cargo/registry-canary/a.rs",
        &long,
    ] {
        assert_eq!(shown(file), "(path left out)", "{file}");
    }
}

#[test]
fn the_longest_path_kept_has_200_bytes() {
    let file = format!("crates/{}.rs", "a".repeat(190));
    assert_eq!(file.len(), 200);
    assert_eq!(shown(&file), file);
}

#[test]
fn the_text_says_where_and_what_came_before() {
    let job = Place::new("crates/placemat-core/src/board/load.rs", 210, 9);
    let report = Report::new(
        Thread::Main,
        Some(Place::new(
            "/cargo/registry/async-task-4.8.0/src/task.rs",
            463,
            61,
        )),
    )
    .with_earlier(Thread::Background, job, Duration::from_micros(3_900));
    let want = format!(
        "Placemat {} crashed.\n\
         System: {} {}\n\
         Where: /cargo/registry/async-task-4.8.0/src/task.rs:463:61 (main thread)\n\
         Shortly before: crates/placemat-core/src/board/load.rs:210:9 \
         (background thread, 3 ms earlier)\n\
         The error message is left out because it can quote a board.",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    assert_eq!(report.text(), want);
}

#[test]
fn a_place_that_was_not_recorded_is_said_to_be_so() {
    let text = Report::new(Thread::Background, None).text();
    assert!(
        text.contains("\nWhere: (not recorded) (background thread)\n"),
        "{text}"
    );
    assert!(!text.contains("Shortly before"), "{text}");
}

#[test]
fn the_time_between_two_panics_is_never_said_to_be_over_five_seconds() {
    let place = Place::new("crates/a.rs", 1, 1);
    let report = Report::new(Thread::Main, None).with_earlier(Thread::Main, place, SHORTLY * 2);
    assert!(
        report.text().contains(", 5000 ms earlier)"),
        "{}",
        report.text()
    );
}

#[test]
fn the_link_opens_the_bug_form_with_the_whole_text() {
    let report = Report::new(Thread::Main, Some(Place::new("crates/a+b.rs", 1, 2)));
    let link = url::Url::parse(&report.issue_url()).unwrap();
    assert_eq!(link.scheme(), "https");
    assert_eq!(link.host_str(), Some("github.com"));
    assert_eq!(link.path(), "/PhongGuy/placemat/issues/new");
    assert_eq!(link.fragment(), None);
    let fields: Vec<(String, String)> = link.query_pairs().into_owned().collect();
    let os = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    let want = [
        ("template", "1-bug.yml"),
        ("version", env!("CARGO_PKG_VERSION")),
        ("os", &os),
        ("logs", &report.text()),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(fields, want);
}

// A field the form does not know is dropped by GitHub without a word.
#[test]
fn the_bug_form_has_the_fields_the_link_fills() {
    let form = include_str!("../../../../.github/ISSUE_TEMPLATE/1-bug.yml");
    for id in ["version", "os", "logs"] {
        let line = format!("    id: {id}");
        assert!(form.lines().any(|l| l == line), "no field {id}");
    }
}

/// The crash folder for `os` with home at `/home` and the variable `name` set to `/state`.
fn crashes(os: Os, name: &str) -> Option<PathBuf> {
    let root = PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" });
    let state = OsString::from(root.join("state"));
    folder(
        os,
        |var| (var == name).then(|| state.clone()),
        Some(root.join("home")),
    )
}

#[test]
fn reports_lie_beside_the_recovery_copies() {
    for (os, name) in [
        (Os::Linux, "XDG_STATE_HOME"),
        (Os::Linux, "unset"),
        (Os::Macos, "unset"),
        (Os::Windows, "LOCALAPPDATA"),
    ] {
        let root = PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" });
        let state = OsString::from(root.join("state"));
        let recovery = placemat_core::recovery::folder(
            os,
            |var| (var == name).then(|| state.clone()),
            Some(root.join("home")),
        )
        .unwrap();
        assert_eq!(
            crashes(os, name),
            Some(recovery.with_file_name("crashes")),
            "{os:?} {name}"
        );
    }
    assert_eq!(crashes(Os::Windows, "unset"), None);
}
