//! `verify_manifest`: any listed key, the refusals, the legacy algorithm, and a published release.

use crate::support::{TestKey, edit_box, retag_legacy};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use placemat_core::update::{CheckError, Verified, trusted_keys, verify_manifest};

const M: &[u8] = b"{\"version\":\"1.0.0\"}";

#[test]
fn verify_accepts_a_release_style_signature() {
    let k = TestKey::generate();
    assert_eq!(
        verify_manifest(M, k.sign(M).as_bytes(), &[k.key_line()]).map(|v| v.as_bytes().to_vec()),
        Ok(M.to_vec())
    );
}

#[test]
fn verify_accepts_any_listed_key() {
    let (old, new) = (TestKey::generate(), TestKey::generate());
    let keys = [old.key_line(), new.key_line()];
    assert_eq!(
        verify_manifest(M, old.sign(M).as_bytes(), &keys).map(|v| v.as_bytes().to_vec()),
        Ok(M.to_vec())
    );
    assert_eq!(
        verify_manifest(M, new.sign(M).as_bytes(), &keys).map(|v| v.as_bytes().to_vec()),
        Ok(M.to_vec())
    );
}

#[test]
fn verify_ignores_whitespace_around_signature_and_key() {
    let k = TestKey::generate();
    let sig = format!("{}\n", k.sign(M));
    let key = format!("  {}\r\n", k.key_line());
    assert_eq!(
        verify_manifest(M, sig.as_bytes(), &[key]).map(|v| v.as_bytes().to_vec()),
        Ok(M.to_vec())
    );
}

#[test]
fn verify_refuses_unknown_key() {
    let (listed, other) = (TestKey::generate(), TestKey::generate());
    assert_eq!(
        verify_manifest(M, other.sign(M).as_bytes(), &[listed.key_line()]),
        Err(CheckError::UnknownKey)
    );
}

#[test]
fn verify_skips_malformed_key_line() {
    let k = TestKey::generate();
    let sig = k.sign(M);
    let keys = ["garbage".to_owned(), "aGVsbG8=".to_owned(), k.key_line()];
    assert_eq!(
        verify_manifest(M, sig.as_bytes(), &keys).map(|v| v.as_bytes().to_vec()),
        Ok(M.to_vec())
    );
    assert_eq!(
        verify_manifest(M, sig.as_bytes(), &keys[..2]),
        Err(CheckError::UnknownKey)
    );
}

#[test]
fn verify_skips_a_post_quantum_key_line() {
    let (listed, other) = (TestKey::generate(), TestKey::post_quantum());
    let sig = listed.sign(M);
    let keys = [other.key_line(), listed.key_line()];
    assert_eq!(
        verify_manifest(M, sig.as_bytes(), &keys).map(|v| v.as_bytes().to_vec()),
        Ok(M.to_vec())
    );
}

#[test]
fn verify_refuses_edited_manifest_in_one_sentence() {
    let k = TestKey::generate();
    let sig = k.sign(M);
    let got = verify_manifest(b"{\"version\":\"9.0.0\"}", sig.as_bytes(), &[k.key_line()]);
    assert_eq!(
        got.map_err(|e| e.to_string()),
        Err(
            "the update manifest signature is invalid: the signature verification failed"
                .to_owned()
        )
    );
}

#[test]
fn verify_refuses_malformed_signature_files() {
    let k = TestKey::generate();
    for sig in ["", "not base64!", "aGVsbG8="] {
        let got = verify_manifest(M, sig.as_bytes(), &[k.key_line()]);
        assert!(
            matches!(got, Err(CheckError::ManifestSignature(_))),
            "{sig:?}: {got:?}"
        );
    }
}

#[test]
fn verify_refuses_legacy_signature() {
    let k = TestKey::generate();
    let legacy = retag_legacy(&k.sign(M));
    assert_eq!(
        verify_manifest(M, legacy.as_bytes(), &[k.key_line()]),
        refused(OTHER_KIND)
    );
}

// What the release workflow published for 0.5.0, and the keys that build trusted: signatures
// made by the distribution's minisign, which the signer in these tests cannot stand in for.
const PUBLISHED: &[u8] = include_bytes!("../fixtures/update/v0.5.0/latest.json");
const PUBLISHED_SIG: &str = include_str!("../fixtures/update/v0.5.0/latest.json.sig");
const PUBLISHED_KEYS: &str = include_str!("../fixtures/update/v0.5.0/keys.txt");

const FAILED: &str = "the signature verification failed";
const UNREADABLE: &str = "the signature file is not a minisign signature";
const OTHER_KIND: &str = "unexpected signature algorithm";

fn refused(reason: &str) -> Result<Verified<'_>, CheckError> {
    Err(CheckError::ManifestSignature(reason.to_owned()))
}

