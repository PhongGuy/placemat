//! The release notes the manifest lists for an offered release.

use std::cmp::Ordering;

use semver::Version;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use super::config::without_userinfo;
use super::fetch::agent;
use super::{Available, NotesError};
use crate::text::{self, Piece};

/// The largest notes file any manifest may list, in bytes.
pub const NOTES_CAP: u64 = 48 * 1024;

/// Where the offered release's notes.json lives, and its exact size and digest.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesAsset {
    pub(crate) url: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
}

impl NotesAsset {
    /// Where notes.json downloads from.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Its size in bytes, at most [`NOTES_CAP`].
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Its SHA-256, 64 lowercase hex characters.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

/// The most chars one cleaned notes text may show.
const TEXT_CAP: usize = 500;

/// `s` made safe to show as one line: CR, LF and tab become spaces, runs of U+0020 collapse,
/// the ends are trimmed, hidden code points become visible tags, and the result is cut to
/// TEXT_CAP chars without splitting a tag.
pub(crate) fn clean(s: &str) -> String {
    // Spacing is folded during the walk: a pending space is written only before the next
    // shown unit, which trims both ends and collapses runs, and the cap counts that space
    // with the unit.
    let mut out = String::new();
    let mut count = 0;
    let mut pending = false;
    let mut put = |unit: &str, len: usize, pending: &mut bool| -> bool {
        let space = usize::from(*pending && count > 0);
        if count + space + len > TEXT_CAP {
            return false;
        }
        if space == 1 {
            out.push(' ');
        }
        out.push_str(unit);
        count += space + len;
        *pending = false;
        true
    };
    // Leading spacing is dropped before judging, so a selector it precedes is judged stray.
    let s = s.trim_start_matches([' ', '\n', '\t', '\r']);
    for piece in text::pieces(s) {
        match piece {
            Piece::Text(t) => {
                for c in t.chars() {
                    if matches!(c, ' ' | '\n' | '\t') {
                        pending = true;
                    } else if !put(text::shown(c).encode_utf8(&mut [0; 4]), 1, &mut pending) {
                        return out;
                    }
                }
            }
            Piece::Hidden('\r') => pending = true,
            Piece::Hidden(c) => {
                let tag = text::tag(c);
                if !put(&tag, tag.chars().count(), &mut pending) {
                    return out;
                }
            }
        }
    }
    out
}

/// The most releases one notes file may list.
const MAX_RELEASES: usize = 20;

#[derive(Deserialize)]
struct RawDoc {
    releases: Vec<RawEntry>,
}

#[derive(Deserialize)]
struct RawEntry {
    version: String,
    #[serde(default)]
    previous: Option<String>,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    intro: Option<String>,
    #[serde(default)]
    groups: Vec<RawGroup>,
}

#[derive(Deserialize)]
struct RawGroup {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    items: Vec<RawItem>,
}

#[derive(Deserialize)]
struct RawItem {
    #[serde(default)]
    text: String,
    #[serde(default)]
    pr: Option<u64>,
    #[serde(default)]
    issues: Vec<RawIssue>,
}

#[derive(Deserialize)]
struct RawIssue {
    #[serde(default)]
    text: String,
    #[serde(default)]
    issue: Option<u64>,
}

/// A parsed notes.json: every release it lists, newest first, every text cleaned.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseNotes {
    releases: Vec<ReleaseEntry>,
}

/// The releases newer than an install, and whether the list reaches back to it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Between {
    releases: Vec<ReleaseEntry>,
    older_on_release_page: bool,
}

impl Between {
    /// The releases strictly newer than the install, newest first.
    pub fn releases(&self) -> &[ReleaseEntry] {
        &self.releases
    }

    /// Whether releases between the install and the oldest shown one are missing, so the
    /// release page should be offered for them.
    pub fn older_on_release_page(&self) -> bool {
        self.older_on_release_page
    }
}

/// One release in the notes.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseEntry {
    version: String,
    parsed: Version,
    previous: Option<String>,
    parsed_previous: Option<Version>,
    date: Option<String>,
    intro: Option<String>,
    groups: Vec<Group>,
}

/// A titled list of changes of one kind.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    kind: NotesKind,
    title: String,
    items: Vec<Item>,
}

/// One change.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    text: String,
    pr: Option<u64>,
    issues: Vec<Issue>,
}

/// One issue a change fixed.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    text: String,
    number: Option<u64>,
}

/// What kind of change a group lists.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotesKind {
    /// New features.
    Features,
    /// Bug fixes.
    Fixes,
    /// Usability and accessibility.
    Usability,
    /// Performance.
    Performance,
    /// Anything else, including a kind this build does not know.
    Other,
}

