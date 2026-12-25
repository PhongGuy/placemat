//! Updates held on disk for a later process: each is a folder with the artifact and the signed
//! manifest that lists it. Nothing in such a folder is trusted; it is checked from nothing
//! every time it is read.

use std::cmp::Reverse;
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};

use semver::{BuildMetadata, Version};

use super::apply::rehash;
use super::bundle::{failed, remove_tree};
use super::claim::{Claim, Probe, is_nonce, lock_name, probe};
use super::fetch::{MANIFEST_CAP, SIGNATURE_CAP};
use super::{Format, InstallError, Staged, UpdateConfig, evaluate, verify_manifest};

const PREFIX: &str = "placemat-pending-";
const TEMPORARY: &str = "tmp-";
const ARTIFACT: &str = "artifact.exe";
const MANIFEST: &str = "latest.json";
const SIGNATURE: &str = "latest.json.sig";

/// Moves `staged` with its signed manifest into `<dir>/placemat-pending-<version>`, where `dir`
/// is the folder it is staged in, for a later process to install. A good copy of that version
/// already there stays, and `staged` is removed; anything else at that name is replaced, a good
/// copy of another version included.
/// An update `cfg` would not accept is [`InstallError::HashMismatch`]. On an error nothing new is
/// pending; removing `staged`'s file and putting back what was there are best effort.
/// The claim `staged` came from must be held until this returns, or a sweep may take the files.
pub fn hold(staged: Staged, cfg: &UpdateConfig) -> Result<(), InstallError> {
    debug_assert!(
        Version::parse(staged.version()).is_ok(),
        "the version names a folder, so it must hold no path separator"
    );
    let at = sibling(staged.path(), staged.version());
    let new = temporary(staged.path(), staged.nonce());
    let already = || verified(&at, cfg).is_ok_and(|there| there.version() == staged.version());
    if already() {
        remove(staged.path());
        return Ok(());
    }
    if let Err(e) = std::fs::create_dir(&new) {
        remove(staged.path());
        return Err(failed(&new, &new, e));
    }
    let held = fill(&staged, &new)
        .map_err(|e| failed(&new, &new, e))
        // Only bytes proven wrong stop here: a scanner reading the new files right now proves
        // nothing, and whoever installs them checks again.
        .and_then(|()| match verified(&new, cfg) {
            Err(Fault::Bad) => Err(InstallError::HashMismatch),
            Ok(_) | Err(Fault::Unreadable) => Ok(()),
        })
        .and_then(|()| place(&new, &at, already).map_err(|e| failed(&at, &at, e)));
    // Both are gone already once the folder is in place.
    remove(staged.path());
    remove(&new);
    held
}

/// What may be installed from `dir`, best first: `own` and every pending update that verifies,
/// newest first, `own` before a pending one of the same version. A pending folder proven bad is
/// removed, best effort; one that cannot be read now is skipped and kept. Temporary folders are
/// ignored.
pub fn candidates(own: Option<Staged>, dir: &Path, cfg: &UpdateConfig) -> Vec<Staged> {
    let mut found: Vec<Staged> = own.into_iter().collect();
    for (at, name) in pending(dir) {
        if !matches!(name, Name::Version(_)) {
            continue;
        }
        let mut seen = verified(&at, cfg);
        // Kept means another window changed the folder since that look, or it could not be moved
        // aside. One more look tells a good update from one that stays bad and is skipped.
        if matches!(seen, Err(Fault::Bad)) && !remove_bad(&at, dir, cfg) {
            seen = verified(&at, cfg);
        }
        found.extend(seen.ok());
    }
    // Build metadata carries no precedence, so it is left out, as in `evaluate`. The sort is
    // stable, so `own`, pushed first, stays ahead of its equals.
    found.sort_by_cached_key(|staged| {
        let version = Version::parse(staged.version()).ok();
        Reverse(version.map(|v| Version {
            build: BuildMetadata::EMPTY,
            ..v
        }))
    });
    found
}

/// Whether `dir` holds a name a pending update could have, temporary ones aside; nothing is read
/// or checked.
pub fn has_pending(dir: &Path) -> bool {
    pending(dir).any(|(_, name)| matches!(name, Name::Version(_)))
}

