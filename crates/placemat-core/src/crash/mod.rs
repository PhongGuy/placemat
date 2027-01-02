//! What is told about a crash, which is the system and where in the source it happened, the file
//! that keeps it, and the catch whose panics are no crash.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::state;
use crate::update::Os;

mod caught;
mod file;

pub use caught::{caught, is_caught};
pub use file::{Kept, is_on, latest, turn, write};

/// How far apart two panics may be for a report to tell both.
pub const SHORTLY: Duration = Duration::from_secs(5);

/// How long after a panic its report is taken back, if the app lives on.
pub const TAKEN_BACK: Duration = Duration::from_secs(7);

/// The age from which a report belongs to an app that is gone. Above [`TAKEN_BACK`], so that one is
/// taken back before it is offered, unless its file could not be removed at once.
pub const SETTLED: Duration = Duration::from_secs(8);

/// The longest source path a report shows, in bytes.
const MAX_PATH: usize = 200;

/// Every system and processor a report names.
const SYSTEMS: [&str; 4] = ["linux", "macos", "windows", OTHER];
const PROCESSORS: [&str; 3] = ["x86_64", "aarch64", OTHER];
const OTHER: &str = "other";

/// The one of `names` that is `name`.
fn known(names: &[&'static str], name: &str) -> Option<&'static str> {
    names.iter().copied().find(|known| *known == name)
}

/// The page that makes a new issue.
const NEW_ISSUE: &str = "https://github.com/PhongGuy/placemat/issues/new";

/// The folder for crash reports on `os`, from its environment variables and the home folder.
/// `None` when they name no absolute folder to put it in. Touches no file.
pub fn folder(
    os: Os,
    var: impl Fn(&str) -> Option<OsString>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    Some(state::folder(os, var, home)?.join("crashes"))
}

/// The kind of thread that panicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Thread {
    /// The one that runs the windows.
    Main,
    /// Any other.
    Background,
}

impl fmt::Display for Thread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Main => "main thread",
            Self::Background => "background thread",
        })
    }
}

/// A place in the source code. Its path is kept only when it is one a release build writes, so it
/// never holds a folder of the person who built or runs the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    file: Option<String>,
    line: u32,
    column: u32,
}

impl Place {
    /// The place at `line` and `column` of `file`, as a panic names them.
    pub fn new(file: &str, line: u32, column: u32) -> Self {
        Self {
            file: source_path(file),
            line,
            column,
        }
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = self.file.as_deref().unwrap_or("(path left out)");
        write!(f, "{file}:{}:{}", self.line, self.column)
    }
}

/// `file` with slashes and without the ids a build puts in it, or `None` unless it is surely a path
/// of the source code.
fn source_path(file: &str) -> Option<String> {
    let file = file.replace('\\', "/");
    let mut path = file.strip_prefix("./").unwrap_or(&file).to_owned();
    // The compiler's commit and the registry's hash say nothing a reader needs. A crate's folder
    // has a dash, so it is never taken for one.
    for root in ["/rustc/", "/cargo/registry/"] {
        if let Some((id, rest)) = path.strip_prefix(root).and_then(|p| p.split_once('/'))
            && id.len() >= 8
            && id.bytes().all(|b| b.is_ascii_hexdigit())
        {
            path = format!("{root}{rest}");
        }
    }
    let known = [
        "/rustc/",
        "/cargo/registry/",
        "/cargo/git/",
        "library/",
        "crates/",
    ]
    .iter()
    .any(|root| path.starts_with(root));
    let plain = path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"_./+-".contains(&b));
    let inside = path.split('/').all(|part| part != "..");
    (known && plain && inside && path.len() <= MAX_PATH).then_some(path)
}

/// A panic that came shortly before the one that ended the app.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Earlier {
    thread: Thread,
    place: Place,
    millis: u64,
}

/// What is told about one crash. It takes no panic message, on purpose: a message can quote the
/// text of a board or a path, and a report is meant to be posted in public.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    version: String,
    os: &'static str,
    arch: &'static str,
    thread: Thread,
    place: Option<Place>,
    earlier: Option<Earlier>,
}

impl Report {
    /// A crash of this version on this system, in `thread` at `place`, or at a place that was not
    /// recorded.
    pub fn new(thread: Thread, place: Option<Place>) -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            os: known(&SYSTEMS, std::env::consts::OS).unwrap_or(OTHER),
            arch: known(&PROCESSORS, std::env::consts::ARCH).unwrap_or(OTHER),
            thread,
            place,
            earlier: None,
        }
    }

    /// Adds the panic that came `before` this crash, which is often its cause. `before` is kept in
    /// whole milliseconds and at most [`SHORTLY`].
    pub fn with_earlier(mut self, thread: Thread, place: Place, before: Duration) -> Self {
        let before = before.min(SHORTLY);
        self.earlier = Some(Earlier {
            thread,
            place,
            millis: before.as_secs() * 1000 + u64::from(before.subsec_millis()),
        });
        self
    }

    /// The report as a person reads it, without a line break at the end.
    pub fn text(&self) -> String {
        let place = match &self.place {
            Some(place) => place.to_string(),
            None => "(not recorded)".to_owned(),
        };
        let earlier = match &self.earlier {
            Some(Earlier {
                thread,
                place,
                millis,
            }) => format!("Shortly before: {place} ({thread}, {millis} ms earlier)\n"),
            None => String::new(),
        };
        format!(
            "Placemat {} crashed.\n\
             System: {} {}\n\
             Where: {place} ({})\n\
             {earlier}\
             The error message is left out because it can quote a board.",
            self.version, self.os, self.arch, self.thread
        )
    }

    /// The link that opens the bug form with this report filled in. Nothing is sent until the
    /// person submits the form.
    pub fn issue_url(&self) -> String {
        let fields = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("template", "1-bug.yml")
            .append_pair("version", &self.version)
            .append_pair("os", &format!("{} {}", self.os, self.arch))
            .append_pair("logs", &self.text())
            .finish();
        format!("{NEW_ISSUE}?{fields}")
    }
}
