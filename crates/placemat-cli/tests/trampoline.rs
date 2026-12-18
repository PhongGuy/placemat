//! The built `placemat` beside a stand-in `placemat-app`: what reaches the app, and the exit
//! codes. No libtest: the stand-in is this binary, copied beside the command line, and started
//! with `PLACEMAT_CLI_TEST_RECORD` set it records its arguments and exits. Takes name filters
//! and `--list`; a failing check panics.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::missing_assert_message
)]

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const RECORD: &str = "PLACEMAT_CLI_TEST_RECORD";
const EXIT: &str = "PLACEMAT_CLI_TEST_EXIT";
const LINGER: &str = "PLACEMAT_CLI_TEST_LINGER_MS";
const EXE: &str = std::env::consts::EXE_SUFFIX;
/// How long a detached start on Windows may take, and how long a wrong start is given to show.
const STARTED: Duration = Duration::from_secs(if cfg!(windows) { 20 } else { 0 });
const SETTLED: Duration = Duration::from_millis(if cfg!(windows) { 500 } else { 0 });

/// The stand-in app: each argument's bytes and a NUL go to the record file, written beside
/// and renamed so a waiting test never reads half of it.
fn stand_in(record: &OsStr) -> ! {
    std::fs::write(
        Path::new(record).with_extension("pid"),
        std::process::id().to_string(),
    )
    .unwrap();
    let mut bytes = Vec::new();
    for arg in std::env::args_os().skip(1) {
        bytes.extend_from_slice(arg.as_encoded_bytes());
        bytes.push(0);
    }
    let part = Path::new(record).with_extension("part");
    std::fs::write(&part, bytes).unwrap();
    std::fs::rename(&part, record).unwrap();
    let number = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    std::thread::sleep(Duration::from_millis(number(LINGER).unwrap_or(0)));
    std::process::exit(number(EXIT).unwrap_or(0) as i32)
}

struct Install {
    dir: tempfile::TempDir,
    cli: PathBuf,
}

impl Install {
    /// A fresh directory holding a copy of the command line and, when `with_app`, the stand-in.
    fn new(with_app: bool) -> Install {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join(format!("placemat{EXE}"));
        std::fs::copy(env!("CARGO_BIN_EXE_placemat"), &cli).unwrap();
        if with_app {
            let app = dir.path().join(format!("placemat-app{EXE}"));
            std::fs::copy(std::env::current_exe().unwrap(), app).unwrap();
        }
        Install { dir, cli }
    }

    fn record(&self) -> PathBuf {
        self.dir.path().join("record")
    }

    fn command(&self, program: &Path, args: &[OsString]) -> Command {
        let mut command = Command::new(program);
        command.args(args).env(RECORD, self.record()).env(EXIT, "7");
        command
    }

    fn run(&self, args: &[OsString]) -> Output {
        self.command(&self.cli, args).output().unwrap()
    }

