//! Integration tests for `POST /api/v1/sync/progress` (LZ4 + JSON) and
//! persistent `instance_id` on `GET /api/v1/health`.

#[path = "common/mod.rs"]
mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;
use vundabar_server::config::Config;
use vundabar_server::db::now_ms;
use vundabar_server::startup_trace::StartupTrace;
use vundabar_server::{build_app, build_state};
use vundabar_types::{
    ApiErrorEnvelope, ErrorCode, HealthResponse, ReadProgressUpdate, SYNC_LZ4_CONTENT_TYPE,
    SYNC_MAX_COMPRESSED_BYTES, SyncEntryStatus, SyncProgressRequest, SyncProgressResponse,
    SyncReadEntry, SyncWatchEntry, WatchProgressUpdate,
};

async fn insert_watch_item(app: &common::TestApp, library_id: i64, title: &str) -> i64 {
    let now = now_ms();
    let res = sqlx::query(
        "INSERT INTO watch_items (library_id, kind, title, sort_title, duration_ms, added_at, updated_at)
         VALUES (?1, 'film', ?2, ?2, 120000, ?3, ?3)",
    )
    .bind(library_id)
    .bind(title)
    .bind(now)
    .execute(app.state.db.library())
    .await;
    res.expect("insert watch item").last_insert_rowid()
}

async fn insert_read_work(app: &common::TestApp, library_id: Option<i64>, title: &str) -> i64 {
    let now = now_ms();
    let res = sqlx::query(
        "INSERT INTO read_works (library_id, kind, format, title, sort_title, added_at, updated_at)
         VALUES (?1, 'manga', 'cbz', ?2, ?2, ?3, ?3)",
    )
    .bind(library_id)
    .bind(title)
    .bind(now)
    .execute(app.state.db.library())
    .await;
    res.expect("insert read work").last_insert_rowid()
}

async fn post_raw_sync(
    app: &common::TestApp,
    client: &common::TestClient,
    content_type: &str,
    accept: &str,
    payload: Vec<u8>,
) -> (StatusCode, String, Vec<u8>) {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/sync/progress")
        .header("content-type", content_type)
        .header("accept", accept);
    if !client.cookies.is_empty() {
        builder = builder.header("cookie", &client.cookies);
    }
    if !client.csrf.is_empty() {
        builder = builder.header("x-csrf-token", &client.csrf);
    }
    let http_req = builder.body(Body::from(payload)).expect("build request");
    let resp = app.app.clone().oneshot(http_req).await.expect("oneshot");
    let status = resp.status();
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes()
        .to_vec();
    (status, ct, body)
}

async fn post_lz4_sync(
    app: &common::TestApp,
    client: &common::TestClient,
    req: &SyncProgressRequest,
) -> (StatusCode, String, Vec<u8>) {
    let json = serde_json::to_vec(req).expect("encode sync request");
    let compressed = lz4_flex::compress_prepend_size(&json);
    post_raw_sync(
        app,
        client,
        SYNC_LZ4_CONTENT_TYPE,
        SYNC_LZ4_CONTENT_TYPE,
        compressed,
    )
    .await
}

