//! This program run again as a child that plays one scene, and what the parent learns from it.

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant, SystemTime};

/// What a child does, in a folder of its own.
pub type Scene = fn(&Path);

/// Names the scene to the child, and makes this program the child.
const SCENE: &str = "PLACEMAT_TEST_CRASH_SCENE";
const DIR: &str = "PLACEMAT_TEST_CRASH_DIR";

/// How long a child may take, a cold start included.
const LIFE: Duration = Duration::from_secs(60);

/// Plays the scene this process was started for, if it is a child.
pub fn acted(scenes: &[(&str, Scene)]) -> bool {
    let (Ok(name), Some(dir)) = (std::env::var(SCENE), std::env::var_os(DIR)) else {
        return false;
    };
    let dir = PathBuf::from(dir);
    let (_, scene) = scenes.iter().find(|(known, _)| *known == name).unwrap();
    // The id is what proves to the parent that its own child got here.
    note(&dir, &format!("ran {}", std::process::id()));
    scene(&dir);
    note(&dir, "returned");
    true
}

/// Adds a line to what the parent reads. One write each, so threads do not mix their lines.
pub fn note(dir: &Path, line: &str) {
    let mut notes = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("notes"))
        .unwrap();
    notes.write_all(format!("{line}\n").as_bytes()).unwrap();
}

/// Notes the moment just before the child crashes, from which [`Ended::took`] counts.
pub fn crashing(dir: &Path) {
    fs::write(dir.join("crashing"), "").unwrap();
}

/// How a child ended.
pub struct Ended {
    pub status: ExitStatus,
    /// What it noted after it said that it ran.
    pub notes: Vec<String>,
    /// From [`crashing`] to its end.
    pub took: Option<Duration>,
    dir: tempfile::TempDir,
}

impl Ended {
    /// The child's folder.
    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    /// Whether the child noted `line`.
    pub fn noted(&self, line: &str) -> bool {
        self.notes.iter().any(|note| note == line)
    }
}

/// A child process, killed when dropped so that a failed test leaves none behind.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Plays `scene` in a child with an empty folder and nothing of the user's in reach. Fails when the
/// child outlives a minute or never ran the scene.
pub fn play(scene: &str) -> Ended {
    play_in(tempfile::tempdir().unwrap(), scene)
}

/// [`play`] in the folder `dir`.
pub fn play_in(dir: tempfile::TempDir, scene: &str) -> Ended {
    // A file and not a pipe, which a child could fill and then wait for its reader.
    let out = File::create(dir.path().join("out")).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    // Made here, since a window may want the user's folders.
    let home = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    for name in ["HOME", "USERPROFILE", "LOCALAPPDATA", "XDG_STATE_HOME"] {
        command.env(name, &home);
    }
    command
        .env(SCENE, scene)
        .env(DIR, dir.path())
        .env("RUST_BACKTRACE", "0")
        .stdin(Stdio::null())
        .stdout(out.try_clone().unwrap())
        .stderr(out);
    let started = Instant::now();
    let mut child = Running(command.spawn().unwrap());
    let status = loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            break Some(status);
        }
        if started.elapsed() > LIFE {
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let took = fs::metadata(dir.path().join("crashing"))
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|at| SystemTime::now().duration_since(at).ok());
    let notes = fs::read_to_string(dir.path().join("notes")).unwrap_or_default();
    let mut notes: Vec<String> = notes.lines().map(str::to_owned).collect();
    // Said for every child, passed or not: a person reads from it what this system does.
    let end = status.map_or("still running".to_owned(), |status| status.to_string());
    let mut said = format!(
        "child {scene} on {}: {end} after {} ms; it noted {notes:?}",
        std::env::consts::OS,
        started.elapsed().as_millis()
    );
    let out = fs::read_to_string(dir.path().join("out")).unwrap_or_default();
    for line in out.lines() {
        said.push_str("\n  | ");
        said.push_str(line);
    }
    // In one piece, since other children may be told of at the same time.
    println!("{said}");
    let ran = format!("ran {}", child.0.id());
    assert_eq!(notes.first(), Some(&ran), "the child never ran the scene");
    notes.remove(0);
    Ended {
        status: status.expect("the child never ended"),
        notes,
        took,
        dir,
    }
}
