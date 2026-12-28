//! The notes.json rules Placemat 0.2.0 to 0.4.0 shipped with, kept as they were: those installs
//! must still read every notes file a later release writes. Never change this copy to make a
//! test pass; change what the release scripts write.

use placemat_core::text::{self, Piece};
use placemat_core::update::ReleaseNotes;
use semver::Version;
use serde::Deserialize;
use std::cmp::Ordering;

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
    #[expect(dead_code, reason = "read only so a wrong type is refused, as it was")]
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
}

/// What an old install shows of one release.
#[derive(Debug, PartialEq)]
struct Shown {
    version: String,
    previous: Option<String>,
    date: Option<String>,
    intro: Option<String>,
    groups: Vec<ShownGroup>,
}

/// One group: its title, "" where the old parser fell back to the kind's, and its changes.
#[derive(Debug, PartialEq)]
struct ShownGroup {
    title: String,
    items: Vec<(String, Option<u64>)>,
}

/// The old one-line cleaner: spacing folded, hidden code points tagged, at most 500 chars.
fn clean(s: &str) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut pending = false;
    let mut put = |unit: &str, pending: &mut bool| -> bool {
        let len = unit.chars().count();
        let space = usize::from(*pending && count > 0);
        if count + space + len > 500 {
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
    'cut: for piece in text::pieces(s.trim_start_matches([' ', '\n', '\t', '\r'])) {
        match piece {
            Piece::Text(t) => {
                for c in t.chars() {
                    if matches!(c, ' ' | '\n' | '\t') {
                        pending = true;
                    } else if !put(c.encode_utf8(&mut [0; 4]), &mut pending) {
                        break 'cut;
                    }
                }
            }
            Piece::Hidden('\r') => pending = true,
            Piece::Hidden(c) => {
                if !put(&text::tag(c), &mut pending) {
                    break 'cut;
                }
            }
            _ => unreachable!("0.4.0 knew two kinds of piece"),
        }
    }
    out
}

fn non_empty(s: Option<&str>) -> Option<String> {
    s.map(clean).filter(|s| !s.is_empty())
}

/// The old `ReleaseNotes::parse`; `Err` where an old install says the notes couldn't be loaded.
fn parse_040(bytes: &[u8]) -> Result<Vec<Shown>, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if value.get("schema").and_then(serde_json::Value::as_u64) != Some(1) {
        return Err("schema".to_owned());
    }
    let raw: RawDoc = serde_json::from_value(value).map_err(|e| e.to_string())?;
    if bytes.len() > 48 * 1024 || !(1..=20).contains(&raw.releases.len()) {
        return Err("size".to_owned());
    }
    let mut parsed: Vec<Version> = Vec::new();
    let mut shown = Vec::new();
    for r in raw.releases {
        let version = clean(&r.version);
        parsed.push(Version::parse(&version).map_err(|e| e.to_string())?);
        let previous = r.previous.as_deref().map(clean);
        if let Some(p) = &previous {
            Version::parse(p).map_err(|e| e.to_string())?;
        }
        let groups = r.groups.into_iter().filter_map(|g| {
            let items: Vec<_> = g
                .items
                .into_iter()
                .filter_map(|i| Some((non_empty(Some(&i.text))?, i.pr)))
                .collect();
            let title = non_empty(g.title.as_deref()).unwrap_or_default();
            (!items.is_empty()).then_some(ShownGroup { title, items })
        });
        shown.push(Shown {
            version,
            previous,
            date: non_empty(r.date.as_deref()),
            intro: non_empty(r.intro.as_deref()),
            groups: groups.collect(),
        });
    }
    if parsed
        .windows(2)
        .any(|w| w[0].cmp_precedence(&w[1]) != Ordering::Greater)
    {
        return Err("order".to_owned());
    }
    Ok(shown)
}

/// The same view of what this build parses.
fn today(bytes: &[u8]) -> Vec<Shown> {
    let own = |s: Option<&str>| s.map(str::to_owned);
    ReleaseNotes::parse(bytes)
        .unwrap()
        .releases()
        .iter()
        .map(|r| Shown {
            version: r.version().to_owned(),
            previous: own(r.previous()),
            date: own(r.date()),
            intro: own(r.intro()),
            groups: r
                .groups()
                .iter()
                .map(|g| ShownGroup {
                    title: g.title().to_owned(),
                    items: g
                        .items()
                        .iter()
                        .map(|i| (i.text().to_owned(), i.pr()))
                        .collect(),
                })
                .collect(),
        })
        .collect()
}

#[test]
fn installs_from_0_2_0_to_0_4_0_read_the_scripts_notes_the_same() {
    let bytes = include_bytes!("../fixtures/notes/pipeline.json");
    let doc: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    assert_eq!(
        doc["releases"][0]["groups"][1]["items"][0]["issues"]
            .as_array()
            .map(Vec::len),
        Some(2),
        "the fixture must hold the field the old installs do not know"
    );
    let old = parse_040(bytes).unwrap();
    assert_eq!(old, today(bytes));
    assert_eq!(
        old[0].groups[1].items,
        [
            ("fix: keep snap steady".to_owned(), Some(124)),
            (
                "fix: a title with a hidden <U+202E> mark".to_owned(),
                Some(125)
            ),
        ]
    );
}

// The copy must refuse what the old installs refused, or agreeing with it proves nothing.
#[test]
fn the_old_rules_still_refuse_what_they_refused() {
    for bad in [
        r#"{"schema":2,"releases":[{"version":"1.0.0"}]}"#,
        r#"{"schema":1,"releases":[]}"#,
        r#"{"schema":1,"releases":[{"version":"1.0.0"},{"version":"1.1.0"}]}"#,
        r#"{"schema":1,"releases":[{"version":"1.0.0","groups":[{"items":[{"text":"a","pr":"1"}]}]}]}"#,
    ] {
        assert!(parse_040(bad.as_bytes()).is_err(), "{bad}");
    }
}

// Each file is read at its limit and refused one step past it. The size limit was the old
// download's rather than its parser's; either way the install showed no notes.
#[test]
fn the_old_limits_still_hold() {
    let one = r#"{"schema":1,"releases":[{"version":"1.0.0"}]}"#;
    let sized = |len: usize| format!("{one:<len$}");
    let releases = |count: u64| {
        let list: Vec<_> = (0..count)
            .rev()
            .map(|minor| serde_json::json!({"version": format!("1.{minor}.0")}))
            .collect();
        serde_json::json!({"schema": 1, "releases": list}).to_string()
    };
    let previous = |version: &str| {
        serde_json::json!({"schema": 1, "releases": [{"version": "1.0.0", "previous": version}]})
            .to_string()
    };
    let cases = [
        ("size", sized(48 * 1024), sized(48 * 1024 + 1)),
        ("releases", releases(20), releases(21)),
        ("previous", previous("0.9.0"), previous("0.9")),
    ];
    // Every rule is judged before the assert, so a failure names all the ones that were lost.
    let mut lost = Vec::new();
    for (rule, good, bad) in &cases {
        assert!(parse_040(good.as_bytes()).is_ok(), "{rule}");
        if parse_040(bad.as_bytes()).is_ok() {
            lost.push(*rule);
        }
    }
    assert!(lost.is_empty(), "no longer refused: {lost:?}");
}
