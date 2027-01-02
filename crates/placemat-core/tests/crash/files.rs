//! The report's file: written once, read with nothing in it trusted, and cleaned up.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use placemat_core::crash::{
    Place, Report, SETTLED, TAKEN_BACK, Thread, is_on, latest, turn, write,
};

const ONE: &str = "00000000000000a1";
const TWO: &str = "00000000000000b2";

/// A fresh folder for reports, which does not exist yet.
fn fresh() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("state").join("crashes");
    (dir, folder)
}

fn report(line: u32) -> Report {
    Report::new(Thread::Main, Some(Place::new("crates/a.rs", line, 2))).with_earlier(
        Thread::Background,
        Place::new("/home/canary/b.rs", 3, 4),
        Duration::from_millis(5),
    )
}

/// The names in `folder`, sorted.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// A report's file as another Placemat could have left it, with `old` replaced by `new`.
fn json(old: &str, new: &str) -> String {
    let text = r#"{"version":"0.6.0","os":"linux","arch":"x86_64","thread":"main",
        "place":{"file":"crates/a.rs","line":1,"column":2},
        "earlier":{"thread":"background","place":{"file":"crates/b.rs","line":3,"column":4},"ms":5}}"#;
    assert!(text.contains(old), "{old}");
    text.replace(old, new)
}

/// Puts `content` into `folder` under `name`, last changed `age` ago.
fn put(folder: &Path, name: &str, content: &str, age: Duration) {
    fs::create_dir_all(folder).unwrap();
    let path = folder.join(name);
    fs::write(&path, content).unwrap();
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - age).unwrap();
}

/// The text of the one report `json` makes, or `None` when it is refused and its file is gone.
fn read(json: &str) -> Option<String> {
    let (_dir, folder) = fresh();
    put(&folder, &format!("{ONE}.json"), json, Duration::ZERO);
    let kept = latest(&folder).unwrap();
    assert_eq!(names(&folder).len(), usize::from(kept.is_some()), "{json}");
    kept.map(|kept| kept.report().text())
}

#[test]
fn a_report_comes_back_as_it_was_written() {
    let (_dir, folder) = fresh();
    write(&folder, &report(1)).unwrap();
    let [name] = names(&folder).try_into().unwrap();
    let id = name.strip_suffix(".json").unwrap();
    assert!(
        id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "{name}"
    );
    let file = fs::read_to_string(folder.join(&name)).unwrap();
    assert!(!file.contains("canary"), "{file}");
    let kept = latest(&folder).unwrap().unwrap();
    assert_eq!(*kept.report(), report(1));
    kept.remove().unwrap();
    assert!(names(&folder).is_empty());
    // Another window may have been first.
    kept.remove().unwrap();
}

#[test]
fn a_report_without_any_place_comes_back_too() {
    let (_dir, folder) = fresh();
    let bare = Report::new(Thread::Background, None);
    write(&folder, &bare).unwrap();
    assert_eq!(*latest(&folder).unwrap().unwrap().report(), bare);
}

#[cfg(unix)]
#[test]
fn the_folder_and_its_files_are_the_users_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let (_dir, folder) = fresh();
    // Also where the folder was there before, open to others.
    fs::create_dir_all(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    write(&folder, &report(1)).unwrap();
    assert_eq!(mode(&folder), 0o700);
    for name in names(&folder) {
        assert_eq!(mode(&folder.join(name)), 0o600);
    }
    turn(&folder, false).unwrap();
    assert_eq!(mode(&folder.join("off")), 0o600);
}

#[cfg(unix)]
#[test]
fn a_link_in_the_folders_place_is_refused() {
    let (dir, folder) = fresh();
    let other = dir.path().join("other");
    fs::create_dir(&other).unwrap();
    put(
        &other,
        &format!("{ONE}.json"),
        &json("", ""),
        Duration::ZERO,
    );
    fs::create_dir_all(folder.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&other, &folder).unwrap();
    let e = write(&folder, &report(1)).unwrap_err();
    let want = "the crash report folder's place is taken by a file or a link";
    assert_eq!(e.to_string(), want);
    assert!(latest(&folder).is_err(), "looked behind the link");
    assert!(turn(&folder, false).is_err(), "wrote behind the link");
    assert_eq!(names(&other), [format!("{ONE}.json")]);
}

#[test]
fn a_missing_folder_has_no_report_and_is_not_made() {
    let (_dir, folder) = fresh();
    assert!(latest(&folder).unwrap().is_none());
    assert!(is_on(&folder));
    turn(&folder, true).unwrap();
    assert!(!folder.exists());
}

