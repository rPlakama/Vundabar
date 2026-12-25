//! Shared helpers for the W5-C1 security & privacy regression suite.
//!
//! Included by the `security_*.rs` test files via
//! `#[path = "security_support.rs"] mod security_support;` and also
//! auto-discovered by Cargo as an (empty) integration test target. It
//! re-exports the lead-owned [`common`] harness so every security test file
//! uses the exact production `build_state` + `build_app` path.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "security test helpers use unwrap/expect for readable assertions"
)]

#[path = "common/mod.rs"]
pub mod common;

use std::path::PathBuf;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use bytes::Bytes;
use common::{TestApp, TestClient, TestResponse};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::Row;
use tower::ServiceExt;

/// Exact strict CSP required by W0-S4 / AGENTS.md §1.5.
pub const CSP: &str = vundabar_server::http::headers::CONTENT_SECURITY_POLICY;

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// Absolute path to the committed `tests/fixtures` root.
#[must_use]
pub fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../tests/fixtures")
}

/// `tests/fixtures/watch-library` (one film + one two-season series).
#[must_use]
pub fn watch_library_root() -> String {
    fixtures_root()
        .join("watch-library")
        .to_string_lossy()
        .into_owned()
}

/// `tests/fixtures/read-library/manga` (CBZ volumes + sibling cover).
#[must_use]
pub fn read_manga_root() -> String {
    fixtures_root()
        .join("read-library/manga")
        .to_string_lossy()
        .into_owned()
}

/// `tests/fixtures/read-library/novels` (EPUB/FB2/HTML/TXT/DOCX/RTF/PDF).
#[must_use]
pub fn read_novels_root() -> String {
    fixtures_root()
        .join("read-library/novels")
        .to_string_lossy()
        .into_owned()
}

/// Recursively copy `src` to `dst` (small fixture trees only).
pub fn copy_tree(src: &std::path::Path, dst: &std::path::Path) {
    let meta = std::fs::symlink_metadata(src)
        .unwrap_or_else(|err| panic!("stat {}: {err}", src.display()));
    if meta.is_dir() {
        std::fs::create_dir_all(dst).unwrap_or_else(|err| panic!("mkdir {}: {err}", dst.display()));
        for entry in
            std::fs::read_dir(src).unwrap_or_else(|err| panic!("readdir {}: {err}", src.display()))
        {
            let entry = entry.unwrap_or_else(|err| panic!("dir entry {}: {err}", src.display()));
            copy_tree(&entry.path(), &dst.join(entry.file_name()));
        }
    } else {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)
                .unwrap_or_else(|err| panic!("mkdir {}: {err}", parent.display()));
        }
        std::fs::copy(src, dst)
            .unwrap_or_else(|err| panic!("copy {} -> {}: {err}", src.display(), dst.display()));
    }
}

// ---------------------------------------------------------------------------
// Header / envelope assertions
// ---------------------------------------------------------------------------

/// Assert the shared strict security headers (W0-S4) on any response class.
pub fn assert_security_headers(resp: &TestResponse, label: &str) {
    let csp = resp.header("content-security-policy").unwrap_or_else(|| {
        panic!(
            "{label}: missing Content-Security-Policy (status {})",
            resp.status
        )
    });
    assert_eq!(csp, CSP, "{label}: CSP must match the exact strict policy");
    for directive in [
        "default-src 'self'",
        "frame-ancestors 'none'",
        "script-src 'self' 'wasm-unsafe-eval'",
        "worker-src 'self'",
        "style-src 'self'",
        "img-src 'self' data:",
        "media-src 'self' blob:",
        "connect-src 'self'",
        "object-src 'none'",
    ] {
        assert!(
            csp.contains(directive),
            "{label}: CSP missing `{directive}`: {csp}"
        );
    }
    assert!(
        !csp.contains("unsafe-inline"),
        "{label}: CSP must never allow unsafe-inline: {csp}"
    );
    assert!(
        !csp.contains("'unsafe-eval'"),
        "{label}: CSP must never allow unsafe-eval: {csp}"
    );
    assert!(
        !csp.contains('*'),
        "{label}: CSP must not contain wildcard sources: {csp}"
    );
    // `blob:` is allowed ONLY for media playback (MSE fallback for browsers
    // without native HLS); script/style/connect/object/frame stay strict.
    let directives: Vec<&str> = csp.split(';').map(str::trim).collect();
    assert!(
        directives.contains(&"media-src 'self' blob:"),
        "{label}: CSP must allow `blob:` for media playback only (media-src 'self' blob:): {csp}"
    );
    for directive in &directives {
        let name = directive.split_whitespace().next().unwrap_or("");
        if name != "media-src" {
            assert!(
                !directive.contains("blob:"),
                "{label}: `blob:` is only allowed in media-src, found in `{directive}`"
            );
        }
    }
    assert_eq!(
        resp.header("x-content-type-options").as_deref(),
        Some("nosniff"),
        "{label}: X-Content-Type-Options must be nosniff"
    );
    assert_eq!(
        resp.header("x-frame-options").as_deref(),
        Some("DENY"),
        "{label}: X-Frame-Options must be DENY"
    );
    assert_eq!(
        resp.header("referrer-policy").as_deref(),
        Some("same-origin"),
        "{label}: Referrer-Policy must be same-origin"
    );
}

