//! `ReleaseNotes::parse` and `between`: the notes.json contract.

use crate::support::{chain, notes_doc};
use placemat_core::update::{
    Issue, NotesError, NotesKind, RELEASES_URL, ReleaseNotes, release_page,
};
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

#[test]
fn wrong_typed_fields_and_an_empty_previous_are_invalid() {
    let release = |extra: serde_json::Value| {
        let mut r =
            json!({"version": "1.0.0", "groups": [{"kind": "features", "items": [{"text": "a"}]}]});
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        json!({"schema": 1, "releases": [r]})
    };
    let item = |pr: serde_json::Value| {
        let items = json!([{"text": "a", "pr": pr}]);
        json!({"groups": [{"kind": "features", "items": items}]})
    };
    for doc in [
        release(json!({"version": 1})),
        release(item(json!("1"))),
        release(item(json!(-1))),
        release(json!({"date": 5})),
        release(json!({"previous": ""})),
    ] {
        assert!(
            matches!(parse(doc.clone()), Err(NotesError::Invalid(_))),
            "{doc}"
        );
    }
}

// Every other field of a change is judged as before, whatever its issue list holds.
#[test]
fn a_change_lists_the_issues_it_fixed_cleaned() {
    let n = parse(
        json!({"schema": 1, "releases": [{"version": "1.0.0", "groups": [
        {"kind": "fixes", "items": [
            {"text": "Two fixes", "pr": 7, "issues": [
                {"text": " a\n\u{202E}b ", "issue": 4},
                {"text": " \t", "issue": 5},
                {"issue": 6},
                {"text": "x".repeat(501)},
                {"text": "last", "issue": 9, "extra": true}
            ]},
            {"text": "Alone", "pr": 8},
            {"text": "Empty list", "issues": []},
            {"text": " ", "issues": [{"text": "orphan", "issue": 10}]}
        ]}]}]}),
    )
    .unwrap();
    let items = n.releases()[0].groups()[0].items();
    let texts: Vec<_> = items.iter().map(|i| (i.text(), i.pr())).collect();
    assert_eq!(
        texts,
        [
            ("Two fixes", Some(7)),
            ("Alone", Some(8)),
            ("Empty list", None)
        ]
    );
    let issues: Vec<_> = items[0]
        .issues()
        .iter()
        .map(|i: &Issue| (i.text().to_owned(), i.number()))
        .collect();
    assert_eq!(
        issues,
        [
            ("a <U+202E>b".to_owned(), Some(4)),
            ("x".repeat(500), None),
            ("last".to_owned(), Some(9)),
        ]
    );
    assert!(items[1].issues().is_empty() && items[2].issues().is_empty());
}

#[test]
fn wrong_typed_issues_are_invalid() {
    let doc = |issues: serde_json::Value| {
        json!({"schema": 1, "releases": [{"version": "1.0.0", "groups": [
            {"items": [{"text": "a", "pr": 1, "issues": issues}]}]}]})
    };
    assert!(parse(doc(json!([{"text": "b", "issue": 2}]))).is_ok());
    for issues in [
        json!(null),
        json!({}),
        json!("b"),
        json!(["b"]),
        json!([{"text": 5, "issue": 2}]),
        json!([{"text": null, "issue": 2}]),
        json!([{"text": "b", "issue": "2"}]),
        json!([{"text": "b", "issue": -2}]),
        json!([{"text": "b", "issue": 2.5}]),
    ] {
        let got = parse(doc(issues.clone()));
        assert!(
            matches!(got, Err(NotesError::Invalid(_))),
            "{issues}: {got:?}"
        );
    }
}

fn versions(b: &placemat_core::update::Between) -> Vec<&str> {
    b.releases().iter().map(|e| e.version()).collect()
}

fn notes(pairs: &[(&str, Option<&str>)]) -> ReleaseNotes {
    ReleaseNotes::parse(notes_doc(pairs).as_bytes()).unwrap()
}

#[test]
fn between_lists_only_newer_releases_newest_first() {
    let n = notes(&[
        ("1.3.0", Some("1.2.0")),
        ("1.2.0", Some("1.1.0")),
        ("1.1.0", Some("1.0.0")),
    ]);
    let b = n.between("1.0.0");
    assert_eq!(
        (versions(&b), b.older_on_release_page()),
        (vec!["1.3.0", "1.2.0", "1.1.0"], false)
    );
    let b = n.between("1.1.0");
    assert_eq!(
        (versions(&b), b.older_on_release_page()),
        (vec!["1.3.0", "1.2.0"], false)
    );
    let b = n.between("1.3.0");
    assert_eq!(
        (versions(&b), b.older_on_release_page()),
        (Vec::<&str>::new(), false)
    );
}

#[test]
fn a_gap_below_the_oldest_shown_points_at_the_release_page() {
    let n = notes(&[("1.3.0", Some("1.2.0")), ("1.2.0", Some("1.1.0"))]);
    let b = n.between("1.0.0");
    assert_eq!(
        (versions(&b), b.older_on_release_page()),
        (vec!["1.3.0", "1.2.0"], true)
    );
    let b = n.between("1.1.0");
    assert!(!b.older_on_release_page());
}

