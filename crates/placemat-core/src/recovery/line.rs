//! A copy's last line: a comment, so the copy stays an ordinary board, holding JSON that says
//! where the board came from. What is read back is not trusted.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use super::Origin;

/// The longest line [`line`] writes, its line break included.
pub(super) const LINE_MAX: usize = 64 << 10;

/// What the last line starts with.
const MARK: &str = "// placemat-recovery ";

/// The version of the line this build writes.
const VERSION: u32 = 1;

/// Where a board's file was, as its copy's last line says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Place {
    /// The board's absolute path, links unresolved.
    pub(super) path: PathBuf,
    /// The absolute, resolved file the user chose to write.
    pub(super) target: PathBuf,
    /// The 64-digit hash of what the file held.
    pub(super) base: String,
}

/// What a copy's last line says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Meta {
    /// The line's version when it is not the one this build writes.
    pub(super) newer: Option<u32>,
    /// The file name to show.
    pub(super) name: Option<String>,
    /// The board's file, only when the line says all of it.
    pub(super) file: Option<Place>,
    /// When the copy was made; always there at this build's version.
    pub(super) time: Option<SystemTime>,
}

/// The last line of a copy of a board from `origin` made at `time`, in printable ASCII and at
/// most [`LINE_MAX`] bytes. The path, the target and the hash are left out together when one is
/// missing, is not Unicode or makes the line too long, and so then is a name that is still too
/// long.
pub(super) fn line(origin: &Origin, time: SystemTime) -> String {
    let name = origin.name.as_deref();
    let path = origin.path.as_deref().and_then(Path::to_str);
    let target = origin.target.as_deref().and_then(Path::to_str);
    let base = origin.base.as_ref().map(|base| base.sha256());
    let file = path.zip(target).zip(base.as_deref());
    let seconds = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut text = render(name, file, seconds);
    if text.len() > LINE_MAX {
        text = render(name, None, seconds);
    }
    if text.len() > LINE_MAX {
        text = render(None, None, seconds);
    }
    text
}

/// The line that says `name`, the path, target and hash of `file`, and `seconds`, at any length.
fn render(name: Option<&str>, file: Option<((&str, &str), &str)>, seconds: u64) -> String {
    let name = Value::from(name);
    let path = Value::from(file.map(|((path, _), _)| path));
    let target = Value::from(file.map(|((_, target), _)| target));
    let base = Value::from(file.map(|(_, base)| base));
    let json = format!(
        r#"{{"version":{VERSION},"name":{name},"path":{path},"target":{target},"base":{base},"time":{seconds}}}"#
    );
    format!("{MARK}{}\n", ascii(&json))
}