#[test]
fn verify_accepts_a_published_release() {
    let keys = trusted_keys(PUBLISHED_KEYS).unwrap();
    assert_eq!(
        verify_manifest(PUBLISHED, PUBLISHED_SIG.as_bytes(), &keys).map(|v| v.as_bytes().to_vec()),
        Ok(PUBLISHED.to_vec())
    );
}

#[test]
fn verify_refuses_any_changed_byte_of_a_published_signature() {
    let keys = trusted_keys(PUBLISHED_KEYS).unwrap();
    // The signature line past its algorithm and key id, then the whole line over the comment.
    for (line, from) in [(1, 10), (3, 0)] {
        for at in from..from + 64 {
            let sig = edit_box(PUBLISHED_SIG, |lines| {
                let mut bin = STANDARD.decode(&lines[line]).unwrap();
                assert_eq!(bin.len(), from + 64);
                bin[at] ^= 1;
                lines[line] = STANDARD.encode(bin);
            });
            let got = verify_manifest(PUBLISHED, sig.as_bytes(), &keys);
            assert_eq!(got, refused(FAILED), "line {line}, byte {at}");
        }
    }
}

#[test]
fn verify_refuses_an_edited_trusted_comment() {
    let keys = trusted_keys(PUBLISHED_KEYS).unwrap();
    let sig = edit_box(PUBLISHED_SIG, |lines| {
        assert!(lines[2].contains("file:latest.json"), "{}", lines[2]);
        lines[2] = lines[2].replace("file:latest.json", "file:newest.json");
    });
    let got = verify_manifest(PUBLISHED, sig.as_bytes(), &keys);
    assert_eq!(got, refused(FAILED));
}

#[test]
fn verify_refuses_a_truncated_signature() {
    let keys = trusted_keys(PUBLISHED_KEYS).unwrap();
    // Whole lines gone, the one over the trusted comment first.
    for kept in 0..4 {
        let sig = edit_box(PUBLISHED_SIG, |lines| lines.truncate(kept));
        let got = verify_manifest(PUBLISHED, sig.as_bytes(), &keys);
        assert_eq!(got, refused(UNREADABLE), "{kept} lines");
    }
    // Bytes gone from the end of either signature.
    for line in [1, 3] {
        let full = edit_box(PUBLISHED_SIG, |_| {});
        assert!(verify_manifest(PUBLISHED, full.as_bytes(), &keys).is_ok());
        for cut in [1, 2, 3, 32, 63, 64] {
            let sig = edit_box(PUBLISHED_SIG, |lines| {
                let mut bin = STANDARD.decode(&lines[line]).unwrap();
                bin.truncate(bin.len() - cut);
                lines[line] = STANDARD.encode(bin);
            });
            let got = verify_manifest(PUBLISHED, sig.as_bytes(), &keys);
            assert_eq!(got, refused(UNREADABLE), "line {line} without {cut} bytes");
        }
    }
}

// The key id is not signed, so a stranger can put ours on their signature.
#[test]
fn verify_refuses_another_key_under_the_release_key_id() {
    let keys = trusted_keys(PUBLISHED_KEYS).unwrap();
    let mut id = Vec::new();
    edit_box(PUBLISHED_SIG, |lines| {
        id = STANDARD.decode(&lines[1]).unwrap()[2..10].to_vec();
    });
    let other = TestKey::generate();
    let sig = other.sign(PUBLISHED);
    assert_eq!(
        verify_manifest(PUBLISHED, sig.as_bytes(), &keys),
        Err(CheckError::UnknownKey)
    );
    let sig = edit_box(&sig, |lines| {
        let mut bin = STANDARD.decode(&lines[1]).unwrap();
        bin[2..10].copy_from_slice(&id);
        lines[1] = STANDARD.encode(bin);
    });
    let got = verify_manifest(PUBLISHED, sig.as_bytes(), &keys);
    assert_eq!(got, refused(FAILED));
}

// minisign 2 signs with SLH-DSA; a key of the other kind must never vouch for one, whatever
// key id the box names.
#[test]
fn verify_refuses_a_post_quantum_signature_under_an_ed25519_key_id() {
    const SLH_DSA_BYTES: usize = 7856;
    let keys = trusted_keys(PUBLISHED_KEYS).unwrap();
    let sig = edit_box(PUBLISHED_SIG, |lines| {
        let mut bin = STANDARD.decode(&lines[1]).unwrap();
        bin[..2].copy_from_slice(b"SL");
        bin.resize(10 + SLH_DSA_BYTES, 0);
        lines[1] = STANDARD.encode(bin);
        // These carry no second signature, so the box ends after the trusted comment.
        lines.truncate(3);
    });
    let got = verify_manifest(PUBLISHED, sig.as_bytes(), &keys);
    assert_eq!(got, refused(OTHER_KIND));
}
