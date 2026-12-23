//! The completion scripts: the words each one holds, and what bash, zsh and fish offer once
//! they have loaded theirs.

use clap::{CommandFactory as _, ValueEnum as _};
use placemat_cli::{Cli, Shell, completion_script};

/// The subcommands kept for a later version; no script may offer them.
const HIDDEN: [&str; 1] = ["update"];

/// What a script offers after a subcommand word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Board,
    Folder,
    Path,
    Shell,
    Subcommands,
}

/// The slot each visible subcommand has in the three scripts. A new subcommand gets a row
/// here and an arm in every script, or `every_visible_subcommand_has_a_slot` fails.
fn slot(word: &str) -> Option<Slot> {
    match word {
        "open" => Some(Slot::Path),
        "completions" => Some(Slot::Shell),
        "export" => Some(Slot::Board),
        "mcp" => Some(Slot::Folder),
        "help" => Some(Slot::Subcommands),
        _ => None,
    }
}

/// The subcommands the help lists, `help` among them, read from the clap definition.
fn visible() -> Vec<String> {
    let mut command = Cli::command();
    command.build();
    command
        .get_subcommands()
        .filter(|sub| !sub.is_hide_set())
        .map(|sub| sub.get_name().to_owned())
        .collect()
}

fn shell_names() -> Vec<String> {
    Shell::value_variants()
        .iter()
        .filter_map(|shell| shell.to_possible_value())
        .map(|value| value.get_name().to_owned())
        .collect()
}

/// The script cut at everything that is not a letter or a digit, so `update` is found as a
/// word of its own and never inside `updated`.
fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect()
}

#[test]
fn there_is_a_script_for_bash_fish_and_zsh() {
    assert_eq!(shell_names(), ["bash", "fish", "zsh"]);
    assert_eq!(visible(), ["open", "completions", "export", "mcp", "help"]);
}

#[test]
fn every_script_holds_the_visible_words_and_no_hidden_one() {
    for shell in Shell::value_variants() {
        let text = completion_script(*shell);
        let words = words(&text);
        for word in visible().iter().chain(&shell_names()) {
            assert!(
                words.contains(&word.as_str()),
                "{shell:?} lacks {word}:\n{text}"
            );
        }
        for word in HIDDEN {
            assert!(!words.contains(&word), "{shell:?} offers {word}:\n{text}");
        }
    }
}

#[test]
fn every_script_is_filled_in_and_ends_each_line_with_a_line_feed() {
    for shell in Shell::value_variants() {
        let text = completion_script(*shell);
        // A placeholder is capitals between two `@`.
        let unfilled = text.split('@').skip(1).any(|part| {
            !part.is_empty() && part.chars().all(|c| c.is_ascii_uppercase() || c == '_')
        });
        assert!(!unfilled, "{shell:?} has an unfilled placeholder:\n{text}");
        assert!(text.ends_with('\n'), "{shell:?}");
        assert!(!text.contains('\r'), "{shell:?}");
    }
}

#[test]
fn every_visible_subcommand_has_a_slot() {
    for word in visible() {
        let kind = slot(&word).unwrap_or_else(|| {
            panic!("{word} has no slot: decide what completes after it in each script")
        });
        let state = match kind {
            Slot::Board => "board",
            Slot::Folder => "root",
            Slot::Path => "path",
            Slot::Shell => "shell",
            Slot::Subcommands => "topic",
        };
        let arms = [
            (Shell::Bash, format!("top:{word}) slot={state} ;;")),
            (Shell::Zsh, format!("top:{word}) slot={state} ;;")),
            (
                Shell::Fish,
                format!("case top:{word}\n                set slot {state}\n"),
            ),
        ];
        for (shell, arm) in arms {
            let text = completion_script(shell);
            assert!(text.contains(&arm), "{shell:?} lacks `{arm}`:\n{text}");
        }
    }
}

/// Each shell is started with no configuration of the user's, in a directory of boards and
/// other files, and asked what it offers at the end of a line.
#[cfg(unix)]
mod driven {
    use std::ffi::OsStr;
    use std::io::Write as _;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use placemat_cli::{Shell, completion_script};