    /// What the stand-in recorded within `wait`, or `None` when it never ran.
    fn recorded(&self, wait: Duration) -> Option<Vec<u8>> {
        let deadline = Instant::now() + wait;
        loop {
            if let Ok(bytes) = std::fs::read(self.record()) {
                return Some(bytes);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn os(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn joined(args: &[OsString]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for arg in args {
        bytes.extend_from_slice(arg.as_encoded_bytes());
        bytes.push(0);
    }
    bytes
}

fn arguments_reach_the_app_unchanged() {
    let rows: [&[&str]; 5] = [
        &[],
        &["a.board"],
        &["--", "-notes.board"],
        &["--", "open"],
        &["dir with space/\u{fc} \"q\".board", "--"],
    ];
    for row in rows {
        let install = Install::new(true);
        let args = os(row);
        let out = install.run(&args);
        assert_eq!(
            install.recorded(STARTED),
            Some(joined(&args)),
            "{row:?}: {out:?}"
        );
        let code = if cfg!(windows) { 0 } else { 7 };
        assert_eq!(out.status.code(), Some(code), "{row:?}");
    }
}

fn non_utf8_bytes_survive() {
    #[cfg(unix)]
    let raw = {
        use std::os::unix::ffi::OsStringExt as _;
        OsString::from_vec(b"caf\xff.board".to_vec())
    };
    #[cfg(windows)]
    let raw = {
        use std::os::windows::ffi::OsStringExt as _;
        OsString::from_wide(&[0x63, 0xd800, 0x2e, 0x62])
    };
    let install = Install::new(true);
    let args = vec![OsString::from("--"), raw];
    let out = install.run(&args);
    assert_eq!(install.recorded(STARTED), Some(joined(&args)), "{out:?}");
}

fn help_and_version_need_no_app() {
    let install = Install::new(false);
    let help = install.run(&os(&["--help"]));
    assert_eq!(help.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&help.stdout),
        format!("{}\n", placemat_core::launch::usage("placemat"))
    );
    let version = install.run(&os(&["-V", "--bogus"]));
    assert_eq!(version.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&version.stdout),
        format!("placemat {}\n", env!("CARGO_PKG_VERSION"))
    );
    assert!(help.stderr.is_empty() && version.stderr.is_empty());
}

fn usage_errors_exit_2() {
    let install = Install::new(true);
    let rows: [(&[&str], &str); 3] = [
        (&["--bogus"], "placemat: unknown option '--bogus'"),
        (
            &["a.board", "b.board"],
            "placemat: unexpected argument b.board\n",
        ),
        (&["open", "extra"], "placemat: unexpected argument extra\n"),
    ];
    for (row, first) in rows {
        let out = install.run(&os(row));
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{row:?}: {err}");
        assert!(err.starts_with(first), "{row:?}: {err}");
        assert!(
            err.contains("\n\nUsage: placemat [PATH]\n"),
            "{row:?}: {err}"
        );
        assert!(out.stdout.is_empty(), "{row:?}");
    }
    assert_eq!(
        install.recorded(SETTLED),
        None,
        "a usage error started the app"
    );
}

fn reserved_words_exit_2() {
    let install = Install::new(true);
    for word in placemat_cli::RESERVED {
        let out = install.run(&os(&[word]));
        assert_eq!(out.status.code(), Some(2), "{word}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!("placemat: '{word}' is not available in this version\n")
        );
    }
    assert_eq!(
        install.recorded(SETTLED),
        None,
        "a reserved word started the app"
    );
}

fn a_missing_app_exits_1() {
    let lone = Install::new(false);
    // A complete install elsewhere, offered as the working directory and the whole PATH.
    let decoy = Install::new(true);
    let out = lone
        .command(&lone.cli, &os(&["a.board"]))
        .current_dir(decoy.dir.path())
        .env("PATH", decoy.dir.path())
        .env(RECORD, decoy.record())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    let looked_for = std::fs::canonicalize(lone.dir.path())
        .unwrap()
        .join(format!("placemat-app{EXE}"));
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.starts_with("placemat: cannot start "), "{err}");
    assert!(err.contains(&looked_for.display().to_string()), "{err}");
    assert_eq!(decoy.recorded(SETTLED), None, "the decoy was started");
}

#[cfg(unix)]
fn a_link_to_the_cli_finds_the_real_app() {
    use std::os::unix::fs::PermissionsExt as _;
    let install = Install::new(true);
    let elsewhere = tempfile::tempdir().unwrap();
    let link = elsewhere.path().join("placemat");
    std::os::unix::fs::symlink(&install.cli, &link).unwrap();
    // Planted beside the link and runnable: started, it would leave `ran` beside itself.
    let planted = elsewhere.path().join("placemat-app");
    std::fs::write(&planted, "#!/bin/sh\n: >\"$0.ran\"\nexit 9\n").unwrap();
    std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o755)).unwrap();
    let args = os(&["a.board"]);
    let out = install.command(&link, &args).output().unwrap();
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    assert_eq!(install.recorded(STARTED), Some(joined(&args)));
    assert!(
        !planted.with_extension("ran").exists(),
        "the app planted beside the link was started"
    );
}

// Never `output()` here: the app inherits the streams, and a pipe would hold this test until
// the app exits. The app is the stand-in, asleep for a minute, and is killed at the end.
#[cfg(windows)]
fn the_cli_returns_while_the_app_runs() {
    use std::process::Stdio;
    let install = Install::new(true);
    let mut cli = install
        .command(&install.cli, &os(&["a.board"]))
        .env(LINGER, "60000")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = cli.try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "the command line waited for the app"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(0));
    assert_eq!(install.recorded(STARTED), Some(joined(&os(&["a.board"]))));
    let pid = std::fs::read_to_string(install.record().with_extension("pid")).unwrap();
    let alive = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&alive.stdout).contains(&pid),
        "the app had already exited"
    );
    let killed = Command::new("taskkill")
        .args(["/F", "/PID", &pid])
        .status()
        .unwrap();
    assert!(killed.success(), "the stand-in app was left running");
}

type Check = (&'static str, fn());

fn checks() -> Vec<Check> {
    vec![
        (
            "arguments_reach_the_app_unchanged",
            arguments_reach_the_app_unchanged,
        ),
        ("non_utf8_bytes_survive", non_utf8_bytes_survive),
        ("help_and_version_need_no_app", help_and_version_need_no_app),
        ("usage_errors_exit_2", usage_errors_exit_2),
        ("reserved_words_exit_2", reserved_words_exit_2),
        ("a_missing_app_exits_1", a_missing_app_exits_1),
        #[cfg(unix)]
        (
            "a_link_to_the_cli_finds_the_real_app",
            a_link_to_the_cli_finds_the_real_app,
        ),
        #[cfg(windows)]
        (
            "the_cli_returns_while_the_app_runs",
            the_cli_returns_while_the_app_runs,
        ),
    ]
}

fn main() {
    if let Some(record) = std::env::var_os(RECORD) {
        stand_in(&record)
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let filters: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
    let all = checks();
    let chosen: Vec<&Check> = all
        .iter()
        .filter(|(name, _)| filters.is_empty() || filters.iter().any(|f| name.contains(f.as_str())))
        .collect();
    if args.iter().any(|a| a == "--list") {
        for (name, _) in &chosen {
            println!("{name}: test");
        }
        return;
    }
    for (name, check) in &chosen {
        println!("test {name} ...");
        check();
        println!("test {name} ... ok");
    }
    let skipped = all.len() - chosen.len();
    println!(
        "\ntest result: ok. {} passed; 0 failed; {skipped} filtered out",
        chosen.len()
    );
}
