//! W5-C1 security & privacy regression suite — route-level SSRF regressions.
//!
//! These tests exercise the real HTTP handlers with local connection-recording
//! loopback servers and assert the **"never contacted"** invariant (not merely
//! that a request failed):
//!
//! * Identify/cover approval (`POST /read/works/{id}/identify/apply` →
//!   `POST /admin/metadata/queue/{id}/approve`): a candidate `cover_url` on
//!   loopback is fetched through the **strict** client — zero connections, no
//!   `artwork_cache` row, no cover endpoint, activity records the skip. This
//!   holds even when `security.allow_private_provider_endpoints` is enabled
//!   (covers are never allowlisted).
//! * AO3: with the strict default config a loopback `ao3.base_url` is never
//!   contacted (search falls back to cached results; work fetch → 502). With
//!   `allow_private_provider_endpoints: true` only the configured authority is
//!   reachable (mock search/work succeed; the stored AO3 cookie is decrypted
//!   and sent), and a redirect from that authority to another loopback port
//!   fails closed with zero connections to the redirect target.
//! * Translation: same policy — strict default never contacts a loopback
//!   endpoint (job fails with a safe error); with the flag enabled the
//!   configured endpoint is called (Bearer API key sent) and a redirect to
//!   another loopback port fails closed with zero connections to the target.
//!
//! Client-layer tests without routes are in `security_ssrf.rs`; secret-at-rest
//! checks for AO3/translation are in `security_read_secrets.rs`.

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
use security_support::common::{TestApp, TestClient};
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

