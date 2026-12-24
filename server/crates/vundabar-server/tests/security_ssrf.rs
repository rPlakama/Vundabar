//! W5-C1 SSRF / safe-HTTP regression tests.
//!
//! Layers covered here:
//! * **Client layer** (`vundabar_metadata::SafeHttpClient`, the single egress
//!   chokepoint used by identify/cover fetch, AO3 and translation): strict
//!   fetches never open a TCP connection to loopback/private/metadata targets;
//!   the operator allowlist (`allow_private_provider_endpoints`) permits only
//!   the exact configured `host:port` and redirects to any other loopback port
//!   fail closed with zero connections to the redirect target.
//! * **Route layer** (added once the Read/AO3/translation routes are mounted):
//!   identify/cover approval with a malicious candidate cover URL never
//!   contacts the local listener and never caches artwork; AO3 and translation
//!   endpoints configured on loopback are rejected in the strict default
//!   config and, with `allow_private_provider_endpoints: true`, only the
//!   configured authority is reachable (redirect to another loopback port
//!   fails closed).
//!
//! The client-layer tests are deterministic and offline: every listener is a
//! local `TcpListener` bound to an ephemeral port; `localhost` only needs the
//! system hosts file.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use security_support::common::TestApp;
use security_support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinHandle;
use vundabar_metadata::{HttpError, HttpPolicy, MAX_TEXT_BYTES, SafeHttpClient};

// ===========================================================================
// Local connection-recording server (proves "never contacted" — not just
// "request failed after connecting").
// ===========================================================================

/// A loopback HTTP server that records every TCP connection and request line.
struct Recorder {
    port: u16,
    connections: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<String>>>,
    handle: JoinHandle<()>,
}

impl Recorder {
    fn count(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    fn request_lines(&self) -> Vec<String> {
        self.requests.lock().expect("recorder requests").clone()
    }

    fn abort(&self) {
        self.handle.abort();
    }
}

fn ok_response(body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
    .into_bytes()
}

fn redirect_response(location: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .into_bytes()
}

/// Bind an ephemeral loopback listener and serve `responder` for every
/// connection while counting them.
async fn spawn_recorder(
    responder: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static,
) -> Recorder {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback recorder");
    let port = listener.local_addr().expect("recorder addr").port();
    let connections = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let conns = Arc::clone(&connections);
    let reqs = Arc::clone(&requests);
    let responder = Arc::new(responder);
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _peer)) = listener.accept().await else {
                break;
            };
            conns.fetch_add(1, Ordering::SeqCst);
            let responder = Arc::clone(&responder);
            let reqs = Arc::clone(&reqs);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let mut total = 0usize;
                let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
                loop {
                    if total >= buf.len() {
                        break;
                    }
                    match tokio::time::timeout_at(deadline, stream.read(&mut buf[total..])).await {
                        Ok(Ok(0)) | Err(_) => break,
                        Ok(Ok(n)) => {
                            total += n;
                            if buf[..total].windows(4).any(|window| window == b"\r\n\r\n") {
                                break;
                            }
                        }
                        Ok(Err(_)) => break,
                    }
                }
                let request = String::from_utf8_lossy(&buf[..total]).into_owned();
                let first_line = request.lines().next().unwrap_or("").to_owned();
                reqs.lock().expect("record request").push(first_line);
                let response = responder(&request);
                let _ = stream.write_all(&response).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    Recorder {
        port,
        connections,
        requests,
        handle,
    }
}

/// Give any (incorrect) in-flight connection a moment to arrive before
/// asserting a zero connection count.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(150)).await;
}

// ===========================================================================
// 1. Strict client — untrusted URLs never reach loopback/private/metadata
// ===========================================================================

#[tokio::test]
async fn strict_client_never_contacts_loopback_private_or_metadata_targets() {
    let secret = spawn_recorder(|_| ok_response("secret-loopback-payload")).await;
    let port = secret.port;
    let client = SafeHttpClient::strict("VundabarSecurityTest/1.0");

    // Direct loopback literal: rejected before any TCP connect.
    let err = client
        .get(&format!("http://127.0.0.1:{port}/secret"), &[])
        .await
        .expect_err("strict client must reject 127.0.0.1");
    assert!(err.is_ssrf(), "expected SSRF block, got {err:?}");

    // `localhost` alias resolves to loopback -> blocked by DNS/IP policy.
    let err = client
        .get(&format!("http://localhost:{port}/secret"), &[])
        .await
        .expect_err("strict client must reject localhost");
    assert!(
        matches!(err, HttpError::BlockedAddress { .. } | HttpError::Unresolvable(_)),
        "expected BlockedAddress/Unresolvable for localhost, got {err:?}"
    );

    // Private / link-local / metadata / unspecified / IPv6 loopback literals.
    for url in [
        "http://169.254.169.254/latest/meta-data/".to_owned(),
        "http://10.0.0.1/private".to_owned(),
        "http://172.16.5.4/private".to_owned(),
        "http://192.168.1.1/admin".to_owned(),
        "http://100.64.0.1/cgnat".to_owned(),
        "http://0.0.0.0:1/unspecified".to_owned(),
        format!("http://[::1]:{port}/secret"),
        "http://[fe80::1]/link-local".to_owned(),
        "http://[fc00::1]/ula".to_owned(),
    ] {
        let err = client
            .get(&url, &[])
            .await
            .expect_err("strict client must reject private target");
        assert!(
            err.is_ssrf(),
            "expected SSRF block for {url}, got {err:?}"
        );
    }

    // Non-HTTP(S) schemes are rejected outright (no file/ftp/gopher/data egress).
    for url in [
        "file:///etc/passwd",
        "ftp://127.0.0.1/secret",
        "gopher://127.0.0.1:70/_secret",
        "data:text/plain,secret",
    ] {
        let err = client
            .get(url, &[])
            .await
            .expect_err("strict client must reject non-http scheme");
        assert!(
            matches!(err, HttpError::BlockedScheme(_)),
            "expected BlockedScheme for {url}, got {err:?}"
        );
        assert!(err.is_ssrf());
    }

    settle().await;
    assert_eq!(
        secret.count(),
        0,
        "strict client opened a TCP connection to the loopback listener"
    );
    assert!(
        secret.request_lines().is_empty(),
        "loopback listener received requests: {:?}",
        secret.request_lines()
    );
    secret.abort();
}