/// Removes a staged file that will not be installed, with its pending folder if it is in one.
pub fn discard_staged(staged: Staged) {
    let path = staged.path();
    let folder = path
        .parent()
        .filter(|_| path.file_name().is_some_and(|n| n == ARTIFACT))
        .filter(|p| matches!(name_of(p), Some(Name::Version(_))));
    remove(folder.unwrap_or(path));
}

/// Removes from `dir` each pending folder whose name says a version not newer than `current`
/// and each temporary one whose claim no live process holds, best effort. Reads no contents. A
/// file or a link under such a name goes too, never what the link names. A `current` that is not
/// a version removes only temporary ones.
pub fn sweep_pending(dir: &Path, current: &str) {
    let current = Version::parse(current).ok();
    for (at, name) in pending(dir) {
        match name {
            Name::Version(version) => {
                // The same order `evaluate` uses, so nothing it would still offer goes here.
                if current
                    .as_ref()
                    .is_some_and(|now| version.cmp_precedence(now).is_le())
                {
                    remove(&at);
                }
            }
            Name::Temporary(nonce) => match probe(&dir.join(lock_name(&nonce))) {
                Probe::Missing => remove(&at),
                // The lock is held across the remove, so no process owns the folder meanwhile.
                Probe::Unlocked(_held) => remove(&at),
                Probe::Held => {}
            },
        }
    }
}

/// What a name with the pending prefix says.
enum Name {
    /// A pending update, of this version if the name is right.
    Version(Version),
    /// A folder not yet, or no longer, pending, under this nonce.
    Temporary(String),
}

/// Reads the last part of `path` as one of the two pending names; any other is `None`.
fn name_of(path: &Path) -> Option<Name> {
    let tail = path.file_name()?.to_str()?.strip_prefix(PREFIX)?;
    match tail.strip_prefix(TEMPORARY) {
        Some(nonce) => is_nonce(nonce).then(|| Name::Temporary(nonce.to_owned())),
        None => Version::parse(tail).ok().map(Name::Version),
    }
}

/// Everything in `dir` under a pending name, whatever is there: a folder, a file or a link.
fn pending(dir: &Path) -> impl Iterator<Item = (PathBuf, Name)> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter_map(|entry| {
        let path = entry.path();
        name_of(&path).map(|name| (path, name))
    })
}

/// Removes what is at `at` in `dir` if it is still proven bad, and says whether it did. Another
/// window can put a good update there at any moment, so it is moved aside and checked again
/// where no one else writes; anything not proven bad goes back.
fn remove_bad(at: &Path, dir: &Path, cfg: &UpdateConfig) -> bool {
    // The claim keeps a window starting right now from sweeping the folder while it is aside.
    let Ok(claim) = Claim::new(dir) else {
        return false;
    };
    let aside = temporary(at, claim.nonce());
    if std::fs::rename(at, &aside).is_err() {
        return false;
    }
    if matches!(verified(&aside, cfg), Err(Fault::Bad)) {
        remove(&aside);
        return true;
    }
    let _ = std::fs::rename(&aside, at);
    false
}

/// Moves the artifact into the folder `new` and writes its proof beside it.
fn fill(staged: &Staged, new: &Path) -> std::io::Result<()> {
    std::fs::rename(staged.path(), new.join(ARTIFACT))?;
    std::fs::write(new.join(MANIFEST), &staged.signed.manifest)?;
    std::fs::write(new.join(SIGNATURE), &staged.signed.signature)
}

/// Puts the folder `new` at `at`, unless `already` says the same update is there: another window
/// can place it at any moment.
fn place(new: &Path, at: &Path, already: impl Fn() -> bool) -> std::io::Result<()> {
    // A plain rename never replaces a folder that holds files, so a good copy that got there
    // first is seen here and stays where other windows look for it.
    if std::fs::rename(new, at).is_ok() || already() {
        return Ok(());
    }
    match swap(new, at) {
        Err(_) if already() => Ok(()),
        placed => placed,
    }
}