    const WORDS: [&str; 5] = ["open", "completions", "export", "mcp", "help"];
    const PATHS: [&str; 6] = [
        "alpha.board",
        "other.board",
        "my board.board",
        "-odd.board",
        "sub",
        "old",
    ];
    const EXPORT_FLAGS: [&str; 7] = [
        "-f", "--format", "-o", "--output", "--scale", "-h", "--help",
    ];

    const MCP_FLAGS: [&str; 3] = ["--read-only", "-h", "--help"];

    /// A line up to the cursor and exactly what must be offered there.
    type Row = (&'static str, Vec<&'static str>);

    /// The rows every shell must meet, however it is driven.
    fn rows() -> Vec<Row> {
        let everything = WORDS.iter().chain(&PATHS).copied().collect();
        vec![
            ("placemat ", everything),
            ("placemat o", vec!["open", "other.board", "old"]),
            ("placemat open ", PATHS.to_vec()),
            ("placemat open -- ", PATHS.to_vec()),
            ("placemat -- ", PATHS.to_vec()),
            ("placemat completions ", vec!["bash", "fish", "zsh"]),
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

    /// Rows whose last word is quoted; only a shell that reads the line itself can take them.
    fn quoted_rows() -> Vec<Row> {
        vec![
            ("placemat open my\\ b", vec!["my board.board"]),
            ("placemat open \"my b", vec!["my board.board"]),
            ("placemat my\\ board.board ", vec![]),
        ]
    }

    /// A row typed at a real TAB, with `|` where the cursor stands when it is not at the end:
    /// what is offered, and the line the shell is left with.
    type Edit = (&'static str, Vec<&'static str>, &'static str);

    /// Readline replaces the part of the word before the cursor and keeps the rest, so a TAB
    /// inside a word leaves its tail behind; bash does the same for its own completions.
    fn bash_edits() -> Vec<Edit> {
        let everything = WORDS.iter().chain(&PATHS).copied().collect();
        vec![
            ("placemat |alpha.board", everything, "placemat alpha.board"),
            (
                "placemat o|xyz",
                vec!["open", "other.board", "old"],
                "placemat oxyz",
            ),
            ("placemat ope|n x", vec!["open"], "placemat openn x"),
            (
                "placemat comp| bash",
                vec!["completions"],
                "placemat completions bash",
            ),
            (
                "placemat open al",
                vec!["alpha.board"],
                "placemat open alpha.board ",
            ),
            (
                "placemat open my",
                vec!["my board.board"],
                "placemat open my\\ board.board ",
            ),
            ("placemat open su", vec!["sub"], "placemat open sub/"),
            (
                "placemat -",
                vec!["-h", "--help", "-V", "--version"],
                "placemat -",
            ),
        ]
    }

    /// zsh completes the whole word the cursor is in, unless the user set it up otherwise.
    fn zsh_edits() -> Vec<Edit> {
        vec![
            (
                "placemat |alpha.board",
                vec!["alpha.board"],
                "placemat alpha.board ",
            ),
            ("placemat ope|n x", vec!["open"], "placemat open  x"),
            (
                "placemat comp| bash",
                vec!["completions"],
                "placemat completions  bash",
            ),
            (
                "placemat open al",
                vec!["alpha.board"],
                "placemat open alpha.board ",
            ),
            (
                "placemat open my",
                vec!["my board.board"],
                "placemat open my\\ board.board ",
            ),
            ("placemat open su", vec!["sub"], "placemat open sub/"),
        ]
    }

    fn support(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/shell")
            .join(name)
    }

    /// A directory with boards, files that are not boards, and folders, plus a `home` that
    /// stands in for the user's so no real configuration is read or written.
    fn fixture() -> tempfile::TempDir {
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

    fn on_path(name: &str) -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|file| file.is_file())
    }

    /// The shell's path, or `None` after a printed line when it is not installed. With
    /// `PLACEMAT_REQUIRE_SHELLS=1` a missing shell fails the test instead.
    fn shell_or_skip(test: &str, name: &str) -> Option<PathBuf> {
        let found = on_path(name);
        if found.is_none() {
            skip(test, &format!("{name} is not on PATH"));
        }
        found
    }

    /// The path of a bash the script supports, or `None` after a printed line. macOS ships
    /// bash 3.2, where the script registers nothing and there is no answer to compare.
    fn bash4_or_skip(test: &str) -> Option<PathBuf> {
        let bash = on_path("bash").expect("bash is on PATH on every unix this suite runs on");
        let asked = Command::new(&bash)
            .args([
                "--norc",
                "--noprofile",
                "-c",
                "echo \"${BASH_VERSINFO[0]}\"",
            ])
            .output()
            .unwrap();
        let major: u32 = String::from_utf8(asked.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        if major < 4 {
            skip(
                test,
                &format!("bash on PATH is version {major}, not 4 or newer"),
            );
            return None;
        }
        Some(bash)
    }

    /// Says on stderr why a shell was not driven, or fails when every shell is required.
    fn skip(test: &str, why: &str) {
        let required = std::env::var_os("PLACEMAT_REQUIRE_SHELLS").is_some_and(|v| v == "1");
        assert!(!required, "{why} and PLACEMAT_REQUIRE_SHELLS=1");
        // Written past the test harness's capture, so a skip shows in every log.
        let line = format!("\nSKIPPED {test}: {why}, so this shell was not driven\n");
        std::io::stderr().write_all(line.as_bytes()).unwrap();
    }

    /// `program` in the fixture's `work` folder with nothing of the user's environment but
    /// `PATH`, and `home` as every place a shell looks for its configuration.
    fn isolated(program: &Path, dir: &Path) -> Command {
        let home = dir.join("home");
        let mut command = Command::new(program);
        command
            .current_dir(dir.join("work"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &home)
            .env("ZDOTDIR", &home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("INPUTRC", "/dev/null")
            .env("HISTFILE", "/dev/null")
            .env("TERM", "dumb")
            .env("OUT", dir.join("out"))
            .stdin(Stdio::null());
        command
    }

    /// Runs `command` to its end and returns what it printed. A run that outlasts the limit
    /// is stopped and fails, so a shell that waits for input cannot hang the suite.
    fn finish(mut command: Command, dir: &Path) -> String {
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
            if started.elapsed() > Duration::from_secs(60) {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("{command:?} did not end within a minute");
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let err = std::fs::read_to_string(&err).unwrap();
        assert!(status.success(), "{command:?}: {status}\n{err}");
        std::fs::read_to_string(&out).unwrap()
    }

    /// The candidates of each row and the line it left, from text that ends every row with
    /// `==END`. A candidate is cut to its last path component and loses a folder's closing
    /// slash and anything after a tab (fish's description), so the three shells compare alike.
    fn answers(text: &str) -> Vec<(Vec<String>, Option<String>)> {
        let mut all = vec![];
        let mut row = vec![];
        let mut left = None;
        for line in text.lines() {
            if line == "==END" {
                row.sort();
                all.push((std::mem::take(&mut row), left.take()));
            } else if let Some(buffer) = line.strip_prefix("==LINE ") {
                left = Some(buffer.to_owned());
            } else {
                let name = line.split('\t').next().unwrap_or(line);
                let name = name.strip_suffix('/').unwrap_or(name);
                row.push(name.rsplit('/').next().unwrap_or(name).to_owned());
            }
        }
        assert!(row.is_empty(), "candidates after the last row: {row:?}");
        all
    }

    fn assert_rows(shell: &str, rows: &[Row], text: &str) {
        let got = answers(text);
        assert_eq!(got.len(), rows.len(), "{shell}: one answer per row\n{text}");
        for ((line, want), (got, _)) in rows.iter().zip(got) {
            let mut want: Vec<String> = want.iter().map(|w| (*w).to_owned()).collect();
            want.sort();
            assert_eq!(got, want, "{shell}: `{line}<TAB>`");
        }
    }

    /// The rows and then the edits, typed in one go: every candidate set, and for the edits
    /// the line each TAB left as well.
    fn assert_typed(shell: &str, edits: &[Edit], type_them: impl FnOnce(&[Row]) -> String) {
        let mut rows = all_rows();
        let first_edit = rows.len();
        rows.extend(edits.iter().map(|(line, want, _)| (*line, want.clone())));
        let text = type_them(&rows);
        assert_rows(shell, &rows, &text);
        let left = answers(&text).into_iter().skip(first_edit);
        for ((line, _, want), (_, got)) in edits.iter().zip(left) {
            assert_eq!(
                got.as_deref(),
                Some(*want),
                "{shell}: the line after `{line}<TAB>`"
            );
        }
    }

    fn lines(rows: &[Row]) -> impl Iterator<Item = &OsStr> {
        rows.iter().map(|(line, _)| OsStr::new(line))
    }

    /// Types every row into `inner`, an interactive shell on a pty that zsh opens, and
    /// returns what the shell's own completion answered to a real TAB.
    fn typed(zsh: &Path, inner: &str, setup: &str, dir: &Path, rows: &[Row]) -> String {
        let mut command = isolated(zsh, dir);
        command
            .arg("-f")
            .arg(support("tab.zsh"))
            .arg(inner)
            .arg(support(setup))
            .args(lines(rows));
        finish(command, dir);
        std::fs::read_to_string(dir.join("out")).unwrap()
    }

    fn all_rows() -> Vec<Row> {
        let mut rows = rows();
        rows.extend(quoted_rows());
        rows
    }

    /// What bash's function answers for every row when it is called the way bash calls it,
    /// with `separator` as the shell's `IFS` when one is given.
    fn called(test: &str, separator: Option<&str>) {
        let Some(bash) = bash4_or_skip(test) else {
            return;
        };
        let dir = fixture();
        let script = dir.path().join("placemat.bash");
        std::fs::write(&script, completion_script(Shell::Bash)).unwrap();
        let rows = rows();
        let mut command = isolated(&bash, dir.path());
        command
            .args(["--norc", "--noprofile"])
            .arg(support("call.bash"))
            .arg(&script)
            .args(lines(&rows));
        if let Some(separator) = separator {
            command.env("CALL_IFS", separator);
        }
        let text = finish(command, dir.path());
        // The registration names no fallback, so a row with no candidate offers no file.
        let (registration, answers) = text.split_once('\n').unwrap();
        assert_eq!(
            registration, "complete -F _placemat placemat",
            "the registration names an option"
        );
        assert_rows("bash", &rows, answers);
    }

    /// The rows prove nothing about a line with `=` in it unless the driver cuts it where bash
    /// does. The expected words were read from bash 5.3 at a real TAB.
    #[test]
    fn the_bash_driver_cuts_a_row_where_bash_does() {
        let bash = on_path("bash").expect("bash is on PATH on every unix this suite runs on");
        let dir = fixture();
        let stub = dir.path().join("words.bash");
        let function = "_placemat() { local IFS='|'; COMPREPLY=(\"${COMP_WORDS[*]}\"); }\n";
        std::fs::write(&stub, format!("{function}complete -F _placemat placemat\n")).unwrap();
        let rows = [
            (
                "placemat export --format=png ",
                "placemat|export|--format|=|png|",
            ),
            ("placemat export --format=p", "placemat|export|--format|=|p"),
            ("placemat export a=b.board ", "placemat|export|a|=|b.board|"),
            ("placemat export a:b.board ", "placemat|export|a|:|b.board|"),
            ("placemat export x==y:z ", "placemat|export|x|==|y|:|z|"),
            ("placemat open sub/", "placemat|open|sub/"),
        ];
        let mut command = isolated(&bash, dir.path());
        command
            .args(["--norc", "--noprofile"])
            .arg(support("call.bash"))
            .arg(&stub);
        command.args(rows.iter().map(|(line, _)| line));
        let text = finish(command, dir.path());
        let mut want = String::from("complete -F _placemat placemat\n");
        for (_, words) in rows {
            want.push_str(words);
            want.push_str("\n==END\n");
        }
        assert_eq!(text, want);
    }

    #[test]
    fn bash_answers_every_row_when_its_function_is_called() {
        called("bash_answers_every_row_when_its_function_is_called", None);
    }

    #[test]
    fn bash_answers_every_row_whatever_the_field_separator() {
        called(
            "bash_answers_every_row_whatever_the_field_separator",
            Some(":"),
        );
    }

    // macOS ships bash 3.2, which has neither builtin the script needs. Switching one off
    // stands in for it on a newer bash; on macOS this runs in 3.2 itself.
    #[test]
    fn bash_without_mapfile_registers_nothing_and_says_nothing() {
        let bash = on_path("bash").expect("bash is on PATH on every unix this suite runs on");
        let dir = fixture();
        let script = dir.path().join("placemat.bash");
        let text = completion_script(Shell::Bash);
        assert!(text.contains("Needs bash 4 or newer"), "{text}");
        std::fs::write(&script, text).unwrap();
        let mut command = isolated(&bash, dir.path());
        command
            .args(["--norc", "--noprofile", "-c"])
            .arg(
                "enable -n mapfile; source \"$1\" 2>&1; echo \"sourced $?\"; \
                 complete -p placemat 2>/dev/null; echo \"registered $?\"",
            )
            .arg("bash")
            .arg(&script);
        assert_eq!(finish(command, dir.path()), "sourced 0\nregistered 1\n");
    }

    #[test]
    fn bash_answers_every_row_at_a_real_tab() {
        let test = "bash_answers_every_row_at_a_real_tab";
        // zsh types the rows; the bash it types into is the one on PATH.
        let (Some(zsh), Some(_)) = (shell_or_skip(test, "zsh"), bash4_or_skip(test)) else {
            return;
        };
        let dir = fixture();
        let script = dir.path().join("placemat.bash");
        std::fs::write(&script, completion_script(Shell::Bash)).unwrap();
        let inner = format!(
            "SCRIPT={} bash --norc --noprofile -i",
            script.to_str().unwrap()
        );
        assert_typed("bash at a TAB", &bash_edits(), |rows| {
            typed(&zsh, &inner, "setup.bash", dir.path(), rows)
        });
    }

    /// zsh with the script loaded one of the two ways the README gives: as `_placemat` in a
    /// directory on `fpath`, or sourced once `compinit` has run.
    fn zsh_typed(test: &str, sourced: bool) {
        let Some(zsh) = shell_or_skip(test, "zsh") else {
            return;
        };
        let dir = fixture();
        let functions = dir.path().join("functions");
        std::fs::create_dir(&functions).unwrap();
        let script = functions.join("_placemat");
        std::fs::write(&script, completion_script(Shell::Zsh)).unwrap();
        let inner = if sourced {
            format!("SCRIPT={} zsh -f -i", script.to_str().unwrap())
        } else {
            format!("COMPLETION_DIR={} zsh -f -i", functions.to_str().unwrap())
        };
        assert_typed("zsh", &zsh_edits(), |rows| {
            typed(&zsh, &inner, "setup.zsh", dir.path(), rows)
        });
    }

    #[test]
    fn zsh_answers_every_row_at_a_real_tab() {
        zsh_typed("zsh_answers_every_row_at_a_real_tab", false);
    }

    #[test]
    fn zsh_answers_every_row_when_the_script_is_sourced() {
        zsh_typed("zsh_answers_every_row_when_the_script_is_sourced", true);
    }

    #[test]
    fn fish_answers_every_row() {
        let Some(fish) = shell_or_skip("fish_answers_every_row", "fish") else {
            return;
        };
        let dir = fixture();
        let script = dir.path().join("placemat.fish");
        std::fs::write(&script, completion_script(Shell::Fish)).unwrap();
        let rows = all_rows();
        let mut command = isolated(&fish, dir.path());
        command
            .arg("-N")
            .arg(support("rows.fish"))
            .arg(&script)
            .args(lines(&rows));
        let text = finish(command, dir.path());
        assert_rows("fish", &rows, &text);
    }
}