/// Assert security headers + `no-store` + JSON content type (API JSON class).
pub fn assert_api_json_headers(resp: &TestResponse, label: &str) {
    assert_security_headers(resp, label);
    assert_eq!(
        resp.header("cache-control").as_deref(),
        Some("no-store"),
        "{label}: API JSON responses must be Cache-Control: no-store"
    );
    let content_type = resp.header("content-type").unwrap_or_default();
    assert!(
        content_type.starts_with("application/json"),
        "{label}: expected application/json, got `{content_type}`"
    );
}

/// Assert a typed `{ "error": { code, message, details? } }` envelope.
/// Every API error response — including artwork/pages/resources/subtitles/fonts/
/// trickplay/stream paths — must be `Cache-Control: no-store` (headers.rs marks
/// all client/server errors uncacheable even on streaming routes).
/// Returns the parsed JSON value for follow-up assertions.
pub fn assert_error_envelope(
    resp: &TestResponse,
    expected_status: StatusCode,
    expected_code: &str,
    label: &str,
) -> Value {
    assert_eq!(
        resp.status,
        expected_status,
        "{label}: expected {expected_status}, got {} (body: {})",
        resp.status,
        resp.text()
    );
    assert_api_json_headers(resp, label);
    let value: Value = resp.json();
    let code = value.pointer("/error/code").and_then(Value::as_str);
    assert_eq!(
        code,
        Some(expected_code),
        "{label}: expected error code `{expected_code}`, body: {}",
        resp.text()
    );
    let message = value.pointer("/error/message").and_then(Value::as_str);
    assert!(
        message.is_some_and(|m| !m.is_empty()),
        "{label}: error envelope must carry a non-empty message"
    );
    value
}

/// Assert a response is never an HTML document (JSON envelope / media only).
pub fn assert_not_html(resp: &TestResponse, label: &str) {
    let content_type = resp.header("content-type").unwrap_or_default();
    assert!(
        !content_type.to_ascii_lowercase().starts_with("text/html"),
        "{label}: response must not be HTML, got content-type `{content_type}`"
    );
    let text = resp.text();
    let head: String = text.trim_start().chars().take(64).collect();
    let lower = head.to_ascii_lowercase();
    assert!(
        !lower.starts_with("<!doctype") && !lower.starts_with("<html"),
        "{label}: response body looks like an HTML document"
    );
}

// ---------------------------------------------------------------------------
// Low-level request helpers (TestClient cannot set arbitrary headers)
// ---------------------------------------------------------------------------

/// Send an arbitrary request without the `TestClient` header conveniences.
/// `body` is sent verbatim; the caller supplies `content-type` when needed.
pub async fn raw_request(
    app: &TestApp,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> TestResponse {
    let method = Method::from_bytes(method.as_bytes()).expect("valid HTTP method");
    let mut builder = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_owned())))
        .unwrap_or_else(|err| panic!("build raw request {path}: {err}"));
    let response = app
        .app
        .clone()
        .oneshot(request)
        .await
        .unwrap_or_else(|err| panic!("raw oneshot {path}: {err}"));
    let status = response.status();
    let response_headers = response.headers().clone();
    let body: Bytes = response
        .into_body()
        .collect()
        .await
        .unwrap_or_else(|err| panic!("collect raw body {path}: {err}"))
        .to_bytes();
    TestResponse {
        status,
        headers: response_headers,
        body,
    }
}

