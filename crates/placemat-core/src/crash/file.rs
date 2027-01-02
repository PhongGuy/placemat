//! The file a crash leaves, which the next start reads, and the switch that turns reports off.

use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::{Earlier, PROCESSORS, Place, Report, SETTLED, SHORTLY, SYSTEMS, Thread, known};
use crate::fsx;
use crate::state::{prepare, remove_file, usable};
use crate::update::{aged, is_nonce};

/// What an error calls the folder.
const WHAT: &str = "crash report";

/// The file whose presence means that no report is wanted.
const OFF: &str = "off";

/// The most bytes a report's file may have.
const MAX_FILE: u64 = 4096;

/// The most bytes a version may have, which keeps the longest link short enough to open.
const MAX_VERSION: usize = 24;

/// A report as its file holds it.
#[derive(Serialize, Deserialize)]
struct Stored {
    version: String,
    os: String,
    arch: String,
    thread: Thread,
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<StoredPlace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    earlier: Option<StoredEarlier>,
}

#[derive(Serialize, Deserialize)]
struct StoredPlace {
    /// Absent when the path was left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    line: u32,
    column: u32,
}

#[derive(Serialize, Deserialize)]
struct StoredEarlier {
    thread: Thread,
    place: StoredPlace,
    ms: u64,
}

impl From<&Place> for StoredPlace {
    fn from(place: &Place) -> Self {
        Self {
            file: place.file.clone(),
            line: place.line,
            column: place.column,
        }
    }
}

impl From<StoredPlace> for Place {
    fn from(stored: StoredPlace) -> Self {
        // The path is checked again, since anyone could have written the file.
        Place::new(
            stored.file.as_deref().unwrap_or_default(),
            stored.line,
            stored.column,
        )
    }
}

impl From<&Report> for Stored {
    fn from(report: &Report) -> Self {
        Self {
            version: report.version.clone(),
            os: report.os.to_owned(),
            arch: report.arch.to_owned(),
            thread: report.thread,
            place: report.place.as_ref().map(StoredPlace::from),
            earlier: report.earlier.as_ref().map(|earlier| StoredEarlier {
                thread: earlier.thread,
                place: StoredPlace::from(&earlier.place),
                ms: earlier.millis,
            }),
        }
    }
}

impl Stored {
    /// The report, or `None` when a field holds what no Placemat writes.
    fn checked(self) -> Option<Report> {
        let version_ok = (1..=MAX_VERSION).contains(&self.version.len())
            && self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b));
        let earlier_ok = self
            .earlier
            .as_ref()
            .is_none_or(|earlier| u128::from(earlier.ms) <= SHORTLY.as_millis());
        if !(version_ok && earlier_ok) {
            return None;
        }
        Some(Report {
            os: known(&SYSTEMS, &self.os)?,
            arch: known(&PROCESSORS, &self.arch)?,
            version: self.version,
            thread: self.thread,
            place: self.place.map(Place::from),
            earlier: self.earlier.map(|earlier| Earlier {
                thread: earlier.thread,
                place: Place::from(earlier.place),
                millis: earlier.ms,
            }),
        })
    }
}

/// Makes the file `path`, which must not be there, for the user alone.
fn create(path: &Path) -> io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Writes `report` into `folder` under a name of its own, and makes the folder if need be. The
/// file is there whole or not at all. Does not look whether reports are on. What it returns can
/// remove this report and no other.
pub fn write(folder: &Path, report: &Report) -> io::Result<Kept> {
    let content = serde_json::to_vec(&Stored::from(report))?;
    prepare(folder, WHAT)?;
    let temp = folder.join(format!("{:016x}.tmp", fastrand::u64(..)));
    let mut file = create(&temp)?;
    let written = file.write_all(&content);
    // Closed first, since Windows may refuse to rename or remove an open file.
    drop(file);
    let path = temp.with_extension("json");
    if let Err(e) = written.and_then(|()| fs::rename(&temp, &path)) {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    Ok(Kept {
        path,
        report: report.clone(),
        changed: SystemTime::now(),
    })
}

/// A report and its file in the folder.
#[derive(Debug)]
pub struct Kept {
    path: PathBuf,
    report: Report,
    /// When the file was last changed.
    changed: SystemTime,
}

impl Kept {
    /// The report.
    pub fn report(&self) -> &Report {
        &self.report
    }

    /// Removes the report's file. One that is already gone is no error.
    pub fn remove(&self) -> io::Result<()> {
        remove_file(&self.path)
    }

    /// How long until the file is [`SETTLED`] old, zero from then on. Before that, the app that
    /// wrote it may live on and take it back.
    pub fn settles_in(&self) -> Duration {
        // A time in the future means that the clock was set back; then it is the whole wait.
        let age = SystemTime::now().duration_since(self.changed);
        SETTLED.saturating_sub(age.unwrap_or_default())
    }
}

/// The valid report in the file `path` and when the file was last changed. `None` for anything
/// else, and for a file that cannot be read.
fn read(path: &Path) -> Option<(SystemTime, Report)> {
    // Looked at before it is opened, since a link must not be followed.
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let (file, meta) = fsx::open_regular(path).ok()??;
    // One byte more than allowed, as the file may have grown since any look at its size.
    let mut content = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut content).ok()?;
    if content.len() as u64 > MAX_FILE {
        return None;
    }
    let stored: Stored = serde_json::from_slice(&content).ok()?;
    Some((meta.modified().ok()?, stored.checked()?))
}

/// Returns the newest valid report in `folder` and removes every other, along with the temp files
/// of writes that were cut short. While reports are off it removes them all and returns `None`.
/// Files that are not a report's are left alone, and one that cannot be removed is left for the
/// next look. A missing folder has no report and is not made; a link or a file in its place is an
/// error.
pub fn latest(folder: &Path) -> io::Result<Option<Kept>> {
    if !usable(folder, WHAT)? {
        return Ok(None);
    }
    let on = is_on(folder);
    let mut newest: Option<Kept> = None;
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|name| name.to_str());
        let Some((nonce, kind)) = name.and_then(|name| name.split_once('.')) else {
            continue;
        };
        if !is_nonce(nonce) {
            continue;
        }
        match kind {
            "json" => {}
            // A young one may be another Placemat's write in progress.
            "tmp" => {
                if !on || fs::symlink_metadata(&path).is_ok_and(|meta| aged(&meta)) {
                    let _ = fs::remove_file(&path);
                }
                continue;
            }
            _ => continue,
        }
        let found = if on { read(&path) } else { None };
        let loser = match found {
            Some((changed, report))
                if newest.as_ref().is_none_or(|best| changed > best.changed) =>
            {
                let kept = Kept {
                    path,
                    report,
                    changed,
                };
                newest.replace(kept).map(|older| older.path)
            }
            _ => Some(path),
        };
        if let Some(loser) = loser {
            let _ = fs::remove_file(loser);
        }
    }
    Ok(newest)
}

/// Whether crashes may be reported. Only when the switch is surely not there: an error while
/// looking for it counts as off.
pub fn is_on(folder: &Path) -> bool {
    fs::symlink_metadata(folder.join(OFF)).is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

/// Turns reports on or off for every later crash. Off also removes the reports there are; an
/// error after that point leaves them off.
pub fn turn(folder: &Path, on: bool) -> io::Result<()> {
    if on {
        return if usable(folder, WHAT)? {
            remove_file(&folder.join(OFF))
        } else {
            Ok(())
        };
    }
    prepare(folder, WHAT)?;
    match create(&folder.join(OFF)) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    // The look finds reports off by now, so it removes them all.
    latest(folder).map(drop)
}