#[test]
fn another_versions_report_is_read_whatever_else_it_holds() {
    let text = read(&json("\"os\"", "\"new\":[1],\"os\"")).unwrap();
    assert!(
        text.starts_with("Placemat 0.6.0 crashed.\nSystem: linux x86_64\n"),
        "{text}"
    );
    assert!(
        text.contains("\nWhere: crates/a.rs:1:2 (main thread)\n"),
        "{text}"
    );
    let earlier = "\nShortly before: crates/b.rs:3:4 (background thread, 5 ms earlier)\n";
    assert!(text.contains(earlier), "{text}");
}

#[test]
fn a_path_someone_put_in_the_file_is_checked_again() {
    for path in ["/home/canary/a.rs", "crates/../canary.rs", "canary words"] {
        let text = read(&json("crates/a.rs", path)).unwrap();
        assert!(
            text.contains("\nWhere: (path left out):1:2 (main thread)\n"),
            "{text}"
        );
        assert!(!text.contains("canary"), "{text}");
    }
}

#[test]
fn a_file_with_a_field_no_placemat_writes_is_refused_and_removed() {
    let long = format!("\"{}\"", "1".repeat(25));
    for (old, new) in [
        ("\"0.6.0\"", "\"\""),
        ("\"0.6.0\"", "\"0.6.0 canary\""),
        ("\"0.6.0\"", long.as_str()),
        ("linux", "canary"),
        ("x86_64", "canary"),
        ("\"main\"", "\"canary\""),
        ("background", "canary"),
        ("\"line\":1", "\"line\":-1"),
        ("\"line\":1", "\"line\":4294967296"),
        ("\"ms\":5", "\"ms\":5001"),
        ("}}", ""),
    ] {
        assert_eq!(read(&json(old, new)), None, "{old} as {new}");
    }
}

#[test]
fn a_file_over_4_kib_is_refused() {
    let padded = |size: usize| {
        let text = json("", "");
        let space = " ".repeat(size - text.len());
        text + &space
    };
    assert!(read(&padded(4096)).is_some(), "4 KiB is fine");
    assert_eq!(read(&padded(4097)), None);
}

#[test]
fn a_look_keeps_the_newest_valid_report_and_what_is_not_ours() {
    let minute = Duration::from_secs(60);
    // Both ways round, since a folder may list the newest first or last.
    for (newest, older) in [(ONE, TWO), (TWO, ONE)] {
        let (_dir, folder) = fresh();
        for name in [ONE, TWO] {
            let (version, age) = if name == newest {
                ("0.6.0", Duration::ZERO)
            } else {
                ("0.5.1", minute)
            };
            let text = json("0.6.0", version);
            put(&folder, &format!("{name}.json"), &text, age);
        }
        put(&folder, "00000000000000c3.json", "{}", Duration::ZERO);
        put(&folder, &format!("{older}.tmp"), "{", minute * 2);
        put(&folder, &format!("{newest}.tmp"), "{", Duration::ZERO);
        let theirs = [
            "A0000000000000a1.json",
            "notes.json",
            "x.tmp",
            "00000000000000a1.txt",
        ];
        for name in theirs {
            put(&folder, name, "{}", minute * 2);
        }
        let text = latest(&folder).unwrap().unwrap().report().text();
        assert!(text.starts_with("Placemat 0.6.0 "), "{newest}: {text}");
        let mut want = vec![format!("{newest}.json"), format!("{newest}.tmp")];
        want.extend(theirs.map(str::to_owned));
        want.sort();
        assert_eq!(names(&folder), want);
    }
}

#[cfg(unix)]
#[test]
fn a_link_or_a_pipe_under_a_reports_name_is_never_read() {
    let (dir, folder) = fresh();
    let behind = dir.path().join("behind");
    put(dir.path(), "behind", &json("", ""), Duration::ZERO);
    fs::create_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(&behind, folder.join(format!("{ONE}.json"))).unwrap();
    let pipe = folder.join(format!("{TWO}.json"));
    let made = std::process::Command::new("mkfifo").arg(pipe).status();
    assert!(made.unwrap().success(), "no pipe");
    assert!(latest(&folder).unwrap().is_none(), "read through a link");
    assert!(names(&folder).is_empty(), "{:?}", names(&folder));
    assert!(behind.is_file(), "what the link names is gone");
}

