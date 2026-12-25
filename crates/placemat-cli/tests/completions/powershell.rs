//! What Windows PowerShell 5.1 and PowerShell 7 offer once they have loaded the script. One
//! process answers every row, and a test reports all the rows that failed, not the first.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use super::shared::{PATHS, WORDS, fixture, rows, run, shell_or_skip, support};

const PLACEMAT: &str = env!("CARGO_BIN_EXE_placemat");

/// Where the cursor stands in a row, when that is not its end.
const CURSOR: char = '\u{2038}';

/// File names that would run something, or name another file, if a completion were not quoted.
const HOSTILE: [&str; 17] = [
    "a'b.board",
    "it\u{2019}s.board",
    "\u{2018}q\u{201b}.board",
    "$(New-Item pwned).board",
    "$x.board",
    "a;b.board",
    "a&b.board",
    "a`b.board",
    "a,b.board",
    "[x].board",
    "{x}.board",
    "(x).board",
    "@x.board",
    "#x.board",
    "%x%.board",
    "~x.board",
    "\u{2013}x.board",
];

/// Hostile names that Windows cannot store.
const HOSTILE_ON_UNIX: [&str; 4] = ["a\"b.board", "a|b.board", "a<b.board", "a>b.board"];

/// What PowerShell answered for one row.
#[derive(Debug, Default)]
struct Answer {
    line: String,
    /// How often the completer was called.
    called: u32,
    /// How many results it gave, an empty one included.
    produced: u32,
    strict: bool,
    /// The word and the parsed elements the completer was given.
    given: String,
    offers: Vec<Offer>,
    problems: Vec<String>,
}

/// One completion: its type, its text, and the arguments a command gets when it is accepted.
#[derive(Debug)]
struct Offer {
    kind: String,
    text: String,
    values: Vec<String>,
}

struct Session {
    /// The shell's name and the version it gave.
    shell: String,
    /// Windows PowerShell 5.1 rather than PowerShell 7.
    desktop: bool,
    registered: Vec<String>,
    /// Instructions that failed, each with its error.
    failed: Vec<String>,
    answers: Vec<Answer>,
}

/// What a row must be answered with.
#[derive(Clone, Copy)]
enum Want<'a> {
    /// These names in any order, each cut to its last path component.
    Names(&'a [&'a str]),
    /// This one completion: its text, and the argument it stands for.
    One(&'a str, &'a str),
    /// Nothing, because PowerShell never asks the completer.
    Unasked,
}

/// The failures of a session, gathered so that one run shows them all.
struct Report<'a> {
    session: &'a Session,
    next: usize,
    failures: Vec<String>,
}

impl<'a> Report<'a> {
    fn new(session: &'a Session) -> Self {
        Self {
            session,
            next: 0,
            failures: session.failed.clone(),
        }
    }

