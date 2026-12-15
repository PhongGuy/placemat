//! `ReleaseNotes::parse` and `between`: the notes.json contract.

use crate::support::{chain, notes_doc};
use placemat_core::update::{NotesError, NotesKind, ReleaseNotes};
use serde_json::json;

fn parse(v: serde_json::Value) -> Result<ReleaseNotes, NotesError> {
    ReleaseNotes::parse(v.to_string().as_bytes())
}

#[test]
fn parse_reads_every_field() {
    let n = parse(json!({"schema": 1, "extra": true, "releases": [
        {"version": "0.3.0", "previous": "0.2.1", "date": "2026-12-20", "intro": "Arrows.",
         "groups": [{"kind": "features", "title": "New features",
                     "items": [{"text": "Draw arrows", "pr": 123}, {"text": "Snap"}]},
                    {"kind": "fixes", "title": "Fixes", "items": [{"text": "No crash"}]}]},
        {"version": "0.2.1", "previous": null, "groups": []}
    ]}))
    .unwrap();
    let [a, b] = n.releases() else {
        panic!("{n:?}")
    };
    assert_eq!(
        (a.version(), a.previous(), a.date(), a.intro()),
        ("0.3.0", Some("0.2.1"), Some("2026-12-20"), Some("Arrows."))
    );
    assert_eq!(a.groups().len(), 2);
    let g = &a.groups()[0];
    assert_eq!((g.kind(), g.title()), (NotesKind::Features, "New features"));
    let items: Vec<_> = g.items().iter().map(|i| (i.text(), i.pr())).collect();
    assert_eq!(items, [("Draw arrows", Some(123)), ("Snap", None)]);
    assert_eq!(a.groups()[1].kind(), NotesKind::Fixes);
    assert_eq!(
        (b.version(), b.previous(), b.date(), b.intro()),
        ("0.2.1", None, None, None)
    );
    assert!(b.groups().is_empty());
}

#[test]
fn parse_requires_schema_1() {
    let releases = json!([{"version": "1.0.0", "groups": []}]);
    assert!(matches!(
        parse(json!({"releases": releases})),
        Err(NotesError::Invalid(_))
    ));
    assert!(matches!(
        parse(json!({"schema": "1", "releases": releases})),
        Err(NotesError::Invalid(_))
    ));
    assert_eq!(
        parse(json!({"schema": 2, "releases": releases})).unwrap_err(),
        NotesError::UnsupportedSchema(2)
    );
}

#[test]
fn parse_refuses_bad_json_and_bad_shapes() {
    for bytes in [
        &b"not json"[..],
        b"[]",
        br#"{"schema":1}"#,
        br#"{"schema":1,"releases":{}}"#,
    ] {
        assert!(
            matches!(ReleaseNotes::parse(bytes), Err(NotesError::Invalid(_))),
            "{bytes:?}"
        );
    }
}

#[test]
fn parse_takes_one_to_twenty_releases() {
    assert!(matches!(
        parse(json!({"schema": 1, "releases": []})),
        Err(NotesError::Invalid(_))
    ));
    assert_eq!(
        ReleaseNotes::parse(notes_doc(&chain(1)).as_bytes())
            .unwrap()
            .releases()
            .len(),
        1
    );
    assert_eq!(
        ReleaseNotes::parse(notes_doc(&chain(20)).as_bytes())
            .unwrap()
            .releases()
            .len(),
        20
    );
    assert!(matches!(
        ReleaseNotes::parse(notes_doc(&chain(21)).as_bytes()),
        Err(NotesError::Invalid(_))
    ));
}

#[test]
fn parse_requires_strictly_descending_versions() {
    for pairs in [
        [("1.0.0", None), ("1.1.0", None)],
        [("1.0.0", None), ("1.0.0", None)],
        [("1.0.0+b", None), ("1.0.0+a", None)],
    ] {
        assert!(
            matches!(
                ReleaseNotes::parse(notes_doc(&pairs).as_bytes()),
                Err(NotesError::Invalid(_))
            ),
            "{pairs:?}"
        );
    }
    assert!(
        ReleaseNotes::parse(notes_doc(&[("1.0.0", None), ("1.0.0-rc.1", None)]).as_bytes()).is_ok()
    );
}

#[test]
fn parse_refuses_versions_that_are_not_semver() {
    assert!(matches!(
        ReleaseNotes::parse(notes_doc(&[("v1.0.0", None)]).as_bytes()),
        Err(NotesError::Invalid(_))
    ));
    assert!(matches!(
        ReleaseNotes::parse(notes_doc(&[("1.0.0", Some("one"))]).as_bytes()),
        Err(NotesError::Invalid(_))
    ));
}

#[test]
fn unknown_kinds_are_other_and_missing_titles_fall_back() {
    let n = parse(
        json!({"schema": 1, "releases": [{"version": "1.0.0", "groups": [
            {"kind": "features", "items": [{"text": "a"}]},
            {"kind": "fixes", "title": "", "items": [{"text": "a"}]},
            {"kind": "usability", "items": [{"text": "a"}]},
            {"kind": "performance", "items": [{"text": "a"}]},
            {"kind": "other", "items": [{"text": "a"}]},
            {"kind": "security", "title": "Security", "items": [{"text": "a"}]},
            {"items": [{"text": "a"}]}
        ]}]}),
    )
    .unwrap();
    let got: Vec<_> = n.releases()[0]
        .groups()
        .iter()
        .map(|g| (g.kind(), g.title()))
        .collect();
    assert_eq!(
        got,
        [
            (NotesKind::Features, "New features"),
            (NotesKind::Fixes, "Fixes"),
            (NotesKind::Usability, "Usability and accessibility"),
            (NotesKind::Performance, "Performance"),
            (NotesKind::Other, "Other changes"),
            (NotesKind::Other, "Security"),
            (NotesKind::Other, "Other changes"),
        ]
    );
}

#[test]
fn empty_items_and_emptied_groups_are_dropped() {
    let n = parse(json!({"schema": 1, "releases": [{"version": "1.0.0", "intro": " \n ", "date": "", "groups": [
        {"kind": "features", "items": [{"text": " "}, {"text": "kept"}, {}]},
        {"kind": "fixes", "items": [{"text": "\t\n"}]},
        {"kind": "fixes", "items": []}
    ]}]}))
    .unwrap();
    let e = &n.releases()[0];
    assert_eq!((e.intro(), e.date()), (None, None));
    assert_eq!(e.groups().len(), 1);
    let texts: Vec<_> = e.groups()[0].items().iter().map(|i| i.text()).collect();
    assert_eq!(texts, ["kept"]);
}

#[test]
fn every_text_is_cleaned() {
    let long = "x".repeat(700);
    let n = parse(json!({"schema": 1, "releases": [{"version": "1.0.0", "intro": "a\nb", "date": "2026\u{202E}",
        "groups": [{"kind": "features", "title": "New\u{200B}", "items": [{"text": "\u{202E}evil\n"}, {"text": long}]}]}]}))
    .unwrap();
    let e = &n.releases()[0];
    assert_eq!((e.intro(), e.date()), (Some("a b"), Some("2026<U+202E>")));
    let g = &e.groups()[0];
    assert_eq!(g.title(), "New<U+200B>");
    assert_eq!(g.items()[0].text(), "<U+202E>evil");
    assert_eq!(g.items()[1].text().chars().count(), 500);
}