impl ReleaseNotes {
    /// Parses notes.json bytes: schema 1 only, 1 to 20 releases in strictly descending semver
    /// precedence, every text cleaned, empty issues, items and groups dropped. A schema other than 1
    /// is [`NotesError::UnsupportedSchema`]; anything else that breaks the rules is
    /// [`NotesError::Invalid`].
    pub fn parse(bytes: &[u8]) -> Result<ReleaseNotes, NotesError> {
        // The schema is judged before the shape, so a future format is named as such.
        let value: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|e| NotesError::Invalid(e.to_string()))?;
        let schema = value
            .get("schema")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| NotesError::Invalid("no integer schema".to_owned()))?;
        if schema != 1 {
            return Err(NotesError::UnsupportedSchema(schema));
        }
        let raw: RawDoc =
            serde_json::from_value(value).map_err(|e| NotesError::Invalid(e.to_string()))?;
        if !(1..=MAX_RELEASES).contains(&raw.releases.len()) {
            return Err(NotesError::Invalid(format!(
                "{} releases, not 1 to {MAX_RELEASES}",
                raw.releases.len()
            )));
        }
        let releases: Vec<ReleaseEntry> = raw
            .releases
            .into_iter()
            .map(ReleaseEntry::from_raw)
            .collect::<Result<_, _>>()?;
        if let Some(pair) = releases
            .windows(2)
            .find(|w| w[0].parsed.cmp_precedence(&w[1].parsed) != Ordering::Greater)
        {
            return Err(NotesError::Invalid(format!(
                "{:?} is listed before {:?}",
                pair[0].version, pair[1].version
            )));
        }
        Ok(ReleaseNotes { releases })
    }

    /// Every release, in the order the file lists them.
    pub fn releases(&self) -> &[ReleaseEntry] {
        &self.releases
    }

    /// The releases strictly newer than `installed`, newest first. `older_on_release_page` is
    /// true when `installed` is not semver, or the oldest shown release's `previous` is newer
    /// than `installed`.
    pub fn between(&self, installed: &str) -> Between {
        let installed = Version::parse(installed).ok();
        let newer = |v: &Version| {
            installed
                .as_ref()
                .is_none_or(|i| v.cmp_precedence(i) == Ordering::Greater)
        };
        // Parse already holds the releases newest first, so filtering keeps that order.
        let releases: Vec<ReleaseEntry> = self
            .releases
            .iter()
            .filter(|e| newer(&e.parsed))
            .cloned()
            .collect();
        // The list reaches the install unless its oldest release names a predecessor still
        // newer than it; an empty list has nothing missing, and no predecessor means the first.
        let older_on_release_page = installed.is_none()
            || releases
                .last()
                .is_some_and(|oldest| oldest.parsed_previous.as_ref().is_some_and(newer));
        Between {
            releases,
            older_on_release_page,
        }
    }
}

impl ReleaseEntry {
    fn from_raw(raw: RawEntry) -> Result<ReleaseEntry, NotesError> {
        let version = clean(&raw.version);
        let parsed = semver(&version)?;
        let previous = raw.previous.as_deref().map(clean);
        let parsed_previous = previous.as_deref().map(semver).transpose()?;
        Ok(ReleaseEntry {
            version,
            parsed,
            previous,
            parsed_previous,
            date: non_empty(raw.date.as_deref()),
            intro: non_empty(raw.intro.as_deref()),
            groups: raw.groups.into_iter().filter_map(Group::from_raw).collect(),
        })
    }

    /// The release version.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The release before this one, or `None` for the first release.
    pub fn previous(&self) -> Option<&str> {
        self.previous.as_deref()
    }

    /// The release date, as the file states it.
    pub fn date(&self) -> Option<&str> {
        self.date.as_deref()
    }

    /// A sentence introducing the release.
    pub fn intro(&self) -> Option<&str> {
        self.intro.as_deref()
    }

    /// The groups of changes, none of them empty.
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }
}

impl Group {
    // Items that clean to nothing are dropped, and so is a group left with none.
    fn from_raw(raw: RawGroup) -> Option<Group> {
        let items: Vec<Item> = raw.items.into_iter().filter_map(Item::from_raw).collect();
        if items.is_empty() {
            return None;
        }
        let kind = match raw.kind.as_deref() {
            Some("features") => NotesKind::Features,
            Some("fixes") => NotesKind::Fixes,
            Some("usability") => NotesKind::Usability,
            Some("performance") => NotesKind::Performance,
            _ => NotesKind::Other,
        };
        let title = non_empty(raw.title.as_deref()).unwrap_or_else(|| kind.title().to_owned());
        Some(Group { kind, title, items })
    }