#[test]
fn twenty_listed_and_an_older_install_shows_the_older_link() {
    let n = ReleaseNotes::parse(notes_doc(&chain(20)[..19]).as_bytes()).unwrap();
    let b = n.between("1.0.0");
    assert_eq!(b.releases().len(), 19);
    assert!(!b.older_on_release_page());
    let b = n.between("0.9.0");
    assert!(b.older_on_release_page());
}

#[test]
fn the_first_release_has_nothing_older() {
    let n = notes(&[("0.2.0", Some("0.1.0")), ("0.1.0", None)]);
    let b = n.between("0.0.1");
    assert_eq!(
        (versions(&b), b.older_on_release_page()),
        (vec!["0.2.0", "0.1.0"], false)
    );
}

#[test]
fn an_install_that_is_not_semver_sees_everything_and_the_link() {
    let n = notes(&[("1.1.0", Some("1.0.0")), ("1.0.0", None)]);
    let b = n.between("dev");
    assert_eq!(
        (versions(&b), b.older_on_release_page()),
        (vec!["1.1.0", "1.0.0"], true)
    );
}

#[test]
fn build_metadata_and_pre_releases_follow_semver_precedence() {
    let n = notes(&[("1.2.0", Some("1.1.0"))]);
    assert!(n.between("1.2.0+local").releases().is_empty());
    assert_eq!(versions(&n.between("1.2.0-dev")), ["1.2.0"]);
}

// The fixture is what scripts/release-notes.sh writes for a fixed history; its bash test keeps
// the two in step, so this pins the release pipeline's output to the parser's contract.
#[test]
fn the_release_scripts_notes_json_parses() {
    let n = ReleaseNotes::parse(include_bytes!("../fixtures/notes/pipeline.json")).unwrap();
    let heads: Vec<_> = n
        .releases()
        .iter()
        .map(|e| (e.version(), e.previous(), e.date(), e.intro()))
        .collect();
    assert_eq!(
        heads,
        [
            ("0.3.0", Some("0.2.0"), Some("2026-12-01"), None),
            (
                "0.2.0",
                Some("0.1.0"),
                Some("2026-11-20"),
                Some("Two headline changes in one sentence.")
            ),
            ("0.1.0", None, Some("2026-11-01"), Some("First release.")),
        ]
    );
    type Row = (NotesKind, String, Vec<(String, Option<u64>)>);
    let groups = |i: usize| -> Vec<Row> {
        n.releases()[i]
            .groups()
            .iter()
            .map(|g| {
                let items = g
                    .items()
                    .iter()
                    .map(|it| (it.text().to_owned(), it.pr()))
                    .collect();
                (g.kind(), g.title().to_owned(), items)
            })
            .collect()
    };
    let s = |t: &str| t.to_owned();
    assert_eq!(
        groups(0),
        [
            (
                NotesKind::Features,
                s("New features"),
                vec![(s("feat(app): draw arrows on a board"), Some(123))]
            ),
            (
                NotesKind::Fixes,
                s("Fixes"),
                vec![
                    (s("fix: keep snap steady"), Some(124)),
                    (s("fix: a title with a hidden <U+202E> mark"), Some(125)),
                ]
            ),
            (
                NotesKind::Other,
                s("Something new"),
                vec![(s("odd title"), Some(126))]
            ),
        ]
    );
    assert_eq!(
        groups(1),
        [
            (
                NotesKind::Features,
                s("New features"),
                vec![(s("feat(grid): sort columns"), Some(200))]
            ),
            (
                NotesKind::Usability,
                s("Usability and accessibility"),
                vec![(s("ux: bigger hit targets"), Some(201))]
            ),
        ]
    );
    assert!(groups(2).is_empty());
    let issues: Vec<Vec<_>> = n.releases()[0]
        .groups()
        .iter()
        .flat_map(|g| g.items())
        .map(|i| i.issues().iter().map(|s| (s.text(), s.number())).collect())
        .collect();
    let snap = vec![
        ("Snap to @corner #12 fast & <b>", Some(5)),
        ("Snap jumps (again)", Some(6)),
    ];
    assert_eq!(issues, [vec![], snap, vec![], vec![]]);
    let b = n.between("0.1.0");
    assert_eq!(b.releases().len(), 2);
    assert!(!b.older_on_release_page());
}

#[test]
fn release_page_links_only_plain_versions_to_their_tag() {
    assert_eq!(
        RELEASES_URL,
        "https://github.com/PhongGuy/placemat/releases"
    );
    assert_eq!(
        release_page("0.3.0"),
        "https://github.com/PhongGuy/placemat/releases/tag/v0.3.0"
    );
    for odd in [
        "",
        "v0.3.0",
        "0.3",
        "01.2.3",
        "0.3.0-rc.1",
        "0.3.0+build",
        "0.3.0/../../evil",
        "0.3.0<U+202E>",
        " 0.3.0",
        "http://127.0.0.1/x",
    ] {
        assert_eq!(release_page(odd), RELEASES_URL, "{odd:?}");
    }
}
