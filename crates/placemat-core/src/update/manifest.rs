//! The rules applied to a manifest whose signature has already been verified.

use std::collections::BTreeMap;
use std::sync::Arc;

use semver::Version;
use serde::Deserialize;

use super::config::{refused_url, url_allowed};
use super::notes::{NOTES_CAP, NotesAsset};
use super::{Available, CheckError, Format, Signed, UpdateConfig, Verified};

// Unknown fields are ignored so later manifests can add to the format.
#[derive(Deserialize)]
struct Manifest {
    version: String,
    pub_date: Option<String>,
    targets: BTreeMap<String, Entry>,
    // Read raw, so a malformed listing drops the notes and never the offer.
    notes_asset: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Entry {
    url: String,
    format: String,
    size: u64,
    sha256: String,
}

/// Applies the manifest rules to the [`Verified`] `manifest` bytes: a stable release strictly
/// newer than `cfg.current_version()` is `Some`, with the entry for `cfg.target_id()`; an older
/// or equal one is `None`. A malformed document, a pre-release or a bad entry is
/// [`CheckError::ManifestInvalid`]; a newer release without this target is
/// [`CheckError::NoEntryForTarget`].
pub fn evaluate(
    manifest: Verified<'_>,
    cfg: &UpdateConfig,
) -> Result<Option<Available>, CheckError> {
    // Messages quote echoed manifest text with `{:?}`, so no control character survives.
    let invalid = CheckError::ManifestInvalid;
    let doc: Manifest =
        serde_json::from_slice(manifest.as_bytes()).map_err(|e| invalid(e.to_string()))?;
    let remote = Version::parse(&doc.version)
        .map_err(|e| invalid(format!("version {:?}: {e}", doc.version)))?;
    if !remote.pre.is_empty() {
        return Err(invalid(format!("{:?} is a pre-release", doc.version)));
    }
    let current = Version::parse(cfg.current_version())
        .map_err(|e| invalid(format!("current version {:?}: {e}", cfg.current_version())))?;
    // Build metadata carries no precedence, so a rebuild of the same release is not newer.
    if remote.cmp_precedence(&current).is_le() {
        return Ok(None);
    }

    let mut targets = doc.targets;
    let entry = targets
        .remove(cfg.target_id())
        .ok_or_else(|| CheckError::NoEntryForTarget(cfg.target_id().to_owned()))?;
    let format = match entry.format.as_str() {
        "appimage" => Format::AppImage,
        "app" => Format::App,
        "nsis" => Format::Nsis,
        other => return Err(invalid(format!("unknown format {other:?}"))),
    };
    if !url_allowed(&entry.url, cfg.allow_loopback_http()) {
        return Err(invalid(refused_url(
            "the download URL must be a valid https URL",
            &entry.url,
        )));
    }
    if !is_sha256(&entry.sha256) {
        return Err(invalid(format!(
            "sha256 {:?} is not 64 lowercase hex",
            entry.sha256
        )));
    }
    let notes_asset = doc
        .notes_asset
        .filter(|v| !v.is_null())
        .map(|v| checked_notes_asset(&v, &doc.version, cfg.allow_loopback_http()));
    Ok(Some(Available {
        version: doc.version,
        pub_date: doc.pub_date,
        format,
        url: entry.url,
        sha256: entry.sha256,
        size: entry.size,
        timeouts: cfg.timeouts(),
        allow_loopback_http: cfg.allow_loopback_http(),
        notes_asset,
        signed: Arc::new(Signed {
            manifest: manifest.as_bytes().to_vec(),
            signature: manifest.signature().to_vec(),
        }),
    }))
}

// The notes must sit beside this release's own assets, under its `v<version>` tag, with no
// credentials or extras in the URL. Messages quote echoed text with `{:?}`.
fn checked_notes_asset(
    v: &serde_json::Value,
    version: &str,
    allow_loopback_http: bool,
) -> Result<NotesAsset, String> {
    let text = |name: &str| v.get(name).and_then(serde_json::Value::as_str);
    let url = text("url").ok_or("the notes asset has no string url")?;
    let size = v
        .get("size")
        .and_then(serde_json::Value::as_u64)
        .ok_or("the notes asset has no unsigned integer size")?;
    let sha256 = text("sha256").ok_or("the notes asset has no string sha256")?;

    let rule = "the notes URL must be a clean https URL to this release's notes.json";
    let tag = format!("v{version}");
    let well_placed = url::Url::parse(url).is_ok_and(|u| {
        let tail = ["releases", "download", tag.as_str(), "notes.json"];
        let segments: Vec<&str> = u.path_segments().map(Iterator::collect).unwrap_or_default();
        u.query().is_none()
            && u.fragment().is_none()
            && u.username().is_empty()
            && u.password().is_none()
            && segments.ends_with(&tail)
    });
    if !url_allowed(url, allow_loopback_http) || !well_placed {
        return Err(refused_url(rule, url));
    }
    if size > NOTES_CAP {
        return Err(format!(
            "the notes size {size} is over the {NOTES_CAP}-byte cap"
        ));
    }
    if !is_sha256(sha256) {
        return Err(format!("notes sha256 {sha256:?} is not 64 lowercase hex"));
    }
    Ok(NotesAsset {
        url: url.to_owned(),
        size,
        sha256: sha256.to_owned(),
    })
}

/// 64 lowercase hex characters, the only digest spelling the release writes.
fn is_sha256(s: &str) -> bool {
    let lower_hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
    s.len() == 64 && s.chars().all(lower_hex)
}

#[cfg(test)]
mod tests {
    use super::evaluate;
    use crate::update::{build_config_with, verify_manifest};
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    #[test]
    fn an_offer_keeps_the_signed_bytes_exactly() {
        let sha = "0".repeat(64);
        let m = format!(
            r#"{{ "version":"99.0.0", "targets":{{"app-windows-x86_64":{{"url":"https://example.com/a","format":"nsis","size":3,"sha256":"{sha}"}}}}}}"#
        );
        let pair = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)
            .unwrap();
        let key = STANDARD.encode(pair.pk.to_box().unwrap().to_string());
        let signature = minisign::sign(None, &pair.sk, m.as_bytes(), None, None).unwrap();
        // The trailing newline shows that the file is kept as downloaded, not as trimmed.
        let sig = format!("{}\n", STANDARD.encode(signature.to_string()));
        let target = Some("app-windows-x86_64");
        let cfg = build_config_with(true, None, None, None, &key, "1.0.0", target).unwrap();
        let verified = verify_manifest(m.as_bytes(), sig.as_bytes(), &[key]).unwrap();
        let offer = evaluate(verified, &cfg).unwrap().unwrap();
        assert_eq!(offer.signed.manifest, m.as_bytes());
        assert_eq!(offer.signed.signature, sig.as_bytes());
    }
}