    /// What kind of change the group lists.
    pub fn kind(&self) -> NotesKind {
        self.kind
    }

    /// The group's English title.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The changes, none of them empty.
    pub fn items(&self) -> &[Item] {
        &self.items
    }
}

impl Item {
    // An item that cleans to nothing takes its issues with it: they have no change to sit under.
    fn from_raw(raw: RawItem) -> Option<Item> {
        Some(Item {
            text: non_empty(Some(&raw.text))?,
            pr: raw.pr,
            issues: raw.issues.into_iter().filter_map(Issue::from_raw).collect(),
        })
    }

    /// The change, as cleaned text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The pull request number, never meant to be rendered as a link.
    pub fn pr(&self) -> Option<u64> {
        self.pr
    }

    /// The issues the change fixed, none of them empty; often there are none.
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }
}

impl Issue {
    fn from_raw(raw: RawIssue) -> Option<Issue> {
        Some(Issue {
            text: non_empty(Some(&raw.text))?,
            number: raw.issue,
        })
    }

    /// The issue's name, as cleaned text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The issue number, never meant to be rendered as a link.
    pub fn number(&self) -> Option<u64> {
        self.number
    }
}

impl NotesKind {
    // The English title a group of this kind falls back to.
    fn title(self) -> &'static str {
        match self {
            NotesKind::Features => "New features",
            NotesKind::Fixes => "Fixes",
            NotesKind::Usability => "Usability and accessibility",
            NotesKind::Performance => "Performance",
            NotesKind::Other => "Other changes",
        }
    }
}

fn non_empty(s: Option<&str>) -> Option<String> {
    s.map(clean).filter(|s| !s.is_empty())
}

fn semver(s: &str) -> Result<Version, NotesError> {
    Version::parse(s).map_err(|e| NotesError::Invalid(format!("version {s:?}: {e}")))
}

/// Fetches the notes the offer lists, at most `size` bytes, checks size and SHA-256, parses
/// them and checks that the newest entry is the offered version. Blocks.
pub fn release_notes(a: &Available) -> Result<ReleaseNotes, NotesError> {
    let listed = match &a.notes_asset {
        None => return Err(NotesError::NotPublished),
        Some(Err(m)) => return Err(NotesError::Invalid(m.clone())),
        Some(Ok(n)) => n,
    };
    // The manifest check already refuses this; kept so no request can go out uncapped.
    if listed.size > NOTES_CAP {
        return Err(NotesError::TooLarge);
    }
    let response = agent(&a.timeouts, a.timeouts.manifest, !a.allow_loopback_http)
        .get(&listed.url)
        .call()
        .map_err(notes_transport)?;
    if !response.status().is_success() {
        return Err(NotesError::Http(response.status().as_u16()));
    }
    // One byte over the listed size is allowed onto the wire, so a longer body is told apart
    // from an exact one.
    let body = response
        .into_body()
        .into_with_config()
        .limit(listed.size + 1)
        .read_to_vec()
        .map_err(|e| {
            if matches!(e, ureq::Error::BodyExceedsLimit(_)) {
                NotesError::SizeMismatch
            } else {
                notes_transport(e)
            }
        })?;
    if body.len() as u64 != listed.size {
        return Err(NotesError::SizeMismatch);
    }
    if hex::encode(Sha256::digest(&body)) != listed.sha256 {
        return Err(NotesError::HashMismatch);
    }
    let notes = ReleaseNotes::parse(&body)?;
    let newest = notes.releases.first().map_or("", ReleaseEntry::version);
    if newest != a.version() {
        return Err(NotesError::Invalid(format!(
            "the newest notes are for {newest:?}, not the offered {:?}",
            a.version()
        )));
    }
    Ok(notes)
}