#[test]
fn off_removes_the_reports_and_lasts_until_it_is_turned_on() {
    let (_dir, folder) = fresh();
    write(&folder, &report(1)).unwrap();
    write(&folder, &report(2)).unwrap();
    for _ in 0..2 {
        turn(&folder, false).unwrap();
        assert!(!is_on(&folder));
        assert_eq!(names(&folder), ["off"]);
    }
    // Left by crashes that were being written meanwhile, one of them cut short.
    write(&folder, &report(3)).unwrap();
    put(&folder, &format!("{ONE}.tmp"), "{", Duration::ZERO);
    assert!(latest(&folder).unwrap().is_none(), "offered while off");
    assert_eq!(names(&folder), ["off"]);
    for _ in 0..2 {
        turn(&folder, true).unwrap();
        assert!(is_on(&folder));
    }
    assert!(names(&folder).is_empty());
}

#[test]
fn off_is_heeded_whatever_it_is_and_when_that_cannot_be_told() {
    let (_dir, folder) = fresh();
    fs::create_dir_all(folder.join("off")).unwrap();
    assert!(!is_on(&folder), "a folder of that name");
    let file = folder.join("file");
    fs::write(&file, "").unwrap();
    // Unix says that the folder is no folder; Windows only that nothing is found.
    if cfg!(unix) {
        assert!(!is_on(&file), "an error other than not found");
    }
}

#[test]
fn a_write_without_a_folder_says_so() {
    let (_dir, folder) = fresh();
    fs::create_dir_all(folder.parent().unwrap()).unwrap();
    fs::write(&folder, "a file").unwrap();
    assert!(write(&folder, &report(1)).is_err());
    assert_eq!(names(folder.parent().unwrap()), ["crashes"]);
}

#[test]
fn a_failed_write_leaves_no_temp_file_and_says_so() {
    let (_dir, folder) = fresh();
    // The same seed gives the write the same name, and a folder there refuses the rename.
    fastrand::seed(1);
    let taken = format!("{:016x}.json", fastrand::u64(..));
    fs::create_dir_all(folder.join(&taken)).unwrap();
    fastrand::seed(1);
    assert!(write(&folder, &report(1)).is_err());
    assert_eq!(names(&folder), [taken]);
}

#[test]
fn a_written_report_can_be_removed_by_who_wrote_it() {
    let (_dir, folder) = fresh();
    let first = write(&folder, &report(1)).unwrap();
    let second = write(&folder, &report(2)).unwrap();
    assert_eq!(*second.report(), report(2));
    first.remove().unwrap();
    assert_eq!(names(&folder).len(), 1, "both gone, or none");
    assert_eq!(*latest(&folder).unwrap().unwrap().report(), report(2));
    second.remove().unwrap();
    assert!(names(&folder).is_empty(), "{:?}", names(&folder));
}

#[test]
fn a_report_settles_when_its_file_is_8_seconds_old() {
    assert!(
        TAKEN_BACK < SETTLED,
        "one could be offered and then taken back"
    );
    let second = Duration::from_secs(1);
    let (_dir, folder) = fresh();
    let name = format!("{ONE}.json");
    let settles = || latest(&folder).unwrap().unwrap().settles_in();
    put(&folder, &name, &json("", ""), second * 3);
    let left = settles();
    assert!(left > second * 3 && left <= second * 5, "{left:?}");
    put(&folder, &name, &json("", ""), second * 9);
    assert_eq!(settles(), Duration::ZERO);
    // A clock that was set back since: wait the whole time and no longer.
    let file = fs::File::options().write(true).open(folder.join(&name));
    let future = SystemTime::now() + second * 60;
    file.unwrap().set_modified(future).unwrap();
    assert_eq!(settles(), SETTLED);

    let kept = write(&folder, &report(1)).unwrap();
    let left = kept.settles_in();
    assert!(left > second * 3 && left <= SETTLED, "{left:?}");
}

// Worst of everything a file may hold: GitHub gets the whole text, and Windows opens no link much
// longer than this.
#[test]
fn the_longest_link_stays_under_2000_bytes() {
    let worst = format!("crates/{}", "/".repeat(193));
    let place = |line: &str| format!("{{\"file\":\"{worst}\",\"line\":{line},\"column\":{line}}}");
    let most = u32::MAX.to_string();
    let text = format!(
        "{{\"version\":\"{}\",\"os\":\"windows\",\"arch\":\"aarch64\",\"thread\":\"background\",\
         \"place\":{},\"earlier\":{{\"thread\":\"background\",\"place\":{},\"ms\":5000}}}}",
        "+".repeat(24),
        place(&most),
        place(&most),
    );
    let (_dir, folder) = fresh();
    put(&folder, &format!("{ONE}.json"), &text, Duration::ZERO);
    let kept = latest(&folder).unwrap().expect("a valid report");
    assert!(
        kept.report().text().contains(&worst),
        "the path was left out"
    );
    let link = kept.report().issue_url();
    assert!(link.len() < 2_000, "{} bytes: {link}", link.len());
}
