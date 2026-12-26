//! The built `placemat` beside a stand-in `placemat-app`: which lines start the app, what it
//! is handed, and the exit codes. No libtest: the stand-in is this binary, copied beside the
//! command line, and started with `PLACEMAT_CLI_TEST_RECORD` set it records its arguments and
//! exits. Takes name filters and `--list`; a failing check panics.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::missing_assert_message
)]

use std::ffi::{OsStr, OsString};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const RECORD: &str = "PLACEMAT_CLI_TEST_RECORD";
const EXIT: &str = "PLACEMAT_CLI_TEST_EXIT";
const LINGER: &str = "PLACEMAT_CLI_TEST_LINGER_MS";
const EXE: &str = std::env::consts::EXE_SUFFIX;
/// How long a detached start may take, and how long a wrong start is given to show.
const STARTED: Duration = Duration::from_secs(20);
const SETTLED: Duration = Duration::from_millis(500);

/// The stand-in app: each argument's bytes and a NUL go to the record file, written beside
/// and renamed so a waiting test never reads half of it.
fn stand_in(record: &OsStr) -> ! {
    std::fs::write(
        Path::new(record).with_extension("pid"),
        std::process::id().to_string(),
    )
    .unwrap();
    // What the stand-in was started as, for the checks of a restart through an image.
    let arg0 = std::env::args_os().next().unwrap_or_default();
    std::fs::write(
        Path::new(record).with_extension("arg0"),
        arg0.as_encoded_bytes(),
    )
    .unwrap();
    // An app may log to streams that lead nowhere: a write there may fail, but must neither end
    // the process nor reach the caller.
    let _ = writeln!(std::io::stdout(), "stand-in stdout");
    let _ = writeln!(std::io::stderr(), "stand-in stderr");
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

    // A display is named because the command line refuses to start the
    // app without one on Linux, and CI has none; the stand-in never connects to it.
    fn command(&self, program: &Path, args: &[OsString]) -> Command {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(self.work())
            .env_remove("APPDIR")
            .env_remove("APPIMAGE")
            .env(RECORD, self.record())
            .env("DISPLAY", ":0");
        command
    }

    /// The directory the command line runs in, spelled the way the OS reports it.
    fn work(&self) -> PathBuf {
        let dir = self.dir.path().join("work");
        std::fs::create_dir_all(&dir).unwrap();
        if cfg!(unix) {
            std::fs::canonicalize(dir).unwrap()
        } else {
            dir
        }
    }

    /// An empty file in the working directory, and the vector the app must receive for it.
    /// `name` is split at `/` and joined a component at a time, so the expected path carries
    /// the separator the OS reports.
    fn board(&self, name: &str) -> Vec<u8> {
        let path = name
            .split('/')
            .fold(self.work(), |dir, part| dir.join(part));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "").unwrap();
        joined(&[OsString::from("--"), path.into_os_string()])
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

fn the_app_gets_the_absolute_path_after_a_separator() {
    let rows: [(&[&str], &str); 6] = [
        (&["a.board"], "a.board"),
        (&["open", "a.board"], "a.board"),
        (&["open", "--", "-notes.board"], "-notes.board"),
        (&["--", "open"], "open"),
        (&["./open"], "open"),
        (
            &["dir with space/\u{fc} q.board"],
            "dir with space/\u{fc} q.board",
        ),
    ];
    for (row, name) in rows {
        let install = Install::new(true);
        let want = install.board(name);
        let out = install.run(&os(row));
        assert_eq!(out.status.code(), Some(0), "{row:?}: {out:?}");
        assert!(
            out.stdout.is_empty() && out.stderr.is_empty(),
            "{row:?}: {out:?}"
        );
        assert_eq!(install.recorded(STARTED), Some(want), "{row:?}");
    }
}

fn no_argument_starts_the_app_with_none() {
    let install = Install::new(true);
    let out = install.run(&[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(install.recorded(STARTED), Some(Vec::new()));
}

// macOS file systems refuse names that are not UTF-8, so there is no such file to open there.
#[cfg(not(target_os = "macos"))]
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
    let path = install.work().join(&raw);
    std::fs::write(&path, "").unwrap();
    let out = install.run(&[raw]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        install.recorded(STARTED),
        Some(joined(&[OsString::from("--"), path.into_os_string()]))
    );
}

fn help_and_version_need_no_app() {
    let install = Install::new(false);
    for row in [&["--help"][..], &["help"]] {
        let help = install.run(&os(row));
        let text = String::from_utf8_lossy(&help.stdout);
        assert_eq!(help.status.code(), Some(0), "{row:?}");
        assert!(text.contains("Usage: placemat"), "{text}");
        assert!(
            text.contains("Exit status 0 means the app was started"),
            "{text}"
        );
        assert!(help.stderr.is_empty(), "{row:?}");
    }
    let version = install.run(&os(&["-V"]));
    assert_eq!(version.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&version.stdout),
        format!("placemat {}\n", env!("CARGO_PKG_VERSION"))
    );
    assert!(version.stderr.is_empty());
}

fn usage_errors_exit_2() {
    let install = Install::new(true);
    install.board("a.board");
    install.board("b.board");
    let rows: [&[&str]; 8] = [
        &["--bogus"],
        &["a.board", "b.board"],
        &["open"],
        &["open", "a.board", "b.board"],
        &["completions"],
        &["completions", "tcsh"],
        &["completions", "pwsh"],
        &["export"],
    ];
    for row in rows {
        let out = install.run(&os(row));
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{row:?}: {err}");
        assert!(err.starts_with("error:"), "{row:?}: {err}");
        assert!(out.stdout.is_empty(), "{row:?}");
    }
    assert_eq!(
        install.recorded(SETTLED),
        None,
        "a usage error started the app"
    );
}

fn words_kept_for_later_exit_2() {
    let install = Install::new(true);
    for word in ["update"] {
        for rest in [&[][..], &["--help"], &["x", "-y"]] {
            let mut line = vec![word];
            line.extend_from_slice(rest);
            let out = install.run(&os(&line));
            assert_eq!(out.status.code(), Some(2), "{line:?}");
            assert_eq!(
                String::from_utf8_lossy(&out.stderr),
                format!("placemat: '{word}' is not available in this version\n"),
                "{line:?}"
            );
            assert!(out.stdout.is_empty(), "{line:?}");
        }
    }
    assert_eq!(
        install.recorded(SETTLED),
        None,
        "a kept word started the app"
    );
}

/// `placemat completions <shell>` with no display named, the way a login shell's start-up file
/// runs it.
fn completions(install: &Install, shell: &str) -> Command {
    let mut command = install.command(&install.cli, &os(&["completions", shell]));
    command.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
    command
}

fn completions_prints_a_script_and_starts_nothing() {
    let install = Install::new(true);
    let heads = [
        ("bash", "# bash completion for placemat"),
        ("fish", "# fish completion for placemat"),
        ("powershell", "# PowerShell completion for placemat"),
        ("zsh", "#compdef placemat\n"),
    ];
    for (shell, head) in heads {
        let out = completions(&install, shell).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{shell}: {out:?}");
        assert!(out.stderr.is_empty(), "{shell}: {out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.starts_with(head), "{shell}: {text}");
        assert!(text.ends_with('\n'), "{shell}: {text}");
    }
    assert_eq!(
        install.recorded(SETTLED),
        None,
        "completions started the app"
    );
    // The script needs no app beside the command line either.
    let alone = Install::new(false);
    let out = completions(&alone, "bash").output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

// `placemat completions bash | head -1`: the reader has gone, which is not an error to report.
#[cfg(unix)]
fn completions_into_a_closed_pipe_exits_0_in_silence() {
    let install = Install::new(false);
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let out = completions(&install, "bash")
        .stdout(writer)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
}

#[cfg(target_os = "linux")]
fn completions_onto_a_full_device_exits_1() {
    let install = Install::new(false);
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let out = completions(&install, "bash").stdout(full).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.starts_with("placemat: cannot write the completion script: ") && err.ends_with('\n'),
        "{err}"
    );
    assert_eq!(err.lines().count(), 1, "{err}");
}

fn refused_paths_exit_2_and_start_nothing() {
    let install = Install::new(true);
    let rows: [(&[&str], &str); 6] = [
        (&["nope.board"], r#"no such file or command "nope.board""#),
        (
            &["opn"],
            r#"no such file or command "opn"; did you mean 'open'?"#,
        ),
        (&["open", "nope.board"], r#"no such file "nope.board""#),
        (&[""], r#"no such file or command """#),
        (
            &["."],
            r#""." is a folder; folders open with pages, name a .board file"#,
        ),
        (
            &["open", "."],
            r#""." is a folder; folders open with pages, name a .board file"#,
        ),
    ];
    for (row, message) in rows {
        let out = install.run(&os(row));
        assert_eq!(out.status.code(), Some(2), "{row:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!("placemat: {message}\n"),
            "{row:?}"
        );
        assert!(out.stdout.is_empty(), "{row:?}");
    }
    assert_eq!(
        install.recorded(SETTLED),
        None,
        "a refused path started the app"
    );
}

fn a_missing_app_exits_1() {
    let lone = Install::new(false);
    // A complete install elsewhere, offered as the working directory and the whole PATH.
    let decoy = Install::new(true);
    std::fs::write(decoy.dir.path().join("a.board"), "").unwrap();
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
    let want = install.board("a.board");
    let elsewhere = tempfile::tempdir().unwrap();
    let link = elsewhere.path().join("placemat");
    std::os::unix::fs::symlink(&install.cli, &link).unwrap();
    // Planted beside the link and runnable: started, it would leave `ran` beside itself.
    let planted = elsewhere.path().join("placemat-app");
    std::fs::write(&planted, "#!/bin/sh\n: >\"$0.ran\"\nexit 9\n").unwrap();
    std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = install.command(&link, &os(&["a.board"])).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(install.recorded(STARTED), Some(want));
    assert!(
        !planted.with_extension("ran").exists(),
        "the app planted beside the link was started"
    );
}

#[cfg(target_os = "linux")]
fn no_display_exits_1() {
    const NO_DISPLAY: &str =
        "placemat: no graphical display (WAYLAND_DISPLAY or DISPLAY is not set)\n";
    let install = Install::new(true);
    install.board("a.board");
    for row in [&["a.board"][..], &[]] {
        let out = install
            .command(&install.cli, &os(row))
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{row:?}");
        assert_eq!(String::from_utf8_lossy(&out.stderr), NO_DISPLAY, "{row:?}");
    }
    // Help and a refused path still answer without a display.
    let help = install
        .command(&install.cli, &os(&["--help"]))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .unwrap();
    assert_eq!(help.status.code(), Some(0));
    let refused = install
        .command(&install.cli, &os(&["nope.board"]))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&refused.stderr),
        "placemat: no such file or command \"nope.board\"\n"
    );
    assert_eq!(install.recorded(SETTLED), None, "started without a display");
}

/// The stand-in's process id, once it has written it.
fn stand_in_pid(install: &Install) -> String {
    let file = install.record().with_extension("pid");
    let deadline = Instant::now() + STARTED;
    loop {
        if let Ok(pid) = std::fs::read_to_string(&file)
            && !pid.is_empty()
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "the stand-in never started");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn is_alive(pid: &str) -> bool {
    if cfg!(windows) {
        let list = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&list.stdout).contains(pid)
    } else {
        Command::new("kill")
            .args(["-0", pid])
            .status()
            .unwrap()
            .success()
    }
}

fn stop(pid: &str) {
    let stopped = if cfg!(windows) {
        Command::new("taskkill").args(["/F", "/PID", pid]).status()
    } else {
        Command::new("kill").arg(pid).status()
    };
    assert!(
        stopped.unwrap().success(),
        "the stand-in app was left running"
    );
}

// Null streams here, so this holds whatever the app inherits; the captured case is the next
// check. The app is the stand-in, asleep for a minute, and is stopped at the end.
fn the_cli_returns_while_the_app_runs() {
    use std::process::Stdio;
    let install = Install::new(true);
    let want = install.board("a.board");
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
    assert_eq!(install.recorded(STARTED), Some(want));
    let pid = stand_in_pid(&install);
    let alive = is_alive(&pid);
    // The app leads its own process group, so Ctrl-C at the prompt does not reach it.
    #[cfg(target_os = "linux")]
    let group = {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let after_name = stat.rsplit_once(')').unwrap().1;
        after_name.split_whitespace().nth(2).unwrap().to_owned()
    };
    stop(&pid);
    assert!(alive, "the app had already exited");
    #[cfg(target_os = "linux")]
    assert_eq!(group, pid, "the app shares the caller's process group");
}

// A caller that captures the command line's output is not held by the app. An app that held the
// pipe would keep `output()` waiting until its minute was over, so finding it alive is the proof.
fn captured_output_does_not_wait_for_the_app() {
    let install = Install::new(true);
    let want = install.board("a.board");
    let out = install
        .command(&install.cli, &os(&["a.board"]))
        .env(LINGER, "60000")
        .output()
        .unwrap();
    // The command line may return before the app has written its pid.
    let recorded = install.recorded(STARTED);
    let pid = stand_in_pid(&install);
    let alive = is_alive(&pid);
    if alive {
        stop(&pid);
    }
    assert!(alive, "the caller was held until the app exited");
    assert_eq!(recorded, Some(want), "the app did not start as asked");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        out.stdout.is_empty() && out.stderr.is_empty(),
        "the app wrote to the caller: {out:?}"
    );
}

type Check = (&'static str, fn());

#[cfg(target_os = "linux")]
fn inside_an_image_open_restarts_the_image_as_the_app() {
    // No app beside the command line: only the image can answer.
    let install = Install::new(false);
    let want = install.board("a.board");
    let outside = tempfile::tempdir().unwrap();
    let image = std::fs::canonicalize(outside.path())
        .unwrap()
        .join("Placemat.AppImage");
    std::fs::copy(std::env::current_exe().unwrap(), &image).unwrap();
    // APPDIR spelled through a link, as under a linked temp dir.
    let appdir = outside.path().join("appdir");
    std::os::unix::fs::symlink(install.dir.path(), &appdir).unwrap();
    let out = install
        .command(&install.cli, &os(&["open", "a.board"]))
        .env("APPDIR", &appdir)
        .env("APPIMAGE", &image)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(install.recorded(STARTED), Some(want));
    let arg0 = std::fs::read(install.record().with_extension("arg0")).unwrap();
    assert_eq!(String::from_utf8_lossy(&arg0), "placemat-app");
}

// A regression guard: this passes before the change and must keep passing.
#[cfg(target_os = "linux")]
fn a_stale_image_pair_starts_the_app_beside_the_command_line() {
    use std::os::unix::fs::PermissionsExt as _;
    let install = Install::new(true);
    let want = install.board("a.board");
    // What a terminal that is itself an AppImage leaves in the environment. Started, the
    // planted image would leave `Terminal.AppImage.ran` beside itself.
    let other = tempfile::tempdir().unwrap();
    let planted = other.path().join("Terminal.AppImage");
    std::fs::write(&planted, "#!/bin/sh\n: >\"$0.ran\"\nexit 9\n").unwrap();
    std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = install
        .command(&install.cli, &os(&["a.board"]))
        .env("APPDIR", other.path())
        .env("APPIMAGE", &planted)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(install.recorded(STARTED), Some(want));
    assert!(
        !other.path().join("Terminal.AppImage.ran").exists(),
        "the other image was started"
    );
}

fn checks() -> Vec<Check> {
    vec![
        (
            "the_app_gets_the_absolute_path_after_a_separator",
            the_app_gets_the_absolute_path_after_a_separator,
        ),
        (
            "no_argument_starts_the_app_with_none",
            no_argument_starts_the_app_with_none,
        ),
        #[cfg(not(target_os = "macos"))]
        ("non_utf8_bytes_survive", non_utf8_bytes_survive),
        ("help_and_version_need_no_app", help_and_version_need_no_app),
        ("usage_errors_exit_2", usage_errors_exit_2),
        ("words_kept_for_later_exit_2", words_kept_for_later_exit_2),
        (
            "completions_prints_a_script_and_starts_nothing",
            completions_prints_a_script_and_starts_nothing,
        ),
        #[cfg(unix)]
        (
            "completions_into_a_closed_pipe_exits_0_in_silence",
            completions_into_a_closed_pipe_exits_0_in_silence,
        ),
        #[cfg(target_os = "linux")]
        (
            "completions_onto_a_full_device_exits_1",
            completions_onto_a_full_device_exits_1,
        ),
        (
            "refused_paths_exit_2_and_start_nothing",
            refused_paths_exit_2_and_start_nothing,
        ),
        ("a_missing_app_exits_1", a_missing_app_exits_1),
        #[cfg(unix)]
        (
            "a_link_to_the_cli_finds_the_real_app",
            a_link_to_the_cli_finds_the_real_app,
        ),
        #[cfg(target_os = "linux")]
        ("no_display_exits_1", no_display_exits_1),
        (
            "the_cli_returns_while_the_app_runs",
            the_cli_returns_while_the_app_runs,
        ),
        (
            "captured_output_does_not_wait_for_the_app",
            captured_output_does_not_wait_for_the_app,
        ),
        #[cfg(target_os = "linux")]
        (
            "inside_an_image_open_restarts_the_image_as_the_app",
            inside_an_image_open_restarts_the_image_as_the_app,
        ),
        #[cfg(target_os = "linux")]
        (
            "a_stale_image_pair_starts_the_app_beside_the_command_line",
            a_stale_image_pair_starts_the_app_beside_the_command_line,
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