    /// Checks the next answer, which must be the one for `line`.
    fn check(&mut self, line: &str, want: Want<'_>, strict: bool) {
        let failed = &self.session.failed;
        let Some(answer) = self.session.answers.get(self.next) else {
            panic!("no answer for `{line}`: {failed:#?}");
        };
        self.next += 1;
        assert_eq!(
            answer.line,
            line.replace(CURSOR, ""),
            "the answers are out of step: {failed:#?}"
        );
        // PowerShell 5.1 never asks a completer about a word like `-` or `-f`.
        let want = if self.session.desktop && dash_word(line) {
            Want::Unasked
        } else {
            want
        };
        let mut wrong = vec![];
        if matches!(want, Want::Unasked) {
            if answer.called != 0 {
                wrong
                    .push("PowerShell asked the completer, which it is known not to do".to_owned());
            }
        } else if answer.called != 1 {
            wrong.push(format!("the completer was called {} times", answer.called));
        } else if answer.produced == 0 {
            wrong.push("the completer gave no result, not even an empty one".to_owned());
        } else if answer.strict != strict {
            wrong.push(format!("strict mode was {}", answer.strict));
        }
        match want {
            Want::Unasked => {
                if !answer.offers.is_empty() {
                    wrong.push("PowerShell offered something of its own".to_owned());
                }
            }
            Want::Names(names) => {
                let mut got: Vec<&str> = answer.offers.iter().map(Offer::name).collect();
                let mut names = names.to_vec();
                got.sort_unstable();
                names.sort_unstable();
                if got != names {
                    wrong.push(format!("expected {names:?}\n    got      {got:?}"));
                }
            }
            Want::One(text, value) => {
                let got: Vec<(&str, &[String])> = answer
                    .offers
                    .iter()
                    .map(|o| (o.text.as_str(), o.values.as_slice()))
                    .collect();
                if got != [(text, &[value.to_owned()][..])] {
                    wrong.push(format!(
                        "expected {text:?} standing for {value:?}\n    got      {got:?}"
                    ));
                }
            }
        }
        for offer in &answer.offers {
            if offer.kind != offer.expected_kind() {
                wrong.push(format!(
                    "{:?} is a {}, not a {}",
                    offer.text,
                    offer.kind,
                    offer.expected_kind()
                ));
            }
        }
        wrong.extend(answer.problems.iter().cloned());
        if !wrong.is_empty() {
            self.failures.push(format!(
                "`{line}<TAB>` (row {}, strict {strict})\n    {}\n    the completer was given {}\n    offers: {:?}",
                self.next,
                wrong.join("\n    "),
                answer.given,
                answer.offers,
            ));
        }
    }

    fn finish(self) {
        assert_eq!(
            self.next,
            self.session.answers.len(),
            "answers nobody checked"
        );
        assert!(
            self.failures.is_empty(),
            "{}: {} failures in {} rows\n\n{}\n",
            self.session.shell,
            self.failures.len(),
            self.next,
            self.failures.join("\n\n")
        );
    }
}

impl Offer {
    /// The argument it stands for, cut to its last path component.
    fn name(&self) -> &str {
        match self.values.as_slice() {
            [one] => one
                .rsplit(std::path::is_separator)
                .next()
                .unwrap_or_default(),
            _ => "(not one argument)",
        }
    }

    fn expected_kind(&self) -> &'static str {
        let name = self.name();
        if [".board", ".svg", ".png"].iter().any(|e| name.ends_with(e)) {
            "ProviderItem"
        } else if ["sub", "old", "my dir"].contains(&name) {
            "ProviderContainer"
        } else if name.starts_with('-') {
            "ParameterName"
        } else {
            "ParameterValue"
        }
    }
}

/// Whether the word being completed is one that Windows PowerShell 5.1 keeps to itself: it
/// starts with a dash, and is not two dashes and a letter.
fn dash_word(line: &str) -> bool {
    let word = line.rsplit(' ').next().unwrap_or_default();
    word.starts_with('-') && !(word.starts_with("--") && word.len() > 2)
}

/// Undoes the escapes the driver writes for the characters that end a field or a line.
fn unescape(field: &str) -> String {
    let mut text = String::new();
    let mut chars = field.chars();
    while let Some(c) = chars.next() {
        text.push(match (c, c == '\\') {
            (_, true) => match chars.next() {
                Some('t') => '\t',
                Some('r') => '\r',
                Some('n') => '\n',
                other => other.unwrap_or('\\'),
            },
            (c, false) => c,
        });
    }
    text
}