#[tokio::test]
async fn health_exposes_stable_instance_id_and_batch_sync_lz4_round_trips() {
    let app = common::TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let (_member_id, member) = app.create_member(&admin, "alice", "alicepass123").await;

    // /api/v1/health exposes a persistent non-empty instance_id.
    let h1: HealthResponse = app.client().get("/api/v1/health").await.json();
    let h2: HealthResponse = app.client().get("/api/v1/health").await.json();
    assert_eq!(h1.status, "ok");
    assert!(h1.instance_id.as_deref().is_some_and(|s| !s.is_empty()));
    assert_eq!(h1.instance_id, h2.instance_id);

    let (w_lib, _) = app.insert_library_with_dir("Films", "watch", "films").await;
    let (r_lib, _) = app.insert_library_with_dir("Manga", "read", "manga").await;
    let w_item = insert_watch_item(&app, w_lib, "Film A").await;
    let r_work = insert_read_work(&app, Some(r_lib), "Manga A").await;
    let ao3_work = insert_read_work(&app, None, "AO3 A").await;

    // CSRF is enforced for cookie sessions.
    let no_csrf_req = SyncProgressRequest::default();
    let (csrf_status, _, _) = post_lz4_sync(&app, &admin.without_csrf(), &no_csrf_req).await;
    assert_eq!(csrf_status, StatusCode::UNAUTHORIZED);

    let now = now_ms();
    // Admin pushes one Watch item, one Read work, one missing item, and one invalid pct.
    let batch = SyncProgressRequest {
        watch: vec![
            SyncWatchEntry {
                item_id: w_item,
                update: WatchProgressUpdate {
                    position_ms: 45_000,
                    duration_ms: Some(120_000),
                    watched: None,
                    client_updated_at: Some(now - 5_000),
                    force_reset: None,
                },
            },
            SyncWatchEntry {
                item_id: 999_999,
                update: WatchProgressUpdate {
                    position_ms: 1_000,
                    duration_ms: None,
                    watched: None,
                    client_updated_at: Some(now - 1_000),
                    force_reset: None,
                },
            },
        ],
        read: vec![
            SyncReadEntry {
                work_id: r_work,
                update: ReadProgressUpdate {
                    chapter_idx: Some(2),
                    block_idx: Some(5),
                    char_offset: Some(0),
                    pct: Some(0.5),
                    page_idx: Some(10),
                    client_updated_at: Some(now - 4_000),
                    force_reset: None,
                },
            },
            SyncReadEntry {
                work_id: ao3_work,
                update: ReadProgressUpdate {
                    chapter_idx: Some(1),
                    block_idx: Some(0),
                    char_offset: Some(0),
                    pct: Some(0.25),
                    page_idx: Some(3),
                    client_updated_at: Some(now - 3_000),
                    force_reset: None,
                },
            },
        ],
        pull_since_ms: Some(0),
        pull_limit: Some(50),
    };

    let (status, ct, bytes) = post_lz4_sync(&app, &admin, &batch).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ct, SYNC_LZ4_CONTENT_TYPE);
    let raw = lz4_flex::decompress_size_prepended(&bytes).expect("decompress lz4 response");
    let resp: SyncProgressResponse = serde_json::from_slice(&raw).expect("decode sync response");
    assert_eq!(resp.watch.len(), 2);
    assert_eq!(resp.watch[0].status, SyncEntryStatus::Accepted);
    assert_eq!(resp.watch[1].status, SyncEntryStatus::NotFound);
    assert_eq!(resp.read[0].status, SyncEntryStatus::Accepted);
    assert_eq!(resp.read[1].status, SyncEntryStatus::Accepted);
    assert_eq!(resp.pulled_watch.len(), 1);
    assert_eq!(resp.pulled_read.len(), 2);

    // Strictly older timestamp is rejected with KeptServer returning authoritative row.
    let stale = SyncProgressRequest {
        watch: vec![SyncWatchEntry {
            item_id: w_item,
            update: WatchProgressUpdate {
                position_ms: 1_000,
                duration_ms: Some(120_000),
                watched: None,
                client_updated_at: Some(now - 60_000),
                force_reset: None,
            },
        }],
        read: Vec::new(),
        pull_since_ms: None,
        pull_limit: None,
    };
    let (status, _, bytes) = post_lz4_sync(&app, &admin, &stale).await;
    assert_eq!(status, StatusCode::OK);
    let raw = lz4_flex::decompress_size_prepended(&bytes).expect("decompress stale");
    let resp: SyncProgressResponse = serde_json::from_slice(&raw).expect("decode stale");
    assert_eq!(resp.watch[0].status, SyncEntryStatus::KeptServer);
    assert_eq!(
        resp.watch[0].progress.as_ref().map(|p| p.position_ms),
        Some(45_000)
    );

    // Member without library grants gets Forbidden for library entries and sees ZERO
    // rows from admin's progress when pulling.
    let member_batch = SyncProgressRequest {
        watch: vec![SyncWatchEntry {
            item_id: w_item,
            update: WatchProgressUpdate {
                position_ms: 5_000,
                duration_ms: None,
                watched: None,
                client_updated_at: Some(now),
                force_reset: None,
            },
        }],
        read: vec![SyncReadEntry {
            work_id: r_work,
            update: ReadProgressUpdate {
                chapter_idx: None,
                block_idx: None,
                char_offset: None,
                pct: Some(0.9),
                page_idx: None,
                client_updated_at: Some(now),
                force_reset: None,
            },
        }],
        pull_since_ms: Some(0),
        pull_limit: Some(50),
    };
    let (status, _, bytes) = post_lz4_sync(&app, &member, &member_batch).await;
    assert_eq!(status, StatusCode::OK);
    let raw = lz4_flex::decompress_size_prepended(&bytes).expect("decompress member");
    let resp: SyncProgressResponse = serde_json::from_slice(&raw).expect("decode member");
    assert_eq!(resp.watch[0].status, SyncEntryStatus::Forbidden);
    assert_eq!(resp.read[0].status, SyncEntryStatus::Forbidden);
    assert!(resp.pulled_watch.is_empty());
    assert!(resp.pulled_read.is_empty());

    // Emit a cross-language fixture vector via println when invoked with --nocapture.
    let vector_input = br#"{"watch":[{"item_id":1,"position_ms":15000},{"item_id":2,"position_ms":15000},{"item_id":3,"position_ms":15000}]}"#;
    let vector_lz4 = lz4_flex::compress_prepend_size(vector_input);
    assert_eq!(
        lz4_flex::decompress_size_prepended(&vector_lz4).expect("verify vector"),
        vector_input
    );

    // JSON fallback also works seamlessly.
    let json_resp = admin
        .post(
            "/api/v1/sync/progress",
            Some(serde_json::json!({
                "watch": [],
                "read": [],
                "pull_since_ms": now - 10_000
            })),
        )
        .await;
    assert_eq!(json_resp.status, StatusCode::OK);
    let parsed: SyncProgressResponse = json_resp.json();
    assert_eq!(parsed.pulled_watch.len(), 1);
    assert_eq!(parsed.pulled_read.len(), 2);

    // Non-finite `pct: NaN` in raw JSON is rejected with 422 validation_failed
    // (unit test `apply_read_batch_rejects_non_finite_pct_as_invalid` covers the
    // per-entry `SyncEntryStatus::Invalid` branch directly since JSON forbids NaN).
    let nan_json = format!(
        r#"{{"watch":[],"read":[{{"work_id":{ao3_work},"pct":NaN,"client_updated_at":{now}}}]}}"#
    );
    let (nan_status, nan_ct, nan_bytes) = post_raw_sync(
        &app,
        &admin,
        "application/json",
        "application/json",
        nan_json.into_bytes(),
    )
    .await;
    assert_eq!(nan_status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(nan_ct.contains("application/json"), "ct={nan_ct}");
    let nan_env: ApiErrorEnvelope = serde_json::from_slice(&nan_bytes).expect("decode nan error");
    assert_eq!(nan_env.error.code, ErrorCode::ValidationFailed);

    // Finite out-of-range `pct` values are clamped into [0.0, 1.0] (matching single-item API).
    let oob_req = SyncProgressRequest {
        watch: Vec::new(),
        read: vec![
            SyncReadEntry {
                work_id: r_work,
                update: ReadProgressUpdate {
                    chapter_idx: None,
                    block_idx: None,
                    char_offset: None,
                    pct: Some(1.5),
                    page_idx: None,
                    client_updated_at: Some(now + 100),
                    force_reset: None,
                },
            },
            SyncReadEntry {
                work_id: ao3_work,
                update: ReadProgressUpdate {
                    chapter_idx: None,
                    block_idx: None,
                    char_offset: None,
                    pct: Some(-0.2),
                    page_idx: None,
                    client_updated_at: Some(now + 100),
                    force_reset: None,
                },
            },
        ],
        pull_since_ms: None,
        pull_limit: None,
    };
    let (oob_status, _, oob_bytes) = post_lz4_sync(&app, &admin, &oob_req).await;
    assert_eq!(oob_status, StatusCode::OK);
    let oob_raw = lz4_flex::decompress_size_prepended(&oob_bytes).expect("decompress oob");
    let oob_resp: SyncProgressResponse = serde_json::from_slice(&oob_raw).expect("decode oob");
    assert_eq!(oob_resp.read[0].progress.as_ref().map(|p| p.pct), Some(1.0));
    assert_eq!(oob_resp.read[1].progress.as_ref().map(|p| p.pct), Some(0.0));

    // Reopening the same data_dir preserves `instance_id`.
    let first_instance_id = h1.instance_id.clone();
    let dir = app.dir;
    app.state.db.shutdown().await;
    drop(app.app);
    drop(app.state);

    let cfg2 = Config::for_test_root(dir.path()).expect("reopen config");
    let state2 = build_state(cfg2, &StartupTrace::new(false))
        .await
        .expect("reopen state");
    let app2 = build_app(std::sync::Arc::clone(&state2));
    let req2 = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/health")
        .body(Body::empty())
        .expect("health req");
    let resp2 = app2.oneshot(req2).await.expect("health oneshot");
    assert_eq!(resp2.status(), StatusCode::OK);
    let body2 = resp2
        .into_body()
        .collect()
        .await
        .expect("collect health2")
        .to_bytes();
    let h_reopened: HealthResponse = serde_json::from_slice(&body2).expect("decode health2");
    assert_eq!(h_reopened.instance_id, first_instance_id);
    state2.db.shutdown().await;
}