// ===========================================================================
// 2. Operator allowlist — exact authority only, redirects fail closed
// ===========================================================================

#[tokio::test]
async fn operator_allowlist_allows_only_configured_authority_and_blocks_redirects() {
    // Target B: the "secret" loopback server that must never be contacted.
    let secret = spawn_recorder(|_| ok_response("secret-b-payload")).await;
    let secret_port = secret.port;

    // Server A: the explicitly configured operator endpoint. `/ok` succeeds;
    // `/redirect` redirects to B (a different loopback port, not allowlisted).
    let operator = spawn_recorder(move |request| {
        if request.starts_with("GET /redirect") {
            redirect_response(&format!("http://127.0.0.1:{secret_port}/secret"))
        } else {
            ok_response("operator-ok")
        }
    })
    .await;
    let operator_port = operator.port;

    // Only A's exact authority is allowlisted (mirrors `allow_private_provider_endpoints`).
    let policy = HttpPolicy::operator(
        "VundabarSecurityTest/1.0",
        vec![format!("127.0.0.1:{operator_port}")],
        MAX_TEXT_BYTES,
    );
    let client = SafeHttpClient::new(policy);

    // 1) The configured authority is reachable.
    let ok = client
        .get(&format!("http://127.0.0.1:{operator_port}/ok"), &[])
        .await
        .expect("configured operator authority must be reachable");
    assert_eq!(ok.status, 200);
    assert_eq!(ok.body, b"operator-ok");
    assert!(ok.final_url.contains(&format!("127.0.0.1:{operator_port}")));

    // 2) Any other loopback port is blocked before connecting.
    let err = client
        .get(&format!("http://127.0.0.1:{secret_port}/secret"), &[])
        .await
        .expect_err("non-allowlisted loopback port must be blocked");
    assert!(err.is_ssrf(), "expected SSRF block, got {err:?}");

    // 3) A different hostname for the same port is NOT the allowlisted authority.
    let err = client
        .get(&format!("http://localhost:{operator_port}/ok"), &[])
        .await
        .expect_err("localhost must not inherit the 127.0.0.1 allowlist entry");
    assert!(
        matches!(err, HttpError::BlockedAddress { .. } | HttpError::Unresolvable(_)),
        "expected BlockedAddress/Unresolvable for localhost, got {err:?}"
    );

    // 4) Redirect from the allowlisted authority to another loopback port must
    //    fail closed: the second hop is re-validated and rejected before connect.
    let err = client
        .get(&format!("http://127.0.0.1:{operator_port}/redirect"), &[])
        .await
        .expect_err("redirect to a non-allowlisted loopback port must fail closed");
    assert!(
        err.is_ssrf(),
        "expected SSRF block for redirect target, got {err:?}"
    );

    settle().await;
    assert_eq!(
        secret.count(),
        0,
        "redirect target (non-allowlisted loopback port) was contacted"
    );
    assert!(
        secret.request_lines().is_empty(),
        "redirect target received requests: {:?}",
        secret.request_lines()
    );
    // A only saw the explicit requests; the redirect was not retried elsewhere.
    let operator_requests = operator.request_lines();
    assert!(
        operator_requests.iter().any(|line| line.starts_with("GET /ok")),
        "operator endpoint should have seen /ok: {operator_requests:?}"
    );
    assert!(
        operator_requests
            .iter()
            .any(|line| line.starts_with("GET /redirect")),
        "operator endpoint should have seen /redirect: {operator_requests:?}"
    );
    operator.abort();
    secret.abort();
}

// ===========================================================================
// 3. Route-level regressions (Read identify/cover, AO3, translation)
// ===========================================================================
//
// Added below once the Read metadata queue, AO3 and translation handlers are
// mounted: each asserts the same "never contacted" invariant at the HTTP route
// layer (not just at the client), using the Recorder above:
//   * identify/cover approval with candidate cover URL
//     `http://127.0.0.1:<port>/secret` -> zero connections, no artwork_cache row;
//   * AO3 `base_url` on loopback with strict default config -> typed failure,
//     zero connections; with `allow_private_provider_endpoints` only the
//     configured authority is reachable and a redirect to a second loopback
//     port fails closed (zero connections to the second listener);
//   * translation `endpoint` on loopback follows the same rules.