/// Runs `instructions` in one process of `shell`, with none of the user's settings, and
/// prints how long that took.
fn drive(test: &str, shell: &Path, dir: &Path, instructions: &[String]) -> Session {
    let home = dir.join("home");
    let (asked, answered) = (dir.join("instructions"), dir.join("answers"));
    std::fs::write(&asked, instructions.join("\n") + "\n").unwrap();
    // The command is on PATH, as it is for a user; without it PowerShell searches every
    // module for it first.
    let mut path = vec![Path::new(PLACEMAT).parent().unwrap().to_owned()];
    path.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let mut command = Command::new(shell);
    command.current_dir(dir.join("work")).env_clear();
    // PSModulePath stays out: one inherited from PowerShell 7 breaks 5.1.
    for name in [
        "SystemRoot",
        "SystemDrive",
        "windir",
        "PATHEXT",
        "ProgramFiles",
        "ProgramData",
        "TEMP",
        "TMP",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
        .env("PATH", std::env::join_paths(path).unwrap())
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("APPDATA", home.join("data"))
        .env("LOCALAPPDATA", home.join("data"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("PSModuleAnalysisCachePath", home.join("modules"))
        .env("TERM", "dumb")
        .env("POWERSHELL_TELEMETRY_OPTOUT", "1")
        .env("POWERSHELL_UPDATECHECK", "Off")
        .stdin(Stdio::null())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(support("rows.ps1"))
        .args([&asked, &answered])
        .arg(PLACEMAT)
        .arg(&home);
    let started = Instant::now();
    let ran = run(command, dir);
    let took = started.elapsed();
    let answers = std::fs::read_to_string(&answered).unwrap_or_default();
    if let Err(why) = ran {
        panic!(
            "{test}: stopped after {:.1} s\n{why}\nthe answers so far:\n{answers}",
            took.as_secs_f64()
        );
    }
    let session = read_session(&answers);
    let line = format!(
        "\nTIMED {test}: {} answered {} rows in {:.1} s\n",
        session.shell,
        session.answers.len(),
        took.as_secs_f64()
    );
    // Written past the test harness's capture, so the time shows in every log.
    std::io::Write::write_all(&mut std::io::stderr(), line.as_bytes()).unwrap();
    session
}

fn read_session(text: &str) -> Session {
    let mut session = Session {
        shell: String::new(),
        desktop: false,
        registered: vec![],
        failed: vec![],
        answers: vec![],
    };
    for line in text.lines() {
        let fields: Vec<String> = line.split('\t').map(unescape).collect();
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        match fields.as_slice() {
            ["shell", edition, version] => {
                session.shell = format!("PowerShell {version} ({edition})");
                session.desktop = *edition == "Desktop";
            }
            ["loaded", _, registered] => session.registered.push((*registered).to_owned()),
            ["failed", instruction, error] => {
                let error = error.replace('\n', "\n      ");
                session
                    .failed
                    .push(format!("instruction {instruction:?} failed\n      {error}"));
            }
            ["row", line, called, produced, strict, given] => session.answers.push(Answer {
                line: (*line).to_owned(),
                called: called.parse().unwrap(),
                produced: produced.parse().unwrap(),
                strict: *strict == "True",
                given: (*given).to_owned(),
                ..Answer::default()
            }),
            ["offer", kind, text, values @ ..] => {
                session.answers.last_mut().unwrap().offers.push(Offer {
                    kind: (*kind).to_owned(),
                    text: (*text).to_owned(),
                    values: values.iter().map(|v| (*v).to_owned()).collect(),
                });
            }
            ["problem", problem] => {
                let problem = problem.replace('\n', "\n      ");
                session.answers.last_mut().unwrap().problems.push(problem);
            }
            _ => panic!("the driver wrote {line:?}"),
        }
    }
    session
}

/// PowerShell counts the cursor's offset in UTF-16 units.
fn row(line: &str) -> String {
    let before = line.split(CURSOR).next().unwrap_or_default();
    let cursor = before.encode_utf16().count();
    format!("row\t{cursor}\t{}", line.replace(CURSOR, ""))
}

fn cd(folder: &Path) -> String {
    format!("cd\t{}", folder.to_str().unwrap())
}

/// PowerShell's single quotes, the way the script must write them.
fn quoted(text: &str) -> String {
    let mut quoted = String::from("'");
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}'..='\u{201b}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted + "'"
}

/// The shell is asked for by its name on this system.
fn find(test: &str, name: &str) -> Option<PathBuf> {
    shell_or_skip(test, &format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

/// A driver that took an error for "nothing offered" would pass every empty row, so completers
/// that go wrong in each way must show.
fn driver_notices(test: &str, name: &str) {
    let Some(shell) = find(test, name) else {
        return;
    };
    let dir = fixture();
    let line = "placemat open ";
    let mut instructions = vec![];
    for (stub, body) in [
        ("silent", ""),
        ("throws", "throw 'stub threw'"),
        ("reports", "Write-Error 'stub reported'; ''"),
        ("empty", "''"),
    ] {
        let file = dir.path().join(format!("{stub}.ps1"));
        let script = format!(
            "Register-ArgumentCompleter -Native -CommandName placemat -ScriptBlock {{ {body} }}\n"
        );
        std::fs::write(&file, script).unwrap();
        instructions.push(format!("load\t{}", file.to_str().unwrap()));
        instructions.push(row(line));
    }
    let session = drive(test, &shell, dir.path(), &instructions);
    let [silent, throws, reports, empty] = session.answers.as_slice() else {
        panic!(
            "{}: {:#?}\n{:#?}",
            session.shell, session.failed, session.answers
        );
    };
    let files = |answer: &Answer| answer.offers.iter().any(|o| o.name() == "notes.txt");
    let problem = |answer: &Answer, text: &str| answer.problems.iter().any(|p| p.contains(text));
    let mut wrong = vec![];
    if !files(silent) || !silent.problems.is_empty() {
        wrong.push("a completer that returns nothing must show PowerShell's own files");
    }
    if !problem(throws, "stub threw") {
        wrong.push("a completer that throws must be a problem");
    }
    if !problem(reports, "stub reported") {
        wrong.push("a completer that reports an error must be a problem");
    }
    if !empty.offers.is_empty() || !empty.problems.is_empty() {
        wrong.push("an empty completion must offer nothing, without a problem");
    }
    if session.answers.iter().any(|a| a.called != 1) {
        wrong.push("each completer must be called once");
    }
    assert!(
        wrong.is_empty(),
        "{}:\n{}\n{:#?}\n{:#?}",
        session.shell,
        wrong.join("\n"),
        session.failed,
        session.answers
    );
}

/// Every row, with the script loaded from `$PROFILE`'s line, and once more in strict mode.
/// The redirected file is what 5.1 writes in UTF-16.
fn answers_every_row(test: &str, name: &str) {
    let Some(shell) = find(test, name) else {
        return;
    };
    let dir = fixture();
    let home = dir.path().join("home");
    std::fs::write(home.join("at-home.board"), "").unwrap();
    std::fs::create_dir_all(dir.path().join("names/my dir")).unwrap();
    std::fs::write(dir.path().join("names/my dir/deep.board"), "").unwrap();

    let everything: Vec<&str> = WORDS.iter().chain(&PATHS).copied().collect();
    let full_path = format!("& {} ", quoted(PLACEMAT));
    let at_home = format!("{}/at-home.board", home.to_str().unwrap());
    let at_home_text = quoted(&at_home);
    let my_board = Want::One("'my board.board'", "my board.board");
    let mut table: Vec<(&str, Want<'_>)> = vec![
        ("placemat open my` b", my_board),
        ("placemat open \"my b", my_board),
        ("placemat open 'my b", my_board),
        ("placemat open 'my b'", my_board),
        ("placemat my` board.board ", Want::Names(&[])),
        ("placemat 'open' ", Want::Names(&PATHS)),
        ("placemat export --f", Want::One("--format", "--format")),
        ("placemat mcp --r", Want::One("--read-only", "--read-only")),
        ("placemat export -f", Want::One("-f", "-f")),
        (
            "placemat export --",
            Want::Names(&["--format", "--output", "--scale", "--help"]),
        ),
        ("placemat --", Want::Names(&["--help", "--version"])),
        // After `--` only a bare dash reaches the completer, in every version.
        ("placemat open -- -o", Want::Unasked),
        // A list is no path, and PowerShell hands over no word for it.
        ("placemat open alpha.board,", Want::Names(&[])),
        (
            "placemat open ALPH",
            Want::One("alpha.board", "alpha.board"),
        ),
        (
            "placemat open sub/d",
            Want::One("sub/deep.board", "sub/deep.board"),
        ),
        (
            "placemat open ../work/al",
            Want::One("../work/alpha.board", "../work/alpha.board"),
        ),
        ("placemat open alpha.board/", Want::Names(&[])),
        ("placemat open missing/", Want::Names(&[])),
        ("$x = 1; placemat open ", Want::Names(&PATHS)),
        ("placemat.exe ", Want::Names(&everything)),
        (&full_path, Want::Names(&everything)),
    ];
    // The home folder's path holds a character that needs quotes on some machines only.
    let home_is_bare = at_home
        .chars()
        .all(|c| c.is_alphanumeric() || "_.:/\\-".contains(c));
    let home_text = if home_is_bare {
        &at_home
    } else {
        &at_home_text
    };
    table.push(("placemat open ~/at", Want::One(home_text, &at_home)));
    // PowerShell expands the variable itself before it asks.
    table.push(("placemat open \"$HOME/at", Want::One(home_text, &at_home)));
    let shared = rows();
    table.extend(
        shared
            .iter()
            .map(|(line, want)| (*line, Want::Names(want.as_slice()))),
    );
    // In a folder whose own subfolder needs quotes, so the parser cuts the word in two.
    let mut cut = vec![
        ("placemat open ", Want::Names(&["my dir"])),
        (
            "placemat open 'my dir'/d",
            Want::One("'my dir/deep.board'", "my dir/deep.board"),
        ),
        (
            "placemat open \"my dir/",
            Want::One("'my dir/deep.board'", "my dir/deep.board"),
        ),
        // After accepting a folder the cursor stands before the closing quote.
        (
            "placemat open 'my dir/\u{2038}'",
            Want::One("'my dir/deep.board'", "my dir/deep.board"),
        ),
        (
            "placemat export 'my dir'/deep.board -f ",
            Want::Names(&["svg", "png"]),
        ),
    ];
    if cfg!(windows) {
        cut.push((
            "placemat open 'my dir'\\d",
            Want::One("'my dir\\deep.board'", "my dir\\deep.board"),
        ));
    }
    // A drive that holds no files: the words are offered, and nothing from the drive.
    let elsewhere = [
        ("placemat ", Want::Names(&WORDS)),
        ("placemat open ", Want::Names(&[])),
        ("placemat open P", Want::Names(&[])),
        ("placemat mcp ", Want::Names(&[])),
    ];
    let redirected = [
        ("placemat ", Want::Names(&everything)),
        ("placemat open my", my_board),
    ];

    let mut instructions = vec![];
    let mut expected = vec![];
    for (load, strict) in [("load\tpipe", false), ("strict\t", true)] {
        instructions.push(load.to_owned());
        for (folder, rows) in [
            (dir.path().join("work"), table.as_slice()),
            (dir.path().join("names"), cut.as_slice()),
            (PathBuf::from("Env:"), &elsewhere),
        ] {
            instructions.push(cd(&folder));
            for (line, want) in rows {
                instructions.push(row(line));
                expected.push((*line, *want, strict));
            }
        }
    }
    instructions.push(cd(&dir.path().join("work")));
    instructions.push("load\tredirect".to_owned());
    for (line, want) in redirected {
        instructions.push(row(line));
        expected.push((line, want, true));
    }

    let session = drive(test, &shell, dir.path(), &instructions);
    let registered = "native=True names=placemat";
    let mut report = Report::new(&session);
    if session.registered != [registered, registered] {
        report
            .failures
            .push(format!("registered {:?}", session.registered));
    }
    let file = std::fs::read(dir.path().join("placemat-completion.ps1")).unwrap_or_default();
    if session.desktop && !file.starts_with(&[0xff, 0xfe]) {
        let start = &file[..file.len().min(8)];
        report
            .failures
            .push(format!("the redirect wrote no UTF-16: {start:?}"));
    }
    for (line, want, strict) in expected {
        report.check(line, want, strict);
    }
    report.finish();
}

/// Accepting a completion must hand the command the file's name and do nothing else.
fn hostile_names_are_only_names(test: &str, name: &str) {
    let Some(shell) = find(test, name) else {
        return;
    };
    let dir = fixture();
    let folder = dir.path().join("names");
    std::fs::create_dir(&folder).unwrap();
    let mut names = HOSTILE.to_vec();
    if cfg!(unix) {
        names.extend(HOSTILE_ON_UNIX);
        // A name with a line break is never offered.
        std::fs::write(folder.join("line\nbreak.board"), "").unwrap();
    }
    for name in &names {
        std::fs::write(folder.join(name), "").unwrap();
    }
    let quotes: Vec<String> = names.iter().map(|name| quoted(name)).collect();
    let mut table: Vec<(String, Want<'_>)> =
        vec![("placemat open ".to_owned(), Want::Names(&names))];
    // Each name once more by itself, typed in quotes without the closing one.
    for (name, text) in names.iter().zip(&quotes) {
        let start = text.strip_suffix(".board'").unwrap();
        table.push((format!("placemat open {start}"), Want::One(text, name)));
    }
    table.push((
        "placemat open a``".to_owned(),
        Want::One("'a`b.board'", "a`b.board"),
    ));
    let mut instructions = vec!["load\tpipe".to_owned(), cd(&folder)];
    instructions.extend(table.iter().map(|(line, _)| row(line)));
    let session = drive(test, &shell, dir.path(), &instructions);
    let mut report = Report::new(&session);
    for (line, want) in table {
        report.check(&line, want, false);
    }
    for place in [&folder, &dir.path().join("work")] {
        let ran = place.join("pwned").exists() || place.join("pwned.board").exists();
        if ran {
            report
                .failures
                .push(format!("a file name ran a command in {}", place.display()));
        }
    }
    report.finish();
}

/// A folder that cannot be read offers nothing, and no error reaches the prompt.
#[cfg(unix)]
fn a_closed_folder_offers_nothing(test: &str, name: &str) {
    use std::os::unix::fs::PermissionsExt as _;

    let Some(shell) = find(test, name) else {
        return;
    };
    let dir = fixture();
    let closed = dir.path().join("work/sub");
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads it all the same, and there is nothing to see then.
    let readable = std::fs::read_dir(&closed).is_ok();
    let line = "placemat open sub/";
    let instructions = ["load\tpipe".to_owned(), row(line)];
    let session = drive(test, &shell, dir.path(), &instructions);
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();
    let want: &[&str] = if readable { &["deep.board"] } else { &[] };
    let mut report = Report::new(&session);
    report.check(line, Want::Names(want), false);
    report.finish();
}

#[test]
fn the_driver_notices_a_failing_completer_in_powershell_7() {
    driver_notices(
        "the_driver_notices_a_failing_completer_in_powershell_7",
        "pwsh",
    );
}

#[test]
fn powershell_7_answers_every_row() {
    answers_every_row("powershell_7_answers_every_row", "pwsh");
}

#[test]
fn powershell_7_runs_nothing_from_a_file_name() {
    hostile_names_are_only_names("powershell_7_runs_nothing_from_a_file_name", "pwsh");
}

#[cfg(unix)]
#[test]
fn powershell_7_offers_nothing_from_a_closed_folder() {
    a_closed_folder_offers_nothing("powershell_7_offers_nothing_from_a_closed_folder", "pwsh");
}

#[cfg(windows)]
#[test]
fn the_driver_notices_a_failing_completer_in_windows_powershell() {
    driver_notices(
        "the_driver_notices_a_failing_completer_in_windows_powershell",
        "powershell",
    );
}

#[cfg(windows)]
#[test]
fn windows_powershell_answers_every_row() {
    answers_every_row("windows_powershell_answers_every_row", "powershell");
}

#[cfg(windows)]
#[test]
fn windows_powershell_runs_nothing_from_a_file_name() {
    hostile_names_are_only_names(
        "windows_powershell_runs_nothing_from_a_file_name",
        "powershell",
    );
}