/// `json` with all but printable ASCII escaped. Such characters occur only inside its strings,
/// and a board's comment would refuse some of them and end at others.
fn ascii(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if matches!(c, ' '..='~') {
            out.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

/// The board's own bytes, and what the last line says. A line that starts with the mark is cut
/// off, even when its metadata is unusable (`None`), but only if it is printable ASCII, as every
/// line [`line`] writes is; else the board is the whole copy. Blank lines after it are ignored.
pub(super) fn split(copy: &[u8]) -> (&[u8], Option<Meta>) {
    // Bytes, not text: a damaged copy may not be UTF-8.
    let start = copy
        .trim_ascii_end()
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |at| at + 1);
    let (board, last) = copy.split_at(start);
    match last.strip_prefix(MARK.as_bytes()) {
        // The board's reader ends a comment at more than LF, so the rest could be elements.
        Some(json) if !printable(json.trim_ascii_end()) => (copy, read(json)),
        Some(json) => (board, read(json)),
        None => (copy, None),
    }
}

/// Whether `text` is all printable ASCII, which holds no line break of any kind.
fn printable(text: &[u8]) -> bool {
    text.iter().all(|b| matches!(b, b' '..=b'~'))
}

/// Reads the line's JSON. `None` when it is not an object, has no whole version, or is of this
/// build's version without a usable time.
fn read(json: &[u8]) -> Option<Meta> {
    let value: Value = serde_json::from_slice(json.trim_ascii_end()).ok()?;
    let text = |key: &str| value.get(key).and_then(Value::as_str);
    // A version past u32 is still a later one, not a broken line.
    let version = u32::try_from(value.get("version")?.as_u64()?).unwrap_or(u32::MAX);
    let newer = (version != VERSION).then_some(version);
    let time = value
        .get("time")
        .and_then(Value::as_u64)
        .and_then(|seconds| SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds)));
    if newer.is_none() && time.is_none() {
        return None;
    }
    let absolute = |key| text(key).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = text("base").filter(|hash| hash.len() == 64);
    // Nothing stands in for a missing part: only a whole line proves which file was chosen.
    let file = absolute("path").zip(absolute("target")).zip(base);
    Some(Meta {
        newer,
        name: text("name").map(str::to_owned),
        file: file.map(|((path, target), base)| Place {
            path,
            target,
            base: base.to_owned(),
        }),
        time,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    use super::{LINE_MAX, Place, line, split};
    use crate::board::{Access, Board, DiskStamp, load, save, write};
    use crate::recovery::Origin;

    /// Line breaks, controls, direction marks, comment and string syntax, and a surrogate pair.
    const HOSTILE: &str =
        "a\n\r\u{85}\u{2028}\u{2029}\u{b}\u{c}\u{7f}\u{202e}\u{feff}\u{0}\"\\ */ /* // é \u{1F600}";

    fn at(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
    }

    /// The stamp of an empty board saved for the purpose.
    fn stamp() -> DiskStamp {
        let dir = tempfile::tempdir().unwrap();
        save(&dir.path().join("x.board"), &Board::new())
            .unwrap()
            .disk
    }

    fn absolute(name: &str) -> PathBuf {
        PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" }).join(name)
    }

    #[test]
    fn a_board_without_a_file_has_nulls() {
        assert_eq!(
            line(&Origin::default(), at(1_798_000_000)),
            "// placemat-recovery {\"version\":1,\"name\":null,\"path\":null,\"target\":null,\"base\":null,\"time\":1798000000}\n"
        );
    }

    #[test]
    fn a_file_comes_back_with_its_target_hash_and_time() {
        let (path, target, base) = (absolute("x.board"), absolute("real.board"), stamp());
        let origin = Origin::of_file(path.clone(), target.clone(), base.clone());
        let text = line(&origin, at(7));
        let (board, meta) = split(text.as_bytes());
        let meta = meta.unwrap();
        assert!(board.is_empty(), "{board:?}");
        assert_eq!(meta.newer, None);
        assert_eq!(meta.name.as_deref(), Some("x.board"));
        let base = base.sha256();
        assert_eq!(meta.file, Some(Place { path, target, base }));
        assert_eq!(meta.time, Some(at(7)));
    }

    // The app may have been started with a relative name, which means nothing to a later run.
    #[test]
    fn a_relative_path_is_kept_as_an_absolute_one() {
        let origin = Origin::of_file(PathBuf::from("x.board"), absolute("x.board"), stamp());
        let path = origin.path.unwrap();
        assert!(path.is_absolute(), "{path:?}");
        assert_eq!(path, std::env::current_dir().unwrap().join("x.board"));
        assert_eq!(origin.name.as_deref(), Some("x.board"));
    }

    #[test]
    fn a_hostile_name_leaves_an_ordinary_board_and_comes_back_whole() {
        let origin = Origin {
            name: Some(HOSTILE.to_owned()),
            ..Origin::default()
        };
        let last = line(&origin, at(7));
        assert!(
            last.trim_end().bytes().all(|b| (b' '..=b'~').contains(&b)),
            "{last:?}"
        );
        let text = write(&Board::new()).unwrap();
        let whole = format!("{text}{last}");
        let loaded = load(whole.as_bytes()).unwrap();
        assert_eq!(loaded.board, Board::new());
        assert_eq!(
            (loaded.access, loaded.warnings),
            (Access::ReadWrite, vec![])
        );
        let (board, meta) = split(whole.as_bytes());
        assert_eq!(board, text.as_bytes());
        assert_eq!(meta.unwrap().name.as_deref(), Some(HOSTILE));
    }

    #[test]
    fn a_path_or_target_that_makes_the_line_too_long_is_left_out_and_so_is_such_a_name() {
        let (short, base) = (absolute("x.board"), stamp());
        let long = absolute(&"é".repeat(LINE_MAX / 6));
        for (path, target) in [(&long, &short), (&short, &long)] {
            let mut origin = Origin::of_file(path.clone(), target.clone(), base.clone());
            origin.name = Some("short".to_owned());
            let text = line(&origin, at(7));
            let meta = split(text.as_bytes()).1.unwrap();
            assert_eq!((meta.name.as_deref(), meta.file), (Some("short"), None));
            assert!(text.contains(r#""path":null,"target":null,"base":null"#));
            origin.name = Some("n".repeat(LINE_MAX));
            let text = line(&origin, at(7));
            assert!(text.len() <= LINE_MAX, "{}", text.len());
            assert_eq!(split(text.as_bytes()).1.unwrap().name, None);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_path_or_target_that_is_not_unicode_is_left_out() {
        use std::os::unix::ffi::OsStringExt as _;
        let odd = PathBuf::from(std::ffi::OsString::from_vec(b"/a\xff.board".to_vec()));
        let plain = absolute("x.board");
        for (path, target, name) in [(&odd, &plain, "a\u{fffd}.board"), (&plain, &odd, "x.board")] {
            let origin = Origin::of_file(path.clone(), target.clone(), stamp());
            let text = line(&origin, at(7));
            assert!(text.contains(r#""path":null,"target":null,"base":null"#));
            let meta = split(text.as_bytes()).1.unwrap();
            assert_eq!((meta.name.as_deref(), meta.file), (Some(name), None));
        }
    }

    // Any two of them prove nothing about the file the user chose.
    #[test]
    fn an_origin_without_its_path_target_or_base_writes_none_of_them() {
        let whole = Origin::of_file(absolute("x.board"), absolute("x.board"), stamp());
        let without: [fn(&mut Origin); 3] =
            [|o| o.path = None, |o| o.target = None, |o| o.base = None];
        for take in without {
            let mut origin = whole.clone();
            take(&mut origin);
            let text = line(&origin, at(7));
            assert!(
                text.contains(r#""name":"x.board","path":null,"target":null,"base":null"#),
                "{text}"
            );
        }
    }

    fn read(json: &str) -> Option<super::Meta> {
        split(format!("board\n// placemat-recovery {json}\n").as_bytes()).1
    }

    #[test]
    fn a_relative_path_or_target_a_short_hash_or_no_target_is_not_believed() {
        let hash = "a".repeat(64);
        let file = |path: &str, target: Option<&str>, base: &str| {
            let mut json = serde_json::json!({
                "version": 1, "name": "n", "path": path, "base": base, "time": 1,
            });
            if let Some(target) = target {
                json["target"] = target.into();
            }
            let meta = read(&json.to_string()).unwrap();
            assert_eq!(meta.name.as_deref(), Some("n"));
            meta.file
        };
        let whole = absolute("x.board");
        let whole = whole.to_str().unwrap();
        assert!(file(whole, Some(whole), &hash).is_some(), "all of it");
        assert_eq!(file("x.board", Some(whole), &hash), None, "path");
        assert_eq!(file(whole, Some("x.board"), &hash), None, "target");
        assert_eq!(file(whole, Some(whole), "abc"), None, "hash");
        assert_eq!(file(whole, None, &hash), None, "no target");
    }

    #[test]
    fn a_later_version_is_newer_and_keeps_its_name() {
        let meta = read(r#"{"version":2,"name":"n","shape":[1]}"#).unwrap();
        assert_eq!((meta.newer, meta.name.as_deref()), (Some(2), Some("n")));
    }

    #[test]
    fn a_broken_line_says_nothing_but_is_still_cut_off() {
        for json in ["{", "[]", r#"{"version":1}"#, r#"{"version":1,"time":-1}"#] {
            assert_eq!(read(json), None, "{json}");
            let copy = format!("board\n// placemat-recovery {json}\n");
            assert_eq!(split(copy.as_bytes()).0, b"board\n", "{json}");
        }
    }

    // The board's reader ends a comment at each of these, so what follows one is board text.
    #[test]
    fn nothing_behind_an_odd_line_break_is_cut_off() {
        for end in ['\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'] {
            let after = format!(
                "board\n// placemat-recovery {{\"version\":1,\"name\":\"n\",\"time\":1}}{end}more\n"
            );
            assert_eq!(split(after.as_bytes()), (after.as_bytes(), None), "{end:?}");
            // Some may stand in a JSON string as they are, so the metadata alone proves nothing.
            let inside = format!(
                "board\n// placemat-recovery {{\"version\":2,\"name\":\"{end}more //\"}}\n"
            );
            let (board, meta) = split(inside.as_bytes());
            assert_eq!(board, inside.as_bytes(), "{end:?}");
            let newer = meta.and_then(|m| m.newer);
            assert_eq!(newer, (!end.is_ascii()).then_some(2), "{end:?}");
        }
    }

    // An editor may add them when a copy is saved by hand.
    #[test]
    fn blank_lines_after_the_last_line_are_ignored() {
        let last = line(&Origin::default(), at(7));
        for blank in ["\n", "\r\n", "\n\n", " \t\n"] {
            let copy = format!("board\n{last}{blank}");
            let (board, meta) = split(copy.as_bytes());
            assert_eq!(board, b"board\n", "{blank:?}");
            assert_eq!(meta.unwrap().time, Some(at(7)), "{blank:?}");
        }
    }

    #[test]
    fn a_copy_without_the_line_is_all_board() {
        for copy in [&b""[..], b"\n", b"board", b"board\n// mine\n", b"\xff\xfe"] {
            assert_eq!(split(copy), (copy, None));
        }
    }
}
