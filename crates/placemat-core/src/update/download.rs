//! The artifact download: streamed to a private `.part`, capped at the listed size, hashed on
//! the way, and renamed into place only once its length and digest match the offer.

use std::fs::File;
use std::io::{ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest as _, Sha256};

use super::claim::{Claim, PREFIX};
use super::config::without_userinfo;
use super::fetch::agent;
use super::{Available, DownloadError, Format, Staged};

const CHUNK: usize = 64 * 1024;

/// Streams the artifact to `<name>.part` in `claim.dir()`, then renames it to `<name>`:
/// `placemat-update-<nonce>-<version>` plus `.AppImage`, `.app.tar.gz` or `.exe`. The `.part` is
/// created exclusively (mode 0600 on Unix) before any request, or the result is
/// [`DownloadError::NotWritable`]. A body longer or shorter than listed is
/// [`DownloadError::SizeMismatch`], a wrong digest [`DownloadError::HashMismatch`], a 404
/// [`DownloadError::ArtifactMissing`] and any other non-success [`DownloadError::Http`]. Every
/// failure removes the `.part`. `progress(received, size)` runs after each chunk is written.
pub fn download(
    a: &Available,
    claim: &Claim,
    progress: impl FnMut(u64, u64),
) -> Result<Staged, DownloadError> {
    let dir = claim.dir();
    let name = staged_name(claim.nonce(), a);
    let path = dir.join(&name);
    let part = dir.join(format!("{name}.part"));
    // A `.part` left by an earlier crash is never resumed: its bytes were never verified.
    let _ = std::fs::remove_file(&part);
    // Created exclusively, so a link planted after the remove is refused rather than followed.
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options
        .open(&part)
        .map_err(|_| DownloadError::NotWritable(dir.to_path_buf()))?;
    let renamed = stream(a, file, &part, progress)
        .and_then(|()| std::fs::rename(&part, &path).map_err(|e| io(&path, &e)));
    if let Err(e) = renamed {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    Ok(Staged {
        path,
        version: a.version.clone(),
        format: a.format,
        sha256: a.sha256.clone(),
        size: a.size,
        nonce: claim.nonce().to_owned(),
        signed: Arc::clone(&a.signed),
    })
}

/// The staged file name; the nonce comes first because a version may contain `-`, and
/// installers recognise an AppImage, app bundle or `.exe` by its suffix.
fn staged_name(nonce: &str, a: &Available) -> String {
    let suffix = match a.format {
        Format::AppImage => ".AppImage",
        Format::App => ".app.tar.gz",
        Format::Nsis => ".exe",
    };
    format!("{PREFIX}{nonce}-{}{suffix}", a.version)
}

/// Writes the body into `file`, never past `a.size` bytes, then checks its length and digest.
fn stream(
    a: &Available,
    mut file: File,
    part: &Path,
    mut progress: impl FnMut(u64, u64),
) -> Result<(), DownloadError> {
    // Plain http follows the offer's bit, copied from the config, never the URL text.
    let https_only = !a.allow_loopback_http;
    let response = agent(&a.timeouts, a.timeouts.artifact, https_only)
        .get(&a.url)
        .call()
        .map_err(transport)?;
    let status = response.status();
    if status.as_u16() == 404 {
        return Err(DownloadError::ArtifactMissing);
    }
    if !status.is_success() {
        return Err(DownloadError::Http(status.as_u16()));
    }
    // ureq's reader has no limit of its own, so this loop is the size cap.
    let mut reader = response.into_body().into_reader();
    let mut buf = vec![0u8; CHUNK];
    let mut hasher = Sha256::new();
    let mut received = 0u64;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            // A body read error wraps the ureq error, so a timeout stays a timeout.
            Err(e) => return Err(transport(ureq::Error::from(e))),
        };
        let got = received + n as u64;
        if got > a.size {
            return Err(DownloadError::SizeMismatch {
                expected: a.size,
                got,
            });
        }
        let chunk = buf.get(..n).unwrap_or_default();
        file.write_all(chunk).map_err(|e| io(part, &e))?;
        hasher.update(chunk);
        received = got;
        progress(received, a.size);
    }
    if received != a.size {
        return Err(DownloadError::SizeMismatch {
            expected: a.size,
            got: received,
        });
    }
    file.sync_all().map_err(|e| io(part, &e))?;
    if hex::encode(hasher.finalize()) != a.sha256 {
        return Err(DownloadError::HashMismatch);
    }
    Ok(())
}