#[tokio::test]
async fn sync_body_limits_return_json_413_for_lz4_and_allow_large_json() {
    let app = common::TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;

    // > 2 MiB LZ4 payload bypasses Axum's default body limit and returns the
    // standard JSON 413 payload_too_large envelope.
    let oversized_lz4 = vec![0u8; SYNC_MAX_COMPRESSED_BYTES + 1];
    let (status, ct, body) = post_raw_sync(
        &app,
        &admin,
        SYNC_LZ4_CONTENT_TYPE,
        "application/json",
        oversized_lz4,
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(
        ct.contains("application/json"),
        "expected JSON error envelope content-type, got {ct}"
    );
    let env: ApiErrorEnvelope = serde_json::from_slice(&body).expect("decode 413 JSON envelope");
    assert_eq!(env.error.code, ErrorCode::PayloadTooLarge);

    // > 2 MiB valid JSON payload still succeeds with 200 OK (proves DefaultBodyLimit::disable).
    let prefix = br#"{"watch":[],"read":[],"pull_since_ms":0}"#;
    let target_len = SYNC_MAX_COMPRESSED_BYTES + 4096;
    let mut large_json = Vec::with_capacity(target_len);
    large_json.extend_from_slice(prefix);
    large_json.resize(target_len, b' ');
    let (json_status, json_ct, json_body) = post_raw_sync(
        &app,
        &admin,
        "application/json",
        "application/json",
        large_json,
    )
    .await;
    assert_eq!(
        json_status,
        StatusCode::OK,
        "body={}",
        String::from_utf8_lossy(&json_body)
    );
    assert!(json_ct.contains("application/json"), "ct={json_ct}");
    let parsed: SyncProgressResponse =
        serde_json::from_slice(&json_body).expect("decode large json response");
    assert!(parsed.watch.is_empty());
    assert!(parsed.read.is_empty());

    app.shutdown().await;
}