/// Renames the folder `new` to `at`. What was at `at` is moved aside whole and removed only
/// once `new` is in place, so a failure never leaves it half deleted.
fn swap(new: &Path, at: &Path) -> std::io::Result<()> {
    // A temporary name no claim holds, so the sweep removes one left by a crash.
    let aside = temporary(at, &format!("{:016x}", fastrand::u64(..)));
    let moved = match std::fs::rename(at, &aside) {
        Ok(()) => true,
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    if let Err(e) = std::fs::rename(new, at) {
        if moved {
            let _ = std::fs::rename(&aside, at);
        }
        return Err(e);
    }
    remove(&aside);
    Ok(())
}

/// Why a pending folder is not an update to install.
#[derive(Debug, PartialEq, Eq)]
enum Fault {
    /// Proven bad: missing, a link, too long, or failing a check.
    Bad,
    /// Could not be read just now, so nothing is known.
    Unreadable,
}

impl From<std::io::Error> for Fault {
    fn from(e: std::io::Error) -> Fault {
        if e.kind() == ErrorKind::NotFound {
            Fault::Bad
        } else {
            Fault::Unreadable
        }
    }
}

/// The update in the folder `path`, checked from nothing: a real folder holding real files, a
/// signature by `cfg`'s keys, a release newer than `cfg.current_version()`, the NSIS format,
/// and an artifact of the listed size and digest.
fn verified(path: &Path, cfg: &UpdateConfig) -> Result<Staged, Fault> {
    if !std::fs::symlink_metadata(path)?.is_dir() {
        return Err(Fault::Bad);
    }
    let manifest = read_capped(&path.join(MANIFEST), MANIFEST_CAP)?;
    let signature = read_capped(&path.join(SIGNATURE), SIGNATURE_CAP)?;
    let offer = verify_manifest(&manifest, &signature, cfg.keys())
        .and_then(|signed| evaluate(signed, cfg))
        .ok()
        .flatten()
        .filter(|offer| offer.format() == Format::Nsis)
        .ok_or(Fault::Bad)?;
    let staged = Staged {
        path: path.join(ARTIFACT),
        version: offer.version,
        format: offer.format,
        sha256: offer.sha256,
        size: offer.size,
        // Only a macOS install names its work after the claim, and none is ever held.
        nonce: String::new(),
        signed: offer.signed,
    };
    // Checked here as well, because the re-hash reports a link and a failed read alike.
    if !std::fs::symlink_metadata(staged.path())?.is_file() {
        return Err(Fault::Bad);
    }
    match rehash(&staged) {
        Ok(()) => Ok(staged),
        Err(InstallError::HashMismatch) => Err(Fault::Bad),
        Err(_) => Err(Fault::Unreadable),
    }
}

/// The whole regular file `path`, never a link's target; one over `cap` bytes is bad.
fn read_capped(path: &Path, cap: u64) -> Result<Vec<u8>, Fault> {
    // The open below follows links, so they are refused first.
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(Fault::Bad);
    }
    let (file, _) = crate::fsx::open_regular(path)?.ok_or(Fault::Bad)?;
    let mut bytes = Vec::new();
    file.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err(Fault::Bad);
    }
    Ok(bytes)
}

/// The pending name ending in `tail`, beside `path`.
fn sibling(path: &Path, tail: &str) -> PathBuf {
    path.with_file_name(format!("{PREFIX}{tail}"))
}

/// The name of a folder not yet, or no longer, a pending update.
fn temporary(path: &Path, nonce: &str) -> PathBuf {
    sibling(path, &format!("{TEMPORARY}{nonce}"))
}

/// Removes whatever is at `path`, best effort: a folder with its contents, a link only itself.
fn remove(path: &Path) {
    remove_tree(path);
    // Windows removes a junction or a link to a folder only as a folder.
    let _ = std::fs::remove_dir(path);
}

#[cfg(test)]
mod tests {
    use super::{ARTIFACT, Fault, MANIFEST, SIGNATURE, place, swap, verified};
    use crate::update::{UpdateConfig, build_config_with};
    use std::path::Path;

    // Every fault here is found before a signature is checked, so any well-formed key will do.
    fn config() -> UpdateConfig {
        let target = Some("app-windows-x86_64");
        let keys = crate::update::COMPILED_KEYS;
        build_config_with(true, None, None, None, keys, "1.0.0", target).unwrap()
    }

    fn fill(dir: &Path) {
        std::fs::create_dir(dir).unwrap();
        for name in [ARTIFACT, MANIFEST, SIGNATURE] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
    }