/// Send a request with an explicit JSON body and `content-type: application/json`.
pub async fn raw_json(
    app: &TestApp,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &Value,
) -> TestResponse {
    let mut all: Vec<(&str, &str)> = vec![("content-type", "application/json")];
    all.extend_from_slice(headers);
    let text = body.to_string();
    raw_request(app, method, path, &all, Some(&text)).await
}

// ---------------------------------------------------------------------------
// Auth / API-key / collection helpers
// ---------------------------------------------------------------------------

/// Create a scoped API key through the session+CSRF API.
/// Returns `(key_id, token)`; panics on anything but 200.
pub async fn create_api_key(session: &TestClient, name: &str, scopes: &[&str]) -> (i64, String) {
    let response = session
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": name, "scopes": scopes})),
        )
        .await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "create API key '{name}': {} {}",
        response.status,
        response.text()
    );
    assert_api_json_headers(&response, "create api key");
    let value = response.json_value();
    let id = value["key"]["id"].as_i64().expect("created key id");
    let token = value["token"]
        .as_str()
        .expect("created key token")
        .to_owned();
    assert!(
        token.starts_with("vnd_"),
        "API key token must start with vnd_"
    );
    assert!(token.len() > 20, "API key token must be high-entropy");
    (id, token)
}

/// Log in with the given credentials and mint a scoped Bearer key.
/// Returns `(key_id, token)`.
pub async fn account_bearer(
    app: &TestApp,
    username: &str,
    password: &str,
    key_name: &str,
    scopes: &[&str],
) -> (i64, String) {
    let session = app.login(username, password).await;
    create_api_key(&session, key_name, scopes).await
}

/// `(session_token, csrf_token)` parsed out of a `Cookie` header string.
#[must_use]
pub fn cookie_values(cookies: &str) -> (String, String) {
    let mut session = String::new();
    let mut csrf = String::new();
    for pair in cookies.split(';') {
        let pair = pair.trim();
        if let Some(value) = pair.strip_prefix("vundabar_session=") {
            session = value.to_owned();
        }
        if let Some(value) = pair.strip_prefix("vundabar_csrf=") {
            csrf = value.to_owned();
        }
    }
    (session, csrf)
}

