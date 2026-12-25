//! `evaluate`: the manifest rules on bytes whose signature already verified.

use crate::support::{KEY_LINE, SHA, TARGET, TestKey, manifest, signed_evaluate};
use placemat_core::update::{CheckError, Format, UpdateConfig, build_config_with, verify_manifest};

const ART: &str = "https://example.com/Placemat.AppImage";

// A release-build config, so loopback http is not allowed.
fn release(current: &str) -> UpdateConfig {
    build_config_with(true, None, None, None, KEY_LINE, current, Some(TARGET)).unwrap()
}

// A non-release config under the test feed override, so loopback http is allowed.
fn local(current: &str) -> UpdateConfig {
    let url = Some("http://127.0.0.1:9/latest.json");
    build_config_with(false, None, url, Some(KEY_LINE), "", current, Some(TARGET)).unwrap()
}

fn own(version: &str) -> String {
    manifest(version, "appimage", ART, SHA)
}

#[test]
fn a_verified_manifest_keeps_the_signature_it_was_checked_with() {
    let k = TestKey::generate();
    let m = manifest("99.0.0", "nsis", "https://example.com/a", SHA);
    let sig = k.sign(m.as_bytes());
    let v = verify_manifest(m.as_bytes(), sig.as_bytes(), &[k.key_line()]).unwrap();
    assert_eq!(v.as_bytes(), m.as_bytes());
    assert_eq!(v.signature(), sig.as_bytes());
}

#[test]
fn evaluate_offers_a_newer_stable_release() {
    let a = signed_evaluate(own("1.2.0").as_bytes(), &release("1.1.9"))
        .unwrap()
        .expect("offered");
    assert_eq!(a.version(), "1.2.0");
    assert_eq!(a.pub_date(), Some("2026-11-01T12:00:00Z"));
    assert_eq!(a.format(), Format::AppImage);
    assert_eq!((a.url(), a.sha256(), a.size()), (ART, SHA, 3));
}

#[test]
fn evaluate_offers_only_strictly_newer() {
    for (remote, current) in [
        ("1.0.1", "1.0.0"),
        ("2.0.0", "1.9.9"),
        ("1.0.0", "1.0.0-dev"),
    ] {
        let got = signed_evaluate(own(remote).as_bytes(), &release(current)).unwrap();
        assert!(got.is_some(), "{remote} against {current}");
    }
}

#[test]
fn evaluate_ignores_equal() {
    for (remote, current) in [("1.0.0", "1.0.0"), ("1.0.0+rebuild", "1.0.0")] {
        assert_eq!(
            signed_evaluate(own(remote).as_bytes(), &release(current)),
            Ok(None),
            "{remote}"
        );
    }
}

#[test]
fn evaluate_ignores_older() {
    for remote in ["0.9.9", "0.1.0"] {
        assert_eq!(
            signed_evaluate(own(remote).as_bytes(), &release("1.0.0")),
            Ok(None),
            "{remote}"
        );
    }
}

#[test]
fn evaluate_refuses_prerelease() {
    for v in ["1.2.0-rc.1", "9.0.0-beta"] {
        let got = signed_evaluate(own(v).as_bytes(), &release("0.1.0"));
        assert!(
            matches!(got, Err(CheckError::ManifestInvalid(_))),
            "{v}: {got:?}"
        );
    }
}

#[test]
fn evaluate_refuses_bad_version() {
    let remote = signed_evaluate(own("two").as_bytes(), &release("1.0.0"));
    assert!(
        matches!(remote, Err(CheckError::ManifestInvalid(_))),
        "{remote:?}"
    );
    let current = signed_evaluate(own("2.0.0").as_bytes(), &release("not-semver"));
    assert!(
        matches!(current, Err(CheckError::ManifestInvalid(_))),
        "{current:?}"
    );
}

#[test]
fn evaluate_missing_target_is_no_entry() {
    let m = own("2.0.0").replace(TARGET, "app-plan9-mips");
    assert_eq!(
        signed_evaluate(m.as_bytes(), &release("0.1.0")),
        Err(CheckError::NoEntryForTarget(TARGET.to_owned()))
    );
}

#[test]
fn evaluate_refuses_malformed_documents_and_entries() {
    let bad = [
        "not json".to_owned(),
        r#"{"targets":{}}"#.to_owned(),
        format!(
            r#"{{"version":"2.0.0","targets":{{"{TARGET}":{{"url":"{ART}","format":"appimage","sha256":"{SHA}"}}}}}}"#
        ),
        manifest("2.0.0", "dmg", ART, SHA),
        manifest("2.0.0", "binary", ART, SHA),
        manifest("2.0.0", "appimage", "http://example.com/a", SHA),
        manifest("2.0.0", "appimage", "ftp://example.com/a", SHA),
        manifest("2.0.0", "appimage", ART, "abc"),
        manifest("2.0.0", "appimage", ART, &SHA.to_uppercase()),
    ];
    for m in bad {
        let got = signed_evaluate(m.as_bytes(), &release("0.1.0"));
        assert!(
            matches!(got, Err(CheckError::ManifestInvalid(_))),
            "{m}: {got:?}"
        );
    }
}

