//! The update check: the updater's agent sends only a fixed header set, never decodes bodies,
//! and caps every body on the wire. Every call blocks.

use std::sync::Arc;
use std::time::Duration;

use rustls::crypto::CryptoProvider;
use ureq::tls::{RootCerts, TlsConfig};
use ureq::{Agent, Body, http::Response};

use super::config::without_userinfo;
use super::{Available, CheckError, Timeouts, UpdateConfig, evaluate, verify_manifest};

pub(super) const MANIFEST_CAP: u64 = 64 * 1024;
pub(super) const SIGNATURE_CAP: u64 = 4 * 1024;
const MAX_REDIRECTS: u32 = 5;

/// Fetches the manifest (at most 64 KiB) and the manifest URL plus `.sig` (at most 4 KiB),
/// verifies the signature, then evaluates. `Ok(None)` when no newer stable release exists.
/// A non-success manifest status is [`CheckError::Http`], a non-success signature status is
/// [`CheckError::ManifestSignature`], a body over its cap is [`CheckError::ManifestInvalid`],
/// a time limit is [`CheckError::Timeout`] and any other transport failure is
/// [`CheckError::Offline`].
pub fn check(cfg: &UpdateConfig) -> Result<Option<Available>, CheckError> {
    // Plain http is allowed only by the config bit, never by what the URL looks like.
    let https_only = !cfg.allow_loopback_http;
    let t = &cfg.timeouts;

    let response = get(&agent(t, t.manifest, https_only), &cfg.manifest_url)?;
    if !response.status().is_success() {
        return Err(CheckError::Http(response.status().as_u16()));
    }
    let manifest = read_capped(response, MANIFEST_CAP, "the manifest")?;

    // The signature sits beside the configured URL, wherever the manifest was redirected to.
    let sig_url = format!("{}.sig", cfg.manifest_url);
    let response = get(&agent(t, t.manifest, https_only), &sig_url)?;
    if !response.status().is_success() {
        return Err(CheckError::ManifestSignature(format!(
            "the signature answered HTTP {}",
            response.status().as_u16()
        )));
    }
    let signature = read_capped(response, SIGNATURE_CAP, "the signature")?;

    // The bytes verified are the bytes parsed; nothing is read from an unverified manifest.
    evaluate(verify_manifest(&manifest, &signature, &cfg.keys)?, cfg)
}

/// The updater's agent: a fixed header set, at most five redirects, platform roots, ring, and
/// `total` as the whole request's time limit. Without `https_only` the environment proxy is
/// dropped too, so loopback traffic never leaves the machine.
pub(crate) fn agent(timeouts: &Timeouts, total: Duration, https_only: bool) -> Agent {
    let mut config = Agent::config_builder()
        .http_status_as_error(false)
        .https_only(https_only)
        .max_redirects(MAX_REDIRECTS)
        .user_agent(concat!("placemat/", env!("CARGO_PKG_VERSION")))
        .accept("*/*")
        .accept_encoding("identity")
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .unversioned_rustls_crypto_provider(Arc::new(crypto()))
                .build(),
        )
        .timeout_connect(Some(timeouts.connect))
        .timeout_global(Some(total));
    if !https_only {
        config = config.proxy(None);
    }
    Agent::new_with_config(config.build())
}

/// The crypto library under the updater's TLS. Named, because ureq would otherwise bring in its
/// own choice, aws-lc-rs, which needs CMake to build.
#[expect(
    deprecated,
    reason = "ring has no post-quantum key exchange; what an update is trusted by is its signature"
)]
fn crypto() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn get(agent: &Agent, url: &str) -> Result<Response<Body>, CheckError> {
    agent.get(url).call().map_err(transport)
}

/// Maps a request or body error: a time limit is `Timeout`, anything else (a refused http
/// hop or too many redirects included) means the server could not be reached. A URL the
/// error quotes loses its credentials.
pub(crate) fn transport(e: ureq::Error) -> CheckError {
    if matches!(e, ureq::Error::Timeout(_)) {
        CheckError::Timeout
    } else {
        CheckError::Offline(without_userinfo(&e.to_string()))
    }
}

/// The whole body, refused as soon as it holds more than `cap` bytes.
fn read_capped(response: Response<Body>, cap: u64, what: &str) -> Result<Vec<u8>, CheckError> {
    response
        .into_body()
        .into_with_config()
        .limit(cap)
        .read_to_vec()
        .map_err(|e| {
            // `matches!`, not a binding arm: the workspace warns on wildcard enum arms.
            if matches!(e, ureq::Error::BodyExceedsLimit(_)) {
                CheckError::ManifestInvalid(format!("{what} is larger than {cap} bytes"))
            } else {
                transport(e)
            }
        })
}