/// Send a request with an arbitrary method string through a [`TestClient`].
pub async fn send(
    client: &TestClient,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> TestResponse {
    let method = Method::from_bytes(method.as_bytes()).expect("valid HTTP method");
    client.request(method, path, body).await
}

/// Return only the session cookie from a cookie header (drop `vundabar_csrf`).
pub fn session_cookie_only(cookies: &str) -> String {
    cookies
        .split(';')
        .map(str::trim)
        .filter(|pair| !pair.is_empty() && !pair.starts_with("vundabar_csrf="))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Assert every cookie-session CSRF rejection variant for one mutation:
///
/// 1. `X-CSRF-Token` header missing while the matching `vundabar_csrf` cookie
///    is present (cookie-only MUST NOT pass);
/// 2. session cookie only, no CSRF cookie and no header;
/// 3. mismatched `X-CSRF-Token` header with the matching companion cookie;
/// 4. mismatched header with both a wrong companion cookie and wrong header.
///
/// Every variant must yield `401 invalid_csrf` with the standard envelope.
/// Callers assert that state is unchanged afterwards.
pub async fn assert_csrf_rejected(
    app: &TestApp,
    client: &TestClient,
    method: &str,
    path: &str,
    body: Option<Value>,
    label: &str,
) {
    // 1) Cookie-only: companion CSRF cookie present, header absent.
    let cookie_only = client.clone().without_csrf();
    assert!(
        cookie_only.cookies.contains("vundabar_csrf="),
        "{label}: test setup requires the csrf companion cookie"
    );
    let response = send(&cookie_only, method, path, body.clone()).await;
    assert_error_envelope(
        &response,
        StatusCode::UNAUTHORIZED,
        "invalid_csrf",
        &format!("{label}: cookie-only (no X-CSRF-Token header)"),
    );

    // 2) Session cookie only, no CSRF material at all.
    let session_only = app
        .client()
        .with_cookies(session_cookie_only(&client.cookies));
    let response = send(&session_only, method, path, body.clone()).await;
    assert_error_envelope(
        &response,
        StatusCode::UNAUTHORIZED,
        "invalid_csrf",
        &format!("{label}: session cookie only"),
    );

    // 3) Wrong header, matching companion cookie still present.
    let mut wrong_header = client.clone();
    wrong_header.csrf = "csrf-token-that-does-not-match".to_owned();
    let response = send(&wrong_header, method, path, body.clone()).await;
    assert_error_envelope(
        &response,
        StatusCode::UNAUTHORIZED,
        "invalid_csrf",
        &format!("{label}: mismatched X-CSRF-Token header"),
    );

    // 4) Wrong header AND wrong companion cookie (Nothing is rescued by cookie).
    let wrong_both = raw_request(
        app,
        method,
        path,
        &[
            (
                "cookie",
                &format!(
                    "{}; vundabar_csrf=forged-csrf-cookie",
                    session_cookie_only(&client.cookies)
                ),
            ),
            ("x-csrf-token", "forged-csrf-header"),
            ("content-type", "application/json"),
        ],
        body.as_ref().map(Value::to_string).as_deref(),
    )
    .await;
    assert_error_envelope(
        &wrong_both,
        StatusCode::UNAUTHORIZED,
        "invalid_csrf",
        &format!("{label}: forged header + forged cookie"),
    );
}

/// Create a collection over the shared API (valid session + CSRF) and return id.
pub async fn create_collection(client: &TestClient, space: &str, name: &str) -> i64 {
    let response = client
        .post(
            "/api/v1/collections",
            Some(json!({"space": space, "name": name})),
        )
        .await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "create collection '{name}': {} {}",
        response.status,
        response.text()
    );
    response.json_value()["id"].as_i64().expect("collection id")
}

/// Entry ids currently resolved in a collection detail (ACL-filtered).
pub async fn collection_entry_ids(client: &TestClient, collection_id: i64) -> Vec<i64> {
    let response = client
        .get(&format!("/api/v1/collections/{collection_id}"))
        .await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "get collection {collection_id}: {} {}",
        response.status,
        response.text()
    );
    response.json_value()["entries"]
        .as_array()
        .expect("collection entries array")
        .iter()
        .filter_map(|entry| entry["entry_id"].as_i64())
        .collect()
}

/// Number of collections for one account in a space.
pub async fn collection_count(client: &TestClient, space: &str) -> usize {
    let response = client
        .get(&format!("/api/v1/collections?space={space}"))
        .await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "list collections: {} {}",
        response.status,
        response.text()
    );
    response
        .json_value()
        .as_array()
        .expect("collections array")
        .len()
}

// ---------------------------------------------------------------------------
// Direct-SQL seeding helpers (for rows whose scan route is not under test)
// ---------------------------------------------------------------------------

/// Insert a bare Watch item row into an existing library (returns item id).
pub async fn insert_watch_item(app: &TestApp, library_id: i64, title: &str) -> i64 {
    let now = vundabar_server::db::now_ms();
    let result = sqlx::query(
        "INSERT INTO watch_items (library_id, kind, title, sort_title, added_at, updated_at)
         VALUES (?1, 'film', ?2, ?2, ?3, ?3)",
    )
    .bind(library_id)
    .bind(title)
    .bind(now)
    .execute(app.state.db.library())
    .await;
    match result {
        Ok(done) => done.last_insert_rowid(),
        Err(err) => panic!("insert watch item '{title}': {err}"),
    }
}

/// Insert a bare Read work row into an existing library (returns work id).
pub async fn insert_read_work(app: &TestApp, library_id: i64, title: &str) -> i64 {
    let now = vundabar_server::db::now_ms();
    let result = sqlx::query(
        "INSERT INTO read_works (library_id, kind, format, title, sort_title, added_at, updated_at)
         VALUES (?1, 'novel', 'txt', ?2, ?2, ?3, ?3)",
    )
    .bind(library_id)
    .bind(title)
    .bind(now)
    .execute(app.state.db.library())
    .await;
    match result {
        Ok(done) => done.last_insert_rowid(),
        Err(err) => panic!("insert read work '{title}': {err}"),
    }
}

