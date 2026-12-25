//! W5-C1 security & privacy regression suite — route-level SSRF (identify/cover).
//!
//! Identify/cover approval (`POST /read/works/{id}/identify/apply` →
//! `POST /admin/metadata/queue/{id}/approve`): a candidate `cover_url` on
//! loopback is fetched through the **strict** client — zero connections to the
//! loopback listener, no `artwork_cache` row, no cover endpoint, and the
//! activity log records the safe skip. This holds even when
//! `security.allow_private_provider_endpoints` is enabled (candidate covers are
//! never allowlisted).
//!
//! AO3 / translation endpoint-policy regressions live in
//! `security_ssrf_providers.rs`; client-layer tests in `security_ssrf.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use security_support::common::TestApp;
use security_support::*;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinHandle;

// ===========================================================================
// Connection-recording loopback server
// ===========================================================================

struct Recorder {
    port: u16,
    connections: Arc<AtomicUsize>,
    /// Full raw request text (request line + headers + body) per connection.
    requests: Arc<Mutex<Vec<String>>>,
    handle: JoinHandle<()>,
}

impl Recorder {
    fn count(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    fn full_requests(&self) -> Vec<String> {
        self.requests.lock().expect("recorder requests").clone()
    }

    fn abort(&self) {
        self.handle.abort();
    }
}

fn ok_response(content_type: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// Bind an ephemeral loopback listener that records every connection and request
/// and replies with `responder(full_request)`.
async fn spawn_recorder(responder: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static) -> Recorder {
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
                let mut buf = vec![0u8; 65_536];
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
                            // Stop once the headers and any Content-Length body are present.
                            let so_far = &buf[..total];
                            if let Some(header_end) =
                                so_far.windows(4).position(|window| window == b"\r\n\r\n")
                            {
                                let head = String::from_utf8_lossy(&so_far[..header_end]);
                                let content_length = head
                                    .lines()
                                    .find_map(|line| {
                                        let lower = line.to_ascii_lowercase();
                                        lower
                                            .strip_prefix("content-length:")
                                            .and_then(|value| value.trim().parse::<usize>().ok())
                                    })
                                    .unwrap_or(0);
                                if total >= header_end + 4 + content_length {
                                    break;
                                }
                            }
                        }
                        Ok(Err(_)) => break,
                    }
                }
                let request = String::from_utf8_lossy(&buf[..total]).into_owned();
                reqs.lock().expect("record request").push(request.clone());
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

async fn settle() {
    tokio::time::sleep(Duration::from_millis(180)).await;
}

// ===========================================================================
// YAML test apps (custom AO3 base_url / allow_private_provider_endpoints)
// ===========================================================================

/// Build a YAML config rooted in `root` with extra YAML appended.
fn yaml_config(root: &Path, extra: &str) -> String {
    format!(
        "storage:\n  data_dir: {r}/data\n  cache_dir: {r}/cache\n  transcode_dir: {r}/transcode\nserver:\n  bind_addr: 127.0.0.1:0\n{extra}",
        r = root.display()
    )
}

async fn app_from_yaml(yaml: &str) -> TestApp {
    TestApp::from_yaml(yaml)
        .await
        .unwrap_or_else(|| panic!("custom YAML config must be accepted:\n{yaml}"))
}

fn allow_private_block() -> &'static str {
    "security:\n  allow_private_provider_endpoints: true\n"
}

// ===========================================================================
// 1. Identify / cover approval — untrusted cover URLs are always strict
// ===========================================================================