#[test]
fn evaluate_maps_every_format() {
    for (name, format) in [
        ("appimage", Format::AppImage),
        ("app", Format::App),
        ("nsis", Format::Nsis),
    ] {
        let m = manifest("2.0.0", name, ART, SHA);
        let a = signed_evaluate(m.as_bytes(), &release("0.1.0"))
            .unwrap()
            .expect("offered");
        assert_eq!(a.format(), format, "{name}");
    }
}

#[test]
fn evaluate_refuses_loopback_http_artifact_when_not_allowed() {
    let m = manifest("2.0.0", "appimage", "http://127.0.0.1:9/a", SHA);
    let got = signed_evaluate(m.as_bytes(), &release("0.1.0"));
    assert!(
        matches!(got, Err(CheckError::ManifestInvalid(_))),
        "{got:?}"
    );
    let a = signed_evaluate(m.as_bytes(), &local("0.1.0"))
        .unwrap()
        .expect("offered under the override");
    assert_eq!(a.url(), "http://127.0.0.1:9/a");
    let far = manifest("2.0.0", "appimage", "http://example.com/a", SHA);
    let got = signed_evaluate(far.as_bytes(), &local("0.1.0"));
    assert!(
        matches!(got, Err(CheckError::ManifestInvalid(_))),
        "{got:?}"
    );
}

#[test]
fn evaluate_error_keeps_download_url_credentials_out() {
    let m = manifest(
        "2.0.0",
        "appimage",
        "http://user:hunter2@example.com/a",
        SHA,
    );
    let text = signed_evaluate(m.as_bytes(), &release("0.1.0"))
        .unwrap_err()
        .to_string();
    assert!(text.contains("example.com/a"), "{text}");
    assert!(
        !text.contains("user") && !text.contains("hunter2"),
        "{text}"
    );
}

#[test]
fn evaluate_error_keeps_unparsable_url_credentials_out() {
    for url in [
        "http://user:hun/ter2@example.com/a",
        "http://us er:hunter2@example.com/a",
    ] {
        let m = manifest("2.0.0", "appimage", url, SHA);
        let text = signed_evaluate(m.as_bytes(), &release("0.1.0"))
            .unwrap_err()
            .to_string();
        for secret in ["hun", "ter2", "user", "us er", "us%20er"] {
            assert!(!text.contains(secret), "{url}: {text}");
        }
    }
}

#[test]
fn evaluate_refuses_an_unparsable_https_download_url_as_invalid() {
    let m = manifest("2.0.0", "appimage", "https://[bad", SHA);
    let text = signed_evaluate(m.as_bytes(), &release("0.1.0"))
        .unwrap_err()
        .to_string();
    assert!(
        text.contains("the download URL must be a valid https URL"),
        "{text}"
    );
}

fn notes_url(version: &str) -> String {
    format!("https://github.com/PhongGuy/placemat/releases/download/v{version}/notes.json")
}

fn asset(url: &str, size: u64, sha: &str) -> String {
    format!(r#"{{"url":"{url}","size":{size},"sha256":"{sha}"}}"#)
}

// The same offer as `own`, plus a raw `notes_asset` value and another unknown field.
fn with_notes(version: &str, notes: &str) -> String {
    format!(
        r#"{{"version":"{version}","pub_date":"2026-11-01T12:00:00Z","extra":1,"later":{{"a":[1]}},
          "targets":{{"{TARGET}":{{"url":"{ART}","format":"appimage","size":3,"sha256":"{SHA}"}}}},
          "notes_asset":{notes}}}"#
    )
}

#[test]
fn evaluate_reads_a_listed_notes_asset() {
    let m = with_notes("1.2.0", &asset(&notes_url("1.2.0"), 5123, SHA));
    let a = signed_evaluate(m.as_bytes(), &release("1.1.0"))
        .unwrap()
        .expect("offered");
    let n = a.notes_asset().expect("listed").expect("valid");
    assert_eq!(
        (n.url(), n.size(), n.sha256()),
        (notes_url("1.2.0").as_str(), 5123, SHA)
    );
}