#[cfg(test)]
mod tests {
    use super::{agent, check, crypto, transport};
    use crate::update::{CheckError, Timeouts, UpdateConfig};
    use std::io::Read as _;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::time::Duration;

    // Short limits, so a regression that lets the request through fails fast instead of hanging.
    fn short() -> Timeouts {
        let s = Duration::from_secs(2);
        Timeouts {
            connect: s,
            manifest: s,
            artifact: s,
        }
    }

    // A listener that is never accepted from: a refused request must leave its backlog empty.
    fn silent() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/latest.json", listener.local_addr().unwrap());
        (listener, url)
    }

    fn nothing_arrived(listener: &TcpListener) -> bool {
        matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
    }

    #[test]
    fn agent_https_only_refuses_http_hop() {
        let (listener, url) = silent();
        let t = short();
        let err = agent(&t, t.manifest, true).get(&url).call().unwrap_err();
        assert!(matches!(err, ureq::Error::RequireHttpsOnly(_)), "{err:?}");
        assert!(matches!(transport(err), CheckError::Offline(_)));
        assert!(nothing_arrived(&listener), "the request reached the server");
    }

    // A release config can never hold this URL; built by hand, it proves the agent's https rule
    // follows the config bit rather than the URL.
    #[test]
    fn check_without_loopback_allowance_refuses_http() {
        let (listener, url) = silent();
        let cfg = UpdateConfig {
            manifest_url: url,
            download_page: String::new(),
            keys: Vec::new(),
            current_version: "1.0.0".into(),
            target_id: "app-linux-x86_64".into(),
            timeouts: short(),
            allow_loopback_http: false,
        };
        let got = check(&cfg);
        assert!(matches!(got, Err(CheckError::Offline(_))), "{got:?}");
        assert!(nothing_arrived(&listener), "the request reached the server");
    }

    // The refused hop's error names the URL; its credentials must not reach the printed text.
    #[test]
    fn check_error_keeps_url_credentials_out() {
        let (_listener, url) = silent();
        let cfg = UpdateConfig {
            manifest_url: url.replace("http://", "http://user:hunter2@"),
            download_page: String::new(),
            keys: Vec::new(),
            current_version: "1.0.0".into(),
            target_id: "app-linux-x86_64".into(),
            timeouts: short(),
            allow_loopback_http: false,
        };
        let text = check(&cfg).unwrap_err().to_string();
        assert!(text.contains("127.0.0.1"), "{text}");
        assert!(
            !text.contains("user") && !text.contains("hunter2"),
            "{text}"
        );
    }

    // ureq's own choice of crypto library changes between releases, so the agent names one.
    #[test]
    fn agent_names_ring_as_its_crypto_library() {
        let t = short();
        let agent = agent(&t, t.manifest, true);
        let named = agent
            .config()
            .tls_config()
            .unversioned_rustls_crypto_provider();
        let named = named.as_ref().expect("the agent names its crypto library");
        assert_eq!(format!("{:?}", named.key_provider), "Ring");
    }

    // A server holding a certificate nobody vouches for. Run with SSL_CERT_FILE naming that
    // certificate, the same request is answered, so it is the trust check that refuses it.
    #[test]
    fn agent_refuses_an_untrusted_certificate() {
        let provider = Arc::new(crypto());
        let cert = include_bytes!("../../tests/fixtures/update/tls/untrusted-cert.der");
        let key = include_bytes!("../../tests/fixtures/update/tls/untrusted-key.der");
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.to_vec().into()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(key.to_vec()).into(),
            )
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/latest.json", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let connection = rustls::ServerConnection::new(Arc::new(config)).unwrap();
            let mut stream = rustls::StreamOwned::new(connection, socket);
            // Whatever arrives after the handshake would be the request.
            let mut request = [0u8; 1];
            matches!(stream.read(&mut request), Ok(1))
        });
        let t = Timeouts {
            connect: Duration::from_secs(5),
            manifest: Duration::from_secs(5),
            artifact: Duration::from_secs(5),
        };
        let err = agent(&t, t.manifest, true).get(&url).call().unwrap_err();
        let text = format!("{err:?}");
        assert!(text.contains("InvalidCertificate"), "{text}");
        assert!(matches!(transport(err), CheckError::Offline(_)));
        assert!(!server.join().unwrap(), "the request reached the server");
    }
}