fn io(path: &Path, e: &std::io::Error) -> DownloadError {
    DownloadError::Io {
        path: PathBuf::from(path),
        message: e.to_string(),
    }
}

/// The download's twin of the check's mapping: a time limit is `Timeout`, anything else
/// (a refused http hop included) means the server could not be reached.
fn transport(e: ureq::Error) -> DownloadError {
    if matches!(e, ureq::Error::Timeout(_)) {
        DownloadError::Timeout
    } else {
        DownloadError::Offline(without_userinfo(&e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::download;
    use crate::update::{Available, DownloadError, Format, Signed, Timeouts};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::time::Duration;

    // Built by hand: no release manifest can list this URL, so this proves the agent's https
    // rule follows the offer's bit rather than the URL.
    #[test]
    fn download_without_loopback_allowance_refuses_http() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let a = Available {
            version: "99.0.0".into(),
            pub_date: None,
            format: Format::AppImage,
            url: format!("http://{}/artifact", listener.local_addr().unwrap()),
            sha256: "0".repeat(64),
            size: 1,
            // Short limits, so a regression fails fast instead of waiting out 15 minutes.
            timeouts: Timeouts {
                connect: Duration::from_secs(2),
                manifest: Duration::from_secs(2),
                artifact: Duration::from_secs(2),
            },
            allow_loopback_http: false,
            notes_asset: None,
            signed: Signed::empty(),
        };
        let claim = crate::update::Claim::new(dir.path()).unwrap();
        let got = download(&a, &claim, |_, _| {});
        assert!(matches!(got, Err(DownloadError::Offline(_))), "{got:?}");
        assert!(
            matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
            "the request reached the server"
        );
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(
            left,
            [format!("placemat-update-{}.lock", claim.nonce())],
            "a file was left"
        );
    }

    // The refused hop's error names the URL; its credentials must not reach the printed text.
    #[test]
    fn download_error_keeps_url_credentials_out() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let a = Available {
            version: "99.0.0".into(),
            pub_date: None,
            format: Format::AppImage,
            url: format!(
                "http://user:hunter2@{}/artifact",
                listener.local_addr().unwrap()
            ),
            sha256: "0".repeat(64),
            size: 1,
            timeouts: Timeouts {
                connect: Duration::from_secs(2),
                manifest: Duration::from_secs(2),
                artifact: Duration::from_secs(2),
            },
            allow_loopback_http: false,
            notes_asset: None,
            signed: Signed::empty(),
        };
        let claim = crate::update::Claim::new(dir.path()).unwrap();
        let text = download(&a, &claim, |_, _| {}).unwrap_err().to_string();
        assert!(text.contains("127.0.0.1"), "{text}");
        assert!(
            !text.contains("user") && !text.contains("hunter2"),
            "{text}"
        );
    }

    // The staged file carries its claim's nonce, so the install can name its work after it, and
    // the offer's signed bytes, so it can be verified again later.
    #[test]
    fn download_records_the_claim_nonce_and_the_signed_bytes() {
        use sha2::{Digest as _, Sha256};
        use std::io::{Read as _, Write as _};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let body = b"new build!";
        let url = format!("http://{}/artifact", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = conn.read(&mut buf).unwrap();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            conn.write_all(head.as_bytes()).unwrap();
            conn.write_all(body).unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let a = Available {
            version: "99.0.0".into(),
            pub_date: None,
            format: Format::App,
            url,
            sha256: hex::encode(Sha256::digest(body)),
            size: body.len() as u64,
            timeouts: Timeouts {
                connect: Duration::from_secs(5),
                manifest: Duration::from_secs(5),
                artifact: Duration::from_secs(5),
            },
            allow_loopback_http: true,
            notes_asset: None,
            signed: Signed::empty(),
        };
        let claim = crate::update::Claim::new(dir.path()).unwrap();
        let staged = download(&a, &claim, |_, _| {}).unwrap();
        server.join().unwrap();
        assert_eq!(staged.nonce(), claim.nonce());
        assert!(Arc::ptr_eq(&staged.signed, &a.signed));
    }
}