    #[test]
    fn a_missing_folder_a_missing_file_and_a_file_in_its_place_are_proven_bad() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("at");
        let cfg = config();
        assert_eq!(verified(&at, &cfg).unwrap_err(), Fault::Bad, "no folder");
        std::fs::write(&at, b"x").unwrap();
        assert_eq!(verified(&at, &cfg).unwrap_err(), Fault::Bad, "a file");
        for name in [ARTIFACT, MANIFEST, SIGNATURE] {
            let at = dir.path().join(format!("no-{name}"));
            fill(&at);
            std::fs::remove_file(at.join(name)).unwrap();
            assert_eq!(verified(&at, &cfg).unwrap_err(), Fault::Bad, "no {name}");
        }
    }

    // The signature beside it cannot be read, so only the cap can call this folder bad.
    #[cfg(unix)]
    #[test]
    fn a_manifest_over_its_cap_is_proven_bad_before_anything_else_is_read() {
        use super::MANIFEST_CAP;
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("at");
        fill(&at);
        let sealed = std::fs::Permissions::from_mode(0o000);
        std::fs::set_permissions(at.join(SIGNATURE), sealed).unwrap();
        let long = |n: u64| std::fs::File::create(at.join(MANIFEST)).unwrap().set_len(n);
        long(MANIFEST_CAP + 1).unwrap();
        assert_eq!(verified(&at, &config()).unwrap_err(), Fault::Bad);
        long(MANIFEST_CAP).unwrap();
        assert_eq!(verified(&at, &config()).unwrap_err(), Fault::Unreadable);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_opened_proves_nothing() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        for name in [MANIFEST, SIGNATURE] {
            let at = dir.path().join(format!("sealed-{name}"));
            fill(&at);
            let sealed = std::fs::Permissions::from_mode(0o000);
            std::fs::set_permissions(at.join(name), sealed).unwrap();
            assert_eq!(
                verified(&at, &config()).unwrap_err(),
                Fault::Unreadable,
                "{name}"
            );
        }
    }

    // Between the look that found a fault and the removal, another window may have put its own
    // update there. One that only cannot be read stands in for it here.
    #[cfg(unix)]
    #[test]
    fn what_is_no_longer_proven_bad_is_put_back_whole() {
        use super::remove_bad;
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("placemat-pending-2.0.0");
        fill(&at);
        let mode =
            |m| std::fs::set_permissions(at.join(MANIFEST), std::fs::Permissions::from_mode(m));
        mode(0o000).unwrap();
        assert!(!remove_bad(&at, dir.path(), &config()));
        for name in [ARTIFACT, MANIFEST, SIGNATURE] {
            assert!(at.join(name).exists(), "{name}");
        }
        mode(0o600).unwrap();
        assert!(remove_bad(&at, dir.path(), &config()));
        assert!(!at.exists());
    }

    // What was in the way may be a good update nothing could read just now, so a swap that
    // fails halfway must give it back whole.
    #[test]
    fn a_swap_that_fails_puts_the_old_folder_back() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("at");
        fill(&at);
        let got = swap(&dir.path().join("missing"), &at);
        assert!(got.is_err(), "{got:?}");
        for name in [ARTIFACT, MANIFEST, SIGNATURE] {
            assert_eq!(std::fs::read(at.join(name)).unwrap(), b"x", "{name}");
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_swap_that_loses_to_the_same_update_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let (missing, at) = (dir.path().join("missing"), dir.path().join("at"));
        fill(&at);
        assert!(place(&missing, &at, || false).is_err());
        // Not there at the look before the swap, there at the one after.
        let looks = std::cell::Cell::new(0);
        let appears = || looks.replace(looks.get() + 1) > 0;
        assert!(place(&missing, &at, appears).is_ok());
        assert!(at.join(ARTIFACT).exists());
    }

    // Moving a good copy aside would leave the name empty for a moment, and another window
    // looking just then would find nothing to install.
    #[test]
    fn the_same_update_already_there_is_never_moved() {
        let dir = tempfile::tempdir().unwrap();
        let (new, at) = (dir.path().join("new"), dir.path().join("at"));
        fill(&at);
        fill(&new);
        std::fs::write(new.join(ARTIFACT), b"new").unwrap();
        place(&new, &at, || true).unwrap();
        assert_eq!(std::fs::read(at.join(ARTIFACT)).unwrap(), b"x");
        assert!(new.exists());
    }

    #[test]
    fn a_swap_leaves_only_the_new_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (new, at) = (dir.path().join("new"), dir.path().join("at"));
        fill(&at);
        std::fs::create_dir(&new).unwrap();
        swap(&new, &at).unwrap();
        assert_eq!(std::fs::read_dir(&at).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