// ---------------------------------------------------------------------------
// Catalog discovery helpers (read seeded ids back from SQLite; the APIs under
// test still enforce ACLs on these ids)
// ---------------------------------------------------------------------------

/// Copy a committed fixture tree under the app's temp dir and return the root
/// path as a string. Used to create two libraries with distinct roots but
/// identical fixture content.
pub fn copy_fixture_dir(app: &TestApp, src_rel: &str, name: &str) -> String {
    let src = fixtures_root().join(src_rel);
    let dest = app.dir.path().join(name);
    copy_tree(&src, &dest);
    dest.to_string_lossy().into_owned()
}

async fn scalar_ids(app: &TestApp, sql: &str, library_id: i64, label: &str) -> Vec<i64> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .bind(library_id)
        .fetch_all(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("{label} for library {library_id}: {err}"))
}

/// Watch item ids indexed in a library.
pub async fn watch_item_ids(app: &TestApp, library_id: i64) -> Vec<i64> {
    scalar_ids(
        app,
        "SELECT id FROM watch_items WHERE library_id = ?1 ORDER BY id",
        library_id,
        "watch items",
    )
    .await
}

/// Watch series ids indexed in a library.
pub async fn watch_series_ids(app: &TestApp, library_id: i64) -> Vec<i64> {
    scalar_ids(
        app,
        "SELECT id FROM watch_series WHERE library_id = ?1 ORDER BY id",
        library_id,
        "watch series",
    )
    .await
}

/// Read work ids indexed in a library.
pub async fn read_work_ids(app: &TestApp, library_id: i64) -> Vec<i64> {
    scalar_ids(
        app,
        "SELECT id FROM read_works WHERE library_id = ?1 ORDER BY id",
        library_id,
        "read works",
    )
    .await
}

/// Read series ids indexed in a library.
pub async fn read_series_ids(app: &TestApp, library_id: i64) -> Vec<i64> {
    scalar_ids(
        app,
        "SELECT id FROM read_series WHERE library_id = ?1 ORDER BY id",
        library_id,
        "read series",
    )
    .await
}

/// Media file id in `library_id` whose path contains `needle`.
pub async fn watch_media_for(app: &TestApp, library_id: i64, needle: &str) -> Option<i64> {
    sqlx::query_scalar(
        "SELECT id FROM watch_media_files WHERE library_id = ?1 AND fs_path LIKE ?2 ORDER BY id LIMIT 1",
    )
    .bind(library_id)
    .bind(format!("%{needle}%"))
    .fetch_optional(app.state.db.library())
    .await
    .unwrap_or_else(|err| panic!("find media '{needle}' in library {library_id}: {err}"))
}

/// Item id owning the media file in `library_id` whose path contains `needle`.
pub async fn watch_item_for_media(app: &TestApp, library_id: i64, needle: &str) -> Option<i64> {
    sqlx::query_scalar(
        "SELECT item_id FROM watch_media_files WHERE library_id = ?1 AND fs_path LIKE ?2 ORDER BY id LIMIT 1",
    )
    .bind(library_id)
    .bind(format!("%{needle}%"))
    .fetch_optional(app.state.db.library())
    .await
    .unwrap_or_else(|err| panic!("find item for media '{needle}' in library {library_id}: {err}"))
}

/// Stream index of the (embedded or external) subtitle track of a media file.
pub async fn watch_subtitle_stream_index(
    app: &TestApp,
    media_file_id: i64,
    external: bool,
) -> Option<i32> {
    sqlx::query_scalar(
        "SELECT stream_index FROM watch_streams WHERE media_file_id = ?1 AND kind = 'subtitle' AND is_external = ?2 ORDER BY stream_index LIMIT 1",
    )
    .bind(media_file_id)
    .bind(i64::from(external))
    .fetch_optional(app.state.db.library())
    .await
    .unwrap_or_else(|err| panic!("subtitle stream for media {media_file_id}: {err}"))
}

/// Attachment index of the first font attachment of a media file.
pub async fn watch_attachment_index(app: &TestApp, media_file_id: i64) -> Option<i32> {
    sqlx::query_scalar(
        "SELECT attachment_index FROM watch_attachments WHERE media_file_id = ?1 ORDER BY attachment_index LIMIT 1",
    )
    .bind(media_file_id)
    .fetch_optional(app.state.db.library())
    .await
    .unwrap_or_else(|err| panic!("font attachment for media {media_file_id}: {err}"))
}

