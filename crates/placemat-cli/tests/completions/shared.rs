//! The folder the shells are driven in, the rows they must all meet, and how one is run.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub const WORDS: [&str; 5] = ["open", "completions", "export", "mcp", "help"];
pub const PATHS: [&str; 6] = [
    "alpha.board",
    "other.board",
    "my board.board",
    "-odd.board",
    "sub",
    "old",
];
pub const EXPORT_FLAGS: [&str; 7] = [
    "-f", "--format", "-o", "--output", "--scale", "-h", "--help",
];

pub const MCP_FLAGS: [&str; 3] = ["--read-only", "-h", "--help"];

/// A line up to the cursor and exactly what must be offered there.
pub type Row = (&'static str, Vec<&'static str>);

/// The rows every shell must meet, however it is driven.
pub fn rows() -> Vec<Row> {
    let everything = WORDS.iter().chain(&PATHS).copied().collect();
    vec![
        ("placemat ", everything),
        ("placemat o", vec!["open", "other.board", "old"]),
        ("placemat open ", PATHS.to_vec()),
        ("placemat open -- ", PATHS.to_vec()),
        ("placemat -- ", PATHS.to_vec()),
        (
            "placemat completions ",
            vec!["bash", "fish", "powershell", "zsh"],
        ),
        ("placemat completions bash ", vec![]),
        ("placemat a.board ", vec![]),
        ("placemat open alpha.board ", vec![]),
        ("placemat -", vec!["-h", "--help", "-V", "--version"]),
        ("placemat open -", vec!["-h", "--help"]),
        ("placemat completions -", vec!["-h", "--help"]),
        ("placemat help ", WORDS.to_vec()),
        ("placemat help open ", vec![]),
        ("placemat open -- -", vec!["-odd.board"]),
        ("placemat open my", vec!["my board.board"]),
        ("placemat open n", vec![]),
        ("placemat open sub/", vec!["deep.board"]),
        ("placemat export ", PATHS.to_vec()),
        ("placemat export -", EXPORT_FLAGS.to_vec()),
        ("placemat export alpha.board ", vec![]),
        ("placemat export alpha.board -", EXPORT_FLAGS.to_vec()),
        ("placemat export alpha.board -f ", vec!["svg", "png"]),
        ("placemat export -f png ", PATHS.to_vec()),
        ("placemat export -f png alpha.board ", vec![]),
        (
            "placemat export alpha.board -o ",
            vec!["shot.svg", "shot.png", "sub", "old"],
        ),
        ("placemat export alpha.board --scale ", vec!["1", "2"]),
        ("placemat export --format=png ", PATHS.to_vec()),
        ("placemat export -- -", vec!["-odd.board"]),
        // bash cuts `a=b.board` into three words; it is one board all the same.
        ("placemat export a=b.board -f ", vec!["svg", "png"]),
        ("placemat mcp ", vec!["sub", "old"]),
        ("placemat mcp s", vec!["sub"]),
        ("placemat mcp -", MCP_FLAGS.to_vec()),
        ("placemat mcp --read-only ", vec!["sub", "old"]),
        ("placemat mcp -- ", vec!["sub", "old"]),
        ("placemat mcp sub ", vec![]),
        ("placemat mcp sub -", MCP_FLAGS.to_vec()),
        ("placemat help mcp ", vec![]),
    ]
}

pub fn support(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/shell")
        .join(name)
}

/// A directory with boards, files that are not boards, and folders, plus a `home` that
/// stands in for the user's so no real configuration is read or written.
pub fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    for folder in ["work/sub", "work/old", "home"] {
        std::fs::create_dir_all(dir.path().join(folder)).unwrap();
    }
    for file in [
        "alpha.board",
        "other.board",
        "my board.board",
        "-odd.board",
        "notes.txt",
        "omit.txt",
        "sub/deep.board",
        "sub/x.txt",
        "shot.svg",
        "shot.png",
    ] {
        std::fs::write(work.join(file), "").unwrap();
    }
    dir
}

pub fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|file| file.is_file())
}

/// The shell's path, or `None` after a printed line when it is not installed. With
/// `PLACEMAT_REQUIRE_SHELLS=1` a missing shell fails the test instead.
pub fn shell_or_skip(test: &str, name: &str) -> Option<PathBuf> {
    let found = on_path(name);
    if found.is_none() {
        skip(test, &format!("{name} is not on PATH"));
    }
    found
}

/// Says on stderr why a shell was not driven, or fails when every shell is required.
pub fn skip(test: &str, why: &str) {
    let required = std::env::var_os("PLACEMAT_REQUIRE_SHELLS").is_some_and(|v| v == "1");
    assert!(!required, "{why} and PLACEMAT_REQUIRE_SHELLS=1");
    // Written past the test harness's capture, so a skip shows in every log.
    let line = format!("\nSKIPPED {test}: {why}, so this shell was not driven\n");
    std::io::stderr().write_all(line.as_bytes()).unwrap();
}

/// How long a shell may run before it counts as hung. Windows PowerShell 5.1 can need most of
/// a minute to start on a fresh CI machine, so this leaves it plenty of room.
const HUNG_AFTER: Duration = Duration::from_secs(180);

/// Runs `command` to its end and returns what it printed. A run that outlasts the limit
/// is stopped and fails, so a shell that waits for input cannot hang the suite.
#[cfg(unix)]
pub fn finish(command: Command, dir: &Path) -> String {
    run(command, dir).unwrap_or_else(|why| panic!("{why}"))
}

/// The same, with a failed run described rather than a panic, so a caller can add to it.
pub fn run(mut command: Command, dir: &Path) -> Result<String, String> {
    let (out, err) = (dir.join("stdout"), dir.join("stderr"));
    command
        .stdout(std::fs::File::create(&out).unwrap())
        .stderr(std::fs::File::create(&err).unwrap());
    let mut child = command.spawn().unwrap();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > HUNG_AFTER {
            child.kill().unwrap();
            child.wait().unwrap();
            return Err(format!(
                "{command:?} did not end within {HUNG_AFTER:?}; it printed\n{}\nand on stderr\n{}",
                printed(&out),
                printed(&err)
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let (out, err) = (printed(&out), printed(&err));
    if !status.success() {
        return Err(format!("{command:?}: {status}\n{err}\n{out}"));
    }
    Ok(out)
}

/// What a file holds; a shell on Windows may print in the console's code page, not UTF-8.
fn printed(file: &Path) -> String {
    String::from_utf8_lossy(&std::fs::read(file).unwrap()).into_owned()
}