#[test]
fn evaluate_without_notes_asset_or_with_null_lists_none() {
    let a = signed_evaluate(own("1.2.0").as_bytes(), &release("1.1.0"))
        .unwrap()
        .unwrap();
    assert_eq!(a.notes_asset(), None);
    let m = with_notes("1.2.0", "null");
    let a = signed_evaluate(m.as_bytes(), &release("1.1.0"))
        .unwrap()
        .unwrap();
    assert_eq!(a.notes_asset(), None);
}

// A client that predates notes, or a notes field it cannot use, must see the very same offer.
#[test]
fn notes_asset_never_changes_the_offer() {
    let plain = signed_evaluate(own("1.2.0").as_bytes(), &release("1.1.0"))
        .unwrap()
        .unwrap();
    for notes in [
        asset(&notes_url("1.2.0"), 1, SHA),
        "\"nope\"".to_owned(),
        "[1]".to_owned(),
    ] {
        let a = signed_evaluate(with_notes("1.2.0", &notes).as_bytes(), &release("1.1.0"))
            .unwrap()
            .expect("still offered");
        assert_eq!(
            (
                a.version(),
                a.pub_date(),
                a.format(),
                a.url(),
                a.sha256(),
                a.size()
            ),
            (
                plain.version(),
                plain.pub_date(),
                plain.format(),
                plain.url(),
                plain.sha256(),
                plain.size()
            ),
            "{notes}"
        );
    }
}

#[test]
fn a_notes_asset_that_breaks_a_rule_is_dropped_with_a_reason() {
    let good = notes_url("1.2.0");
    let base = "https://github.com/PhongGuy/placemat/releases/download";
    let bad = [
        "\"nope\"".to_owned(),
        "42".to_owned(),
        "[]".to_owned(),
        format!(r#"{{"size":1,"sha256":"{SHA}"}}"#),
        format!(r#"{{"url":"{good}","sha256":"{SHA}"}}"#),
        format!(r#"{{"url":"{good}","size":1}}"#),
        format!(r#"{{"url":"{good}","size":"1","sha256":"{SHA}"}}"#),
        format!(r#"{{"url":"{good}","size":-1,"sha256":"{SHA}"}}"#),
        asset(&good.replace("https://", "http://"), 1, SHA),
        asset(&format!("{base}/v1.1.0/notes.json"), 1, SHA),
        asset(&format!("{base}/v1.2.0/notes.md"), 1, SHA),
        asset(&format!("{base}/v1.2.0/notes.json/x"), 1, SHA),
        asset(&format!("{base}/1.2.0/notes.json"), 1, SHA),
        asset(&format!("{good}?x=1"), 1, SHA),
        asset(&format!("{good}#top"), 1, SHA),
        asset(&good.replace("https://", "https://u@"), 1, SHA),
        asset("not a url", 1, SHA),
        asset(&good, 48 * 1024 + 1, SHA),
        asset(&good, 1, &SHA.to_uppercase()),
        asset(&good, 1, &SHA[1..]),
    ];
    for notes in bad {
        let a = signed_evaluate(with_notes("1.2.0", &notes).as_bytes(), &release("1.1.0"))
            .unwrap()
            .expect("still offered");
        assert!(
            matches!(a.notes_asset(), Some(Err(m)) if !m.is_empty()),
            "{notes}: {:?}",
            a.notes_asset()
        );
    }
}

#[test]
fn a_notes_asset_at_the_cap_is_kept() {
    let m = with_notes("1.2.0", &asset(&notes_url("1.2.0"), 48 * 1024, SHA));
    let a = signed_evaluate(m.as_bytes(), &release("1.1.0"))
        .unwrap()
        .unwrap();
    assert_eq!(
        a.notes_asset().unwrap().unwrap().size(),
        placemat_core::update::NOTES_CAP
    );
}

#[test]
fn a_notes_reason_keeps_url_credentials_out() {
    let url = notes_url("1.2.0").replace("https://", "https://user:hunter2@");
    let a = signed_evaluate(
        with_notes("1.2.0", &asset(&url, 1, SHA)).as_bytes(),
        &release("1.1.0"),
    )
    .unwrap()
    .unwrap();
    let Some(Err(m)) = a.notes_asset() else {
        panic!("{:?}", a.notes_asset())
    };
    assert!(!m.contains("hunter2"), "{m}");
}

#[test]
fn loopback_http_notes_follow_the_config_bit() {
    let url = "http://127.0.0.1:9/releases/download/v1.2.0/notes.json";
    let m = with_notes("1.2.0", &asset(url, 1, SHA));
    let a = signed_evaluate(m.as_bytes(), &local("1.1.0"))
        .unwrap()
        .unwrap();
    assert_eq!(a.notes_asset().unwrap().unwrap().url(), url);
    let a = signed_evaluate(m.as_bytes(), &release("1.1.0"))
        .unwrap()
        .unwrap();
    assert!(matches!(a.notes_asset(), Some(Err(_))));
}