/// Read work id in `library_id` whose path contains `needle`.
pub async fn read_work_for(app: &TestApp, library_id: i64, needle: &str) -> Option<i64> {
    sqlx::query_scalar(
        "SELECT id FROM read_works WHERE library_id = ?1 AND fs_path LIKE ?2 ORDER BY id LIMIT 1",
    )
    .bind(library_id)
    .bind(format!("%{needle}%"))
    .fetch_optional(app.state.db.library())
    .await
    .unwrap_or_else(|err| panic!("find read work '{needle}' in library {library_id}: {err}"))
}

// ---------------------------------------------------------------------------
// Scanning helpers (direct coordinator; independent of the Admin API)
// ---------------------------------------------------------------------------

/// Trigger a scan for `library_id` through `vundabar_server::scanners` and wait
/// until the terminal snapshot is recorded. Panics on failure or timeout.
pub async fn scan_library(app: &TestApp, library_id: i64) {
    let library = vundabar_server::auth::acl::get_library(&app.state.db, library_id)
        .await
        .unwrap_or_else(|err| panic!("load library {library_id}: {err}"));
    let snapshot =
        vundabar_server::scanners::spawn_library_scan(&app.state, &library, "security-suite")
            .unwrap_or_else(|err| panic!("spawn scan for library {library_id}: {err}"));
    let scan_id = snapshot.scan_id;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(scan) = app.state.jobs.scan(&scan_id)
            && scan.done
        {
            assert_eq!(
                scan.phase,
                vundabar_types::events::ScanPhase::Completed,
                "scan of library {library_id} ended in {:?} (error: {:?})",
                scan.phase,
                scan.error
            );
            assert_eq!(
                scan.errors, 0,
                "scan of library {library_id} reported {} file errors",
                scan.errors
            );
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "scan of library {library_id} timed out (scan {scan_id})"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Wait for an externally-triggered scan (e.g. Admin API) to finish. Returns
/// the latest snapshot for the library when one is present.
pub async fn wait_for_scan_idle(
    app: &TestApp,
    library_id: i64,
) -> Option<vundabar_types::admin::ScanProgressDto> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        if !app.state.jobs.scan_running_for(library_id) {
            return app
                .state
                .jobs
                .scans()
                .into_iter()
                .filter(|scan| scan.library_id == library_id)
                .max_by_key(|scan| scan.started_at);
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for scan of library {library_id} to finish"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

// ---------------------------------------------------------------------------
// Secret-free log/error assertions
// ---------------------------------------------------------------------------

/// Assert a single secret value does not appear in `haystack`.
pub fn assert_no_secret(haystack: &str, what: &str, secret: &str, label: &str) {
    assert!(
        !secret.is_empty(),
        "{label}: test setup requires a non-empty {what}"
    );
    assert!(
        !haystack.contains(secret),
        "{label}: {what} leaked into: {}",
        haystack.chars().take(500).collect::<String>()
    );
}

/// Assert none of `(what, secret)` pairs appear in `haystack`.
pub fn assert_no_secrets(haystack: &str, secrets: &[(&str, &str)], label: &str) {
    for (what, secret) in secrets {
        assert_no_secret(haystack, what, secret, label);
    }
}

/// All activity-log rows as `(kind, level, message)` ordered by id.
pub async fn activity_rows(app: &TestApp) -> Vec<(String, String, String)> {
    let rows = sqlx::query("SELECT kind, level, message FROM activity_log ORDER BY id")
        .fetch_all(app.state.db.library())
        .await
        .expect("query activity_log");
    rows.iter()
        .map(|row| {
            (
                row.try_get::<String, _>("kind").expect("activity kind"),
                row.try_get::<String, _>("level").expect("activity level"),
                row.try_get::<String, _>("message")
                    .expect("activity message"),
            )
        })
        .collect()
}

/// The whole activity log rendered as one searchable string.
pub async fn activity_text(app: &TestApp) -> String {
    activity_rows(app)
        .await
        .into_iter()
        .map(|(kind, level, message)| format!("[{level}] {kind}: {message}"))
        .collect::<Vec<_>>()
        .join("\n")
}