/// A time limit is `Timeout`; any other transport failure is `Offline`, its URL stripped of
/// credentials.
fn notes_transport(e: ureq::Error) -> NotesError {
    if matches!(e, ureq::Error::Timeout(_)) {
        NotesError::Timeout
    } else {
        NotesError::Offline(without_userinfo(&e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::{NOTES_CAP, NotesAsset, clean, release_notes};
    use crate::update::{Available, Format, NotesError, Signed, Timeouts};
    use std::net::TcpListener;
    use std::time::Duration;

    #[test]
    fn line_breaks_and_tabs_become_single_spaces() {
        assert_eq!(clean("a\n\tb\r\nc"), "a b c");
        assert_eq!(clean("  a    b  "), "a b");
        assert_eq!(clean(" \n\t "), "");
    }

    #[test]
    fn hidden_code_points_are_tagged_not_dropped() {
        assert_eq!(clean("a\u{202E}b"), "a<U+202E>b");
        assert_eq!(clean("a\u{0007}b"), "a<U+0007>b");
        assert_eq!(clean("a\u{200B}b"), "a<U+200B>b");
    }

    // Only CR, LF, tab and U+0020 count as spacing; other separators are hidden and shown.
    #[test]
    fn other_whitespace_is_tagged_not_collapsed() {
        assert_eq!(clean("a\u{2028}b"), "a<U+2028>b");
        assert_eq!(clean("a\u{000B}b"), "a<U+000B>b");
        assert_eq!(clean("a\u{000C}b"), "a<U+000C>b");
        assert_eq!(clean("a\u{0085}b"), "a<U+0085>b");
    }

    #[test]
    fn text_is_cut_to_500_chars() {
        assert_eq!(clean(&"x".repeat(600)), "x".repeat(500));
        assert_eq!(clean(&"é".repeat(600)).chars().count(), 500);
        assert_eq!(clean(&"x".repeat(500)), "x".repeat(500));
    }

    #[test]
    fn a_tag_that_would_cross_the_cap_is_left_out_whole() {
        let s = format!("{}\u{202E}y", "x".repeat(495));
        assert_eq!(clean(&s), "x".repeat(495));
        let fits = format!("{}\u{202E}", "x".repeat(492));
        assert_eq!(clean(&fits), format!("{}<U+202E>", "x".repeat(492)));
    }

    #[test]
    fn the_cap_counts_the_shown_text_not_the_source() {
        let s = "\u{202E}".repeat(100);
        let out = clean(&s);
        assert!(out.chars().count() <= 500, "{}", out.chars().count());
        assert_eq!(out, "<U+202E>".repeat(62));
    }

    // A selector straight after a line break or tab is stray, as the viewer judges it.
    #[test]
    fn a_selector_after_a_line_break_or_tab_is_still_tagged() {
        assert_eq!(clean("a\n\u{FE0F}b"), "a <U+FE0F>b");
        assert_eq!(clean("a\t\u{FE0F}b"), "a <U+FE0F>b");
        assert_eq!(clean("a\r\n\u{FE0F}b"), "a <U+FE0F>b");
    }

    // Trimmed leading spacing must not make a selector look attached to it.
    #[test]
    fn a_selector_at_the_start_is_tagged() {
        assert_eq!(clean(" \u{FE0F}b"), "<U+FE0F>b");
        assert_eq!(clean("\n\u{FE0F}b"), "<U+FE0F>b");
        assert_eq!(clean("\t\u{FE0F}b"), "<U+FE0F>b");
    }

    #[test]
    fn a_cut_after_a_space_leaves_no_trailing_space() {
        assert_eq!(clean(&format!("{} y", "x".repeat(499))), "x".repeat(499));
        let s = format!("{} \u{202E}", "x".repeat(495));
        assert_eq!(clean(&s), "x".repeat(495));
    }

    fn by_hand(url: String, size: u64, allow_loopback_http: bool) -> Available {
        Available {
            version: "99.0.0".into(),
            pub_date: None,
            format: Format::AppImage,
            url: "https://example.com/a".into(),
            sha256: "0".repeat(64),
            size: 1,
            timeouts: Timeouts {
                connect: Duration::from_secs(2),
                manifest: Duration::from_secs(2),
                artifact: Duration::from_secs(2),
            },
            allow_loopback_http,
            notes_asset: Some(Ok(NotesAsset {
                url,
                size,
                sha256: "0".repeat(64),
            })),
            signed: Signed::empty(),
        }
    }

    fn nothing_arrived(l: &TcpListener) -> bool {
        matches!(l.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
    }

    #[test]
    fn an_over_cap_listing_sends_no_request() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let a = by_hand(
            format!("http://{}/n", l.local_addr().unwrap()),
            NOTES_CAP + 1,
            true,
        );
        assert_eq!(release_notes(&a).unwrap_err(), NotesError::TooLarge);
        assert!(nothing_arrived(&l), "the request reached the server");
    }

    // The https rule follows the offer's bit, never the URL.
    #[test]
    fn notes_without_loopback_allowance_refuse_http() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let a = by_hand(
            format!("http://user:hunter2@{}/n", l.local_addr().unwrap()),
            10,
            false,
        );
        let got = release_notes(&a);
        assert!(
            matches!(&got, Err(NotesError::Offline(m)) if !m.contains("hunter2")),
            "{got:?}"
        );
        assert!(nothing_arrived(&l), "the request reached the server");
    }
}
