//! The update keys a build trusts: how a keys file is read. The build script compiles this
//! file too, so a release build refuses exactly what the app would.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use minisign_verify::PublicKey;

/// The marker line `assets/update/keys.txt` held before a real key existed. A release build
/// refuses to compile with it (see this crate's build script), and so does [`trusted_keys`].
pub const PLACEHOLDER: &str = "PLACEMAT-UPDATE-KEY-PLACEHOLDER";

/// Why a keys file cannot be trusted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum KeysError {
    /// The file still holds [`PLACEHOLDER`].
    #[error("the update keys are still the placeholder")]
    Placeholder,
    /// The file holds no key line.
    #[error("no update key")]
    Empty,
    /// A line is not base64 of a minisign Ed25519 public key.
    #[error("line {line} is not a minisign public key of the Ed25519 kind")]
    Malformed {
        /// The 1-based line number.
        line: usize,
    },
}

/// The key lines of a keys file, each base64 of a minisign public key box, in file order.
/// Blank lines and `#` comments are skipped. The placeholder anywhere refuses the whole file,
/// so a half-finished edit can never ship, and so does any line that is no Ed25519 key.
pub fn trusted_keys(text: &str) -> Result<Vec<String>, KeysError> {
    let lines = text
        .lines()
        .enumerate()
        .map(|(i, line)| (i + 1, line.trim()))
        .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'));
    let mut keys = Vec::new();
    for (number, line) in lines {
        if line == PLACEHOLDER {
            return Err(KeysError::Placeholder);
        }
        if ed25519_key(line.as_bytes()).is_none() {
            return Err(KeysError::Malformed { line: number });
        }
        keys.push(line.to_owned());
    }
    if keys.is_empty() {
        return Err(KeysError::Empty);
    }
    Ok(keys)
}

/// The key in one line of a keys file, or `None` when it is not one the updater can use.
/// Only Ed25519: a post-quantum signature is larger than the signature file may be, and such a
/// key would also end the search for the one that signed.
pub(super) fn ed25519_key(line: &[u8]) -> Option<PublicKey> {
    let text = unbox(line)?;
    // minisign-verify keeps the kind to itself; it is the first two bytes of the key line.
    let bytes = STANDARD.decode(text.lines().nth(1)?).ok()?;
    if !bytes.starts_with(b"Ed") {
        return None;
    }
    PublicKey::decode(&text).ok()
}

/// The minisign box inside one base64 line, or `None` when it is not base64 of UTF-8 text.
pub(super) fn unbox(line: &[u8]) -> Option<String> {
    let decoded = STANDARD.decode(line.trim_ascii()).ok()?;
    String::from_utf8(decoded).ok()
}