#[tokio::test]
async fn identify_cover_approval_never_contacts_loopback_even_with_private_providers_enabled() {
    // Listener that must never be contacted by the candidate cover fetch.
    let cover_target = spawn_recorder(|_| ok_response("image/png", "SECRET_COVER_BYTES")).await;
    let cover_port = cover_target.port;
    let cover_url = format!("http://127.0.0.1:{cover_port}/secret-cover.png");

    // --- Default strict config. ---
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let read_lib = app
        .insert_library("Identify Read", "read", "novels", &read_novels_root())
        .await;
    let work = insert_read_work(&app, read_lib, "Identify Work").await;

    // Non-http(s) cover URLs are rejected at validation, no queue row, no leak.
    let bad_scheme = admin
        .post(
            &format!("/api/v1/read/works/{work}/identify/apply"),
            Some(json!({
                "provider": "openlibrary",
                "provider_id": "OL-SSRF-BAD",
                "title": "Bad Scheme",
                "cover_url": "file:///etc/passwd",
            })),
        )
        .await;
    assert_error_envelope(
        &bad_scheme,
        StatusCode::UNPROCESSABLE_ENTITY,
        "validation_failed",
        "identify apply with file:// cover URL",
    );
    assert!(
        !bad_scheme.text().contains("root:"),
        "cover URL validation error must not leak file content"
    );
    let queued_after_bad: i64 =
        sqlx::query_scalar("SELECT count(*) FROM metadata_review_queue WHERE work_id = ?1")
            .bind(work)
            .fetch_one(app.state.db.library())
            .await
            .expect("count queue rows");
    assert_eq!(
        queued_after_bad, 0,
        "invalid apply must not enqueue a review item"
    );

    // Queue a candidate whose cover URL targets the loopback listener.
    let apply = admin
        .post(
            &format!("/api/v1/read/works/{work}/identify/apply"),
            Some(json!({
                "provider": "openlibrary",
                "provider_id": "OL-SSRF-1",
                "title": "SSRF Identified Title",
                "overview": "Applied by the security suite",
                "year": 2021,
                "cover_url": cover_url,
                "tags": ["ssrf"],
            })),
        )
        .await;
    assert_eq!(
        apply.status,
        StatusCode::OK,
        "identify apply: {} {}",
        apply.status,
        apply.text()
    );
    let apply_json: Value = apply.json();
    assert_eq!(apply_json["applied"], false);
    assert_eq!(apply_json["queued_for_review"], true);

    // Queue is admin-only and shows the pending candidate (never fetches it).
    assert_error_envelope(
        &app.client().get("/api/v1/admin/metadata/queue").await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous metadata queue",
    );
    let queue: Value = admin.get("/api/v1/admin/metadata/queue").await.json();
    let item = queue["items"]
        .as_array()
        .expect("queue items")
        .iter()
        .find(|item| item["work_id"] == work)
        .unwrap_or_else(|| panic!("queued review item for work {work} missing: {queue}"));
    let queue_id = item["id"].as_i64().expect("queue item id");
    assert_eq!(item["status"], "pending");
    assert_eq!(item["candidate"]["cover_url"], cover_url);

    // Approve: metadata applies, cover fetch is blocked by the strict client.
    let approve = admin
        .post(
            &format!("/api/v1/admin/metadata/queue/{queue_id}/approve"),
            None,
        )
        .await;
    assert_eq!(
        approve.status,
        StatusCode::OK,
        "approve review item: {} {}",
        approve.status,
        approve.text()
    );
    let approved: Value = approve.json();
    assert_eq!(approved["applied"], true);
    assert_eq!(approved["queued_for_review"], false);
    assert_eq!(approved["work"]["title"], "SSRF Identified Title");
    assert_eq!(approved["work"]["year"], 2021);

    settle().await;
    assert_eq!(
        cover_target.count(),
        0,
        "strict cover fetch opened a TCP connection to the loopback listener"
    );
    assert!(
        cover_target.full_requests().is_empty(),
        "loopback cover listener received requests: {:?}",
        cover_target.full_requests().len()
    );
    let artwork_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND entry_id = ?1",
    )
    .bind(work)
    .fetch_one(app.state.db.media())
    .await
    .expect("count artwork_cache rows");
    assert_eq!(
        artwork_rows, 0,
        "blocked cover must never be cached as artwork"
    );
    let cover_endpoint = admin
        .get(&format!("/api/v1/read/artwork/work/{work}/cover"))
        .await;
    assert_error_envelope(
        &cover_endpoint,
        StatusCode::NOT_FOUND,
        "not_found",
        "cover endpoint after blocked cover fetch",
    );
    // Activity records the safe skip reason, never the untrusted URL's content.
    let activity = activity_text(&app).await;
    assert!(
        activity.contains("cover skipped") && activity.contains("blocked non-public cover URL"),
        "activity must record the SSRF-blocked cover skip:\n{activity}"
    );
    assert!(
        !activity.contains("SECRET_COVER_BYTES"),
        "activity must not contain listener content"
    );

    // --- Same attack with `allow_private_provider_endpoints: true`: cover URLs
    //     from candidates are never allowlisted, so the listener stays untouched. ---
    let root = tempfile::tempdir().expect("temp root");
    let yaml = yaml_config(root.path(), allow_private_block());
    let private_app = app_from_yaml(&yaml).await;
    let admin2 = private_app.setup_admin("admin", "password123").await;
    let read_lib2 = private_app
        .insert_library(
            "Identify Read Private",
            "read",
            "novels",
            &read_novels_root(),
        )
        .await;
    let work2 = insert_read_work(&private_app, read_lib2, "Identify Work Private").await;
    let apply2 = admin2
        .post(
            &format!("/api/v1/read/works/{work2}/identify/apply"),
            Some(json!({
                "provider": "openlibrary",
                "provider_id": "OL-SSRF-2",
                "title": "SSRF Private-Provider Config",
                "cover_url": format!("http://127.0.0.1:{cover_port}/secret-cover.png"),
            })),
        )
        .await;
    assert_eq!(
        apply2.status,
        StatusCode::OK,
        "apply with private providers on: {}",
        apply2.text()
    );
    let queue2: Value = admin2.get("/api/v1/admin/metadata/queue").await.json();
    let queue_id2 = queue2["items"]
        .as_array()
        .expect("queue items")
        .iter()
        .find(|item| item["work_id"] == work2)
        .and_then(|item| item["id"].as_i64())
        .expect("queue item id (private app)");
    let approve2 = admin2
        .post(
            &format!("/api/v1/admin/metadata/queue/{queue_id2}/approve"),
            None,
        )
        .await;
    assert_eq!(
        approve2.status,
        StatusCode::OK,
        "approve (private app): {}",
        approve2.text()
    );
    assert_eq!(
        approve2.json_value()["work"]["title"],
        "SSRF Private-Provider Config"
    );
    settle().await;
    assert_eq!(
        cover_target.count(),
        0,
        "candidate cover URL must use the strict client even when private provider endpoints are enabled"
    );
    let artwork_rows2: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND entry_id = ?1",
    )
    .bind(work2)
    .fetch_one(private_app.state.db.media())
    .await
    .expect("count artwork rows (private app)");
    assert_eq!(
        artwork_rows2, 0,
        "blocked cover must not be cached even with the private-provider flag"
    );

    // --- Cover preview proxy (`/api/v1/metadata/cover-proxy`) requires auth and
    //     uses the strict client even when `allow_private_provider_endpoints` is on. ---
    let proxy_loopback = format!(
        "/api/v1/metadata/cover-proxy?url=http%3A%2F%2F127.0.0.1%3A{cover_port}%2Fsecret-cover.png"
    );
    assert_error_envelope(
        &app.client().get(&proxy_loopback).await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous cover-proxy",
    );
    assert_error_envelope(
        &admin
            .get("/api/v1/metadata/cover-proxy?url=file%3A%2F%2F%2Fetc%2Fpasswd")
            .await,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "cover-proxy file scheme",
    );
    assert_error_envelope(
        &admin.get(&proxy_loopback).await,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "cover-proxy loopback (strict)",
    );
    assert_error_envelope(
        &admin2.get(&proxy_loopback).await,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "cover-proxy loopback (private-provider config)",
    );
    settle().await;
    assert_eq!(
        cover_target.count(),
        0,
        "cover-proxy must never connect to loopback"
    );

    cover_target.abort();
    app.shutdown().await;
    private_app.shutdown().await;
}