fn redirect_response(location: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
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

fn ao3_block(port: u16) -> String {
    format!("ao3:\n  base_url: http://127.0.0.1:{port}\n  rate_limit_rpm: 120\n")
}

fn openai_chat_response(request: &str) -> Vec<u8> {
    // Echo a deterministic "[fr] <user text>" translation of the last chat message.
    let body = request
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .unwrap_or("");
    let user_text = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            value["messages"]
                .as_array()
                .and_then(|messages| messages.last())
                .and_then(|message| message["content"].as_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "text".to_owned());
    let content = format!("[fr] {user_text}");
    let payload = json!({"choices": [{"message": {"role": "assistant", "content": content}}]});
    ok_response("application/json", &payload.to_string())
}

/// Wait for a translation job to reach a terminal status.
async fn wait_for_job(client: &TestClient, job_id: &str) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let response = client
            .get(&format!("/api/v1/read/translations/jobs/{job_id}"))
            .await;
        assert_eq!(response.status, StatusCode::OK, "job poll: {} {}", response.status, response.text());
        let job: Value = response.json();
        let status = job["status"].as_str().unwrap_or_default();
        if matches!(status, "completed" | "failed" | "cancelled") {
            return job;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "translation job {job_id} did not finish in time (status {status})"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

/// Insert a read work with one cached chapter so a translation job can run.
async fn seed_translatable_work(app: &TestApp) -> i64 {
    let lib = app
        .insert_library("SSRF Read", "read", "novels", &read_novels_root())
        .await;
    let work = insert_read_work(app, lib, "SSRF Translatable Work").await;
    let now = vundabar_server::db::now_ms();
    sqlx::query(
        "INSERT INTO read_chapters (work_id, chapter_idx, title, word_count) VALUES (?1, 0, 'Chapter One', 9)",
    )
    .bind(work)
    .execute(app.state.db.library())
    .await
    .expect("insert read_chapters row");
    sqlx::query(
        "INSERT INTO chapter_cache (work_id, chapter_idx, title, content_html, content_hash, word_count, created_at, updated_at)
         VALUES (?1, 0, 'Chapter One', '<p>Hello from the fixture chapter.</p>', 'hash-ssrf', 6, ?2, ?2)",
    )
    .bind(work)
    .bind(now)
    .execute(app.state.db.media())
    .await
    .expect("insert chapter_cache row");
    work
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
    let queued_after_bad: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM metadata_review_queue WHERE work_id = ?1",
    )
    .bind(work)
    .fetch_one(app.state.db.library())
    .await
    .expect("count queue rows");
    assert_eq!(queued_after_bad, 0, "invalid apply must not enqueue a review item");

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
        .post(&format!("/api/v1/admin/metadata/queue/{queue_id}/approve"), None)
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
    assert_eq!(artwork_rows, 0, "blocked cover must never be cached as artwork");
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
        .insert_library("Identify Read Private", "read", "novels", &read_novels_root())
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
    assert_eq!(apply2.status, StatusCode::OK, "apply with private providers on: {}", apply2.text());
    let queue2: Value = admin2.get("/api/v1/admin/metadata/queue").await.json();
    let queue_id2 = queue2["items"]
        .as_array()
        .expect("queue items")
        .iter()
        .find(|item| item["work_id"] == work2)
        .and_then(|item| item["id"].as_i64())
        .expect("queue item id (private app)");
    let approve2 = admin2
        .post(&format!("/api/v1/admin/metadata/queue/{queue_id2}/approve"), None)
        .await;
    assert_eq!(approve2.status, StatusCode::OK, "approve (private app): {}", approve2.text());
    assert_eq!(approve2.json_value()["work"]["title"], "SSRF Private-Provider Config");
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
    assert_eq!(artwork_rows2, 0, "blocked cover must not be cached even with the private-provider flag");

    cover_target.abort();
    app.shutdown().await;
    private_app.shutdown().await;
}

// ===========================================================================
// 2. AO3 base_url policy + redirect fail-closed + decrypted cookie use
// ===========================================================================

const AO3_SEARCH_HTML: &str = r#"<html><body>
  <ol class="work index group">
    <li id="work_100" class="work-100 work blurb group" role="article">
      <div class="header module">
        <h4 class="heading"><a href="/works/100">The Long Way Home</a></h4>
        <a rel="author" href="/users/alice">alice</a>
      </div>
      <blockquote class="userstuff summary"><p>A quiet story about coming back.</p></blockquote>
      <dl class="stats">
        <dt class="words">Words:</dt><dd class="words">12,345</dd>
        <dt class="chapters">Chapters:</dt><dd class="chapters">3/10</dd>
      </dl>
    </li>
  </ol>
</body></html>"#;

const AO3_WORK_HTML: &str = r#"<html><body>
  <h2 class="title heading">The Long Way Home</h2>
  <h3 class="byline heading"><a rel="author" href="/users/alice">alice</a></h3>
  <div id="workskin"><div class="userstuff"><p>Only one chapter here.</p></div></div>
</body></html>"#;

fn ao3_responder(request: &str) -> Vec<u8> {
    let line = request.lines().next().unwrap_or("");
    if line.starts_with("GET /works/search") {
        ok_response("text/html; charset=utf-8", AO3_SEARCH_HTML)
    } else if line.starts_with("GET /works/555") {
        ok_response("text/html; charset=utf-8", AO3_WORK_HTML)
    } else {
        ok_response("text/plain", "not found")
    }
}

#[tokio::test]
async fn ao3_loopback_base_url_requires_private_provider_flag_and_redirects_fail_closed() {
    const AO3_COOKIE_SECRET: &str = "ao3-cookie-SENTINEL-3a7f1c9d";
    let ao3 = spawn_recorder(ao3_responder).await;
    let ao3_port = ao3.port;
    // Redirect target: a second loopback port that must never be contacted.
    let redirect_target = spawn_recorder(|_| ok_response("text/html", "SECRET_REDIRECT_TARGET")).await;
    let redirect_target_port = redirect_target.port;

    // ---- (a) Strict default config: loopback base_url is never contacted. ----
    let root_strict = tempfile::tempdir().expect("strict root");
    let strict_app = app_from_yaml(&yaml_config(root_strict.path(), &ao3_block(ao3_port))).await;
    let strict_admin = strict_app.setup_admin("admin", "password123").await;
    let strict_search = strict_admin.get("/api/v1/read/ao3/search?q=test").await;
    // The handler falls back to cached works instead of failing; the key point is
    // that the loopback authority was never contacted.
    assert_eq!(
        strict_search.status,
        StatusCode::OK,
        "strict AO3 search: {} {}",
        strict_search.status,
        strict_search.text()
    );
    let strict_search_json: Value = strict_search.json();
    assert_eq!(
        strict_search_json["source"], "cache",
        "strict default must not reach the loopback AO3 base_url: {strict_search_json}"
    );
    assert!(
        strict_search_json["warning"]
            .as_str()
            .is_some_and(|warning| warning.contains("unreachable")),
        "strict fallback must explain AO3 is unreachable: {strict_search_json}"
    );
    let strict_work = strict_admin.get("/api/v1/read/ao3/works/555").await;
    assert_error_envelope(
        &strict_work,
        StatusCode::BAD_GATEWAY,
        "upstream_error",
        "strict AO3 work fetch to loopback base_url",
    );
    assert!(
        !strict_work.text().contains("127.0.0.1") && !strict_work.text().contains("localhost"),
        "upstream error must not leak endpoint internals: {}",
        strict_work.text()
    );
    settle().await;
    assert_eq!(
        ao3.count(),
        0,
        "strict default config contacted the loopback AO3 base_url"
    );
    assert!(ao3.full_requests().is_empty());

    // ---- (b) Flag enabled: configured authority works; cookie is decrypted
    //          and sent; response/activity never expose it. ----
    let root_private = tempfile::tempdir().expect("private root");
    let private_yaml = yaml_config(
        root_private.path(),
        &format!("{}{}", allow_private_block(), ao3_block(ao3_port)),
    );
    let private_app = app_from_yaml(&private_yaml).await;
    let private_admin = private_app.setup_admin("admin", "password123").await;
    let search = private_admin.get("/api/v1/read/ao3/search?q=test").await;
    assert_eq!(
        search.status,
        StatusCode::OK,
        "private-flag AO3 search: {} {}",
        search.status,
        search.text()
    );
    assert_api_json_headers(&search, "private-flag AO3 search");
    let search_json: Value = search.json();
    assert_eq!(search_json["source"], "remote", "configured AO3 mock must be reachable: {search_json}");
    let results = search_json["results"].as_array().expect("search results");
    assert_eq!(results.len(), 1, "mock search page has one work: {search_json}");
    assert_eq!(results[0]["ao3_id"], "100");
    assert_eq!(results[0]["title"], "The Long Way Home");
    assert!(ao3.count() >= 1, "configured AO3 authority must be contacted");
    assert!(
        ao3.full_requests()
            .iter()
            .any(|request| request.starts_with("GET /works/search")),
        "AO3 mock must receive the search request: {:?}",
        ao3.full_requests()
    );
    let work = private_admin.get("/api/v1/read/ao3/works/555").await;
    assert_eq!(work.status, StatusCode::OK, "private-flag AO3 work: {} {}", work.status, work.text());
    let work_json: Value = work.json();
    assert_eq!(work_json["work"]["title"], "The Long Way Home");

    // Stored cookie (AES-GCM at rest) is decrypted for the outgoing request.
    let handoff = private_admin
        .post(
            "/api/v1/read/ao3/session/handoff",
            Some(json!({"cookies": [{"name": "_otwarchive_session", "value": AO3_COOKIE_SECRET}]})),
        )
        .await;
    assert_eq!(handoff.status, StatusCode::OK, "AO3 handoff on private app: {}", handoff.text());
    let before_cookie_search = ao3.full_requests().len();
    let search_with_cookie = private_admin.get("/api/v1/read/ao3/search?q=cookie-check").await;
    assert_eq!(
        search_with_cookie.status,
        StatusCode::OK,
        "AO3 search with stored cookie: {} {}",
        search_with_cookie.status,
        search_with_cookie.text()
    );
    assert!(
        !search_with_cookie.text().contains(AO3_COOKIE_SECRET),
        "AO3 search response must never echo the stored cookie"
    );
    let new_requests: Vec<String> = ao3.full_requests().into_iter().skip(before_cookie_search).collect();
    assert!(
        new_requests.iter().any(|request| {
            let lower = request.to_ascii_lowercase();
            lower.contains("cookie:") && lower.contains(&format!("_otwarchive_session={AO3_COOKIE_SECRET}").to_ascii_lowercase())
        }),
        "decrypted AO3 cookie must be sent to the configured authority; got requests: {}",
        new_requests.len()
    );
    assert!(
        !activity_text(&private_app).await.contains(AO3_COOKIE_SECRET),
        "activity log must never contain the AO3 cookie value"
    );
    // The redirect target was not touched by any of the above.
    assert_eq!(redirect_target.count(), 0);

    // ---- (c) Redirect from the configured authority to another loopback port
    //          fails closed: zero connections to the redirect target. ----
    let redirector = {
        let target = redirect_target_port;
        spawn_recorder(move |_| {
            redirect_response(&format!("http://127.0.0.1:{target}/secret-search"))
        })
        .await
    };
    let root_redirect = tempfile::tempdir().expect("redirect root");
    let redirect_yaml = yaml_config(
        root_redirect.path(),
        &format!("{}{}", allow_private_block(), ao3_block(redirector.port)),
    );
    let redirect_app = app_from_yaml(&redirect_yaml).await;
    let redirect_admin = redirect_app.setup_admin("admin", "password123").await;
    let redirect_search = redirect_admin.get("/api/v1/read/ao3/search?q=test").await;
    assert_eq!(
        redirect_search.status,
        StatusCode::OK,
        "redirected AO3 search falls back to cache: {} {}",
        redirect_search.status,
        redirect_search.text()
    );
    let redirect_json: Value = redirect_search.json();
    assert_eq!(
        redirect_json["source"], "cache",
        "redirect to a non-allowlisted loopback port must fail closed: {redirect_json}"
    );
    let redirect_work = redirect_admin.get("/api/v1/read/ao3/works/555").await;
    assert_error_envelope(
        &redirect_work,
        StatusCode::BAD_GATEWAY,
        "upstream_error",
        "redirected AO3 work fetch",
    );
    settle().await;
    assert!(
        redirector.count() >= 1,
        "the allowlisted authority should have received the initial request"
    );
    assert_eq!(
        redirect_target.count(),
        0,
        "redirected AO3 request contacted the non-allowlisted loopback target"
    );
    assert!(redirect_target.full_requests().is_empty());
    assert!(
        !redirect_search.text().contains("SECRET_REDIRECT_TARGET"),
        "redirect target content must never appear in the response"
    );

    ao3.abort();
    redirect_target.abort();
    redirector.abort();
    strict_app.shutdown().await;
    private_app.shutdown().await;
    redirect_app.shutdown().await;
}

// ===========================================================================
// 3. Translation endpoint policy + redirect fail-closed
// ===========================================================================

#[tokio::test]
async fn translation_loopback_endpoint_requires_private_provider_flag_and_redirects_fail_closed() {
    const API_KEY: &str = "sk-ssrf-translation-SENTINEL-5b1e9d";

    // ---- (a) Strict default: loopback endpoint is never contacted; job fails
    //          with a safe error. ----
    let strict_provider = spawn_recorder(openai_chat_response).await;
    let strict_app = TestApp::new().await;
    let strict_admin = strict_app.setup_admin("admin", "password123").await;
    let strict_work = seed_translatable_work(&strict_app).await;
    let prefs = strict_admin
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({
                "provider": "openai",
                "target_language": "fr",
                "endpoint": format!("http://127.0.0.1:{}/v1", strict_provider.port),
                "api_key": API_KEY,
            })),
        )
        .await;
    assert_eq!(prefs.status, StatusCode::OK, "strict prefs: {} {}", prefs.status, prefs.text());
    let job_resp = strict_admin
        .post(
            "/api/v1/read/translations/jobs",
            Some(json!({"work_id": strict_work, "chapter_idx": 0, "target_language": "fr", "provider": "openai"})),
        )
        .await;
    assert_eq!(job_resp.status, StatusCode::OK, "strict job create: {} {}", job_resp.status, job_resp.text());
    let job_id = job_resp.json_value()["id"].as_str().expect("job id").to_owned();
    let job = wait_for_job(&strict_admin, &job_id).await;
    assert_eq!(job["status"], "failed", "loopback endpoint must fail under strict default: {job}");
    let error = job["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("not allowed by server policy"),
        "job error must state the endpoint policy block: {error}"
    );
    assert!(!error.contains(API_KEY), "job error must not contain the API key");
    settle().await;
    assert_eq!(
        strict_provider.count(),
        0,
        "strict default translation job contacted the loopback provider"
    );
    assert!(strict_provider.full_requests().is_empty());

    // ---- (b) Flag enabled: configured endpoint receives the Bearer API key and
    //          the translation is cached; secret never leaks. ----
    let provider = spawn_recorder(openai_chat_response).await;
    let root_private = tempfile::tempdir().expect("private translation root");
    let yaml = yaml_config(root_private.path(), allow_private_block());
    let private_app = app_from_yaml(&yaml).await;
    let private_admin = private_app.setup_admin("admin", "password123").await;
    let work = seed_translatable_work(&private_app).await;
    let prefs = private_admin
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({
                "provider": "openai",
                "target_language": "fr",
                "endpoint": format!("http://127.0.0.1:{}/v1", provider.port),
                "api_key": API_KEY,
            })),
        )
        .await;
    assert_eq!(prefs.status, StatusCode::OK, "private prefs: {} {}", prefs.status, prefs.text());
    let job_resp = private_admin
        .post(
            "/api/v1/read/translations/jobs",
            Some(json!({"work_id": work, "chapter_idx": 0, "target_language": "fr", "provider": "openai"})),
        )
        .await;
    assert_eq!(job_resp.status, StatusCode::OK, "private job create: {} {}", job_resp.status, job_resp.text());
    let job_id = job_resp.json_value()["id"].as_str().expect("job id").to_owned();
    let job = wait_for_job(&private_admin, &job_id).await;
    assert_eq!(job["status"], "completed", "configured translation endpoint must succeed: {job}");
    assert_eq!(job["progress"], 1);
    assert!(
        provider.count() >= 1,
        "configured translation endpoint must be contacted"
    );
    let provider_requests = provider.full_requests();
    assert!(
        provider_requests
            .iter()
            .any(|request| request.starts_with("POST /v1/chat/completions")),
        "mock provider must receive POST /v1/chat/completions: {}",
        provider_requests.len()
    );
    assert!(
        provider_requests.iter().any(|request| {
            let lower = request.to_ascii_lowercase();
            lower.contains("authorization: bearer ") && lower.contains(&API_KEY.to_ascii_lowercase())
        }),
        "translation request must carry the decrypted API key as a Bearer header"
    );
    // The translated chapter is served from cache; the key never appears anywhere.
    let chapter = private_admin
        .get(&format!("/api/v1/read/works/{work}/chapters/0?lang=fr"))
        .await;
    assert_eq!(chapter.status, StatusCode::OK, "translated chapter: {} {}", chapter.status, chapter.text());
    let chapter_json: Value = chapter.json();
    assert_eq!(chapter_json["translated"], true, "translated cache must be served: {chapter_json}");
    assert_eq!(chapter_json["translated_lang"], "fr");
    let html = chapter_json["html"].as_str().unwrap_or_default();
    assert!(
        html.contains("[fr]"),
        "translated chapter must contain the provider output: {html}"
    );
    assert!(!chapter.text().contains(API_KEY), "chapter response must never contain the API key");
    let jobs = private_admin.get("/api/v1/read/translations/jobs").await;
    assert!(!jobs.text().contains(API_KEY), "jobs listing must never contain the API key");
    let audit = private_admin.get("/api/v1/read/translations/audit").await;
    assert_eq!(audit.status, StatusCode::OK);
    assert!(!audit.text().contains(API_KEY), "audit trail must never contain the API key");
    assert!(
        !activity_text(&private_app).await.contains(API_KEY),
        "activity log must never contain the translation API key"
    );

    // ---- (c) Redirect from the configured endpoint to another loopback port
    //          fails closed: zero connections to the target; safe job error. ----
    let redirect_target = spawn_recorder(|_| ok_response("application/json", "{\"choices\":[{\"message\":{\"content\":\"SECRET_REDIRECT_TRANSLATION\"}}]}")).await;
    let redirect_target_port = redirect_target.port;
    let redirector = {
        let target = redirect_target_port;
        spawn_recorder(move |_| redirect_response(&format!("http://127.0.0.1:{target}/v1/chat/completions")))
            .await
    };
    let root_redirect = tempfile::tempdir().expect("redirect translation root");
    let yaml = yaml_config(root_redirect.path(), allow_private_block());
    let redirect_app = app_from_yaml(&yaml).await;
    let redirect_admin = redirect_app.setup_admin("admin", "password123").await;
    let redirect_work = seed_translatable_work(&redirect_app).await;
    let prefs = redirect_admin
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({
                "provider": "openai",
                "target_language": "de",
                "endpoint": format!("http://127.0.0.1:{}/v1", redirector.port),
                "api_key": API_KEY,
            })),
        )
        .await;
    assert_eq!(prefs.status, StatusCode::OK, "redirect prefs: {}", prefs.text());
    let job_resp = redirect_admin
        .post(
            "/api/v1/read/translations/jobs",
            Some(json!({"work_id": redirect_work, "chapter_idx": 0, "target_language": "de", "provider": "openai"})),
        )
        .await;
    assert_eq!(job_resp.status, StatusCode::OK, "redirect job create: {}", job_resp.text());
    let job_id = job_resp.json_value()["id"].as_str().expect("job id").to_owned();
    let job = wait_for_job(&redirect_admin, &job_id).await;
    assert_eq!(job["status"], "failed", "redirected translation must fail closed: {job}");
    let error = job["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("not allowed by server policy"),
        "redirected translation must report the endpoint policy block: {error}"
    );
    assert!(!error.contains(API_KEY), "job error must not contain the API key");
    assert!(
        !error.contains("127.0.0.1"),
        "job error must not leak endpoint addresses: {error}"
    );
    settle().await;
    assert!(
        redirector.count() >= 1,
        "configured provider authority should have received the initial request"
    );
    assert_eq!(
        redirect_target.count(),
        0,
        "redirected translation request contacted the non-allowlisted loopback target"
    );
    assert!(redirect_target.full_requests().is_empty());
    let chapter = redirect_admin
        .get(&format!("/api/v1/read/works/{redirect_work}/chapters/0?lang=de"))
        .await;
    assert_eq!(chapter.status, StatusCode::OK);
    let chapter_json: Value = chapter.json();
    assert_eq!(chapter_json["translated"], false, "no translation may be cached from a blocked redirect: {chapter_json}");
    assert!(!chapter.text().contains("SECRET_REDIRECT_TRANSLATION"));
    assert!(!activity_text(&redirect_app).await.contains(API_KEY));

    strict_provider.abort();
    provider.abort();
    redirector.abort();
    redirect_target.abort();
    strict_app.shutdown().await;
    private_app.shutdown().await;
    redirect_app.shutdown().await;
}
