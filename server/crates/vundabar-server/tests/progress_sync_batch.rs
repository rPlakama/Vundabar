//! Integration tests for `POST /api/v1/sync/progress` (LZ4 + JSON) and
//! persistent `instance_id` on `GET /api/v1/health`.

#[path = "common/mod.rs"]
mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;
use vundabar_server::db::now_ms;
use vundabar_types::{
    HealthResponse, ReadProgressUpdate, SYNC_LZ4_CONTENT_TYPE, SyncEntryStatus,
    SyncProgressRequest, SyncProgressResponse, SyncReadEntry, SyncWatchEntry, WatchProgressUpdate,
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

async fn post_lz4_sync(
    app: &common::TestApp,
    client: &common::TestClient,
    req: &SyncProgressRequest,
) -> (StatusCode, String, Vec<u8>) {
    let json = serde_json::to_vec(req).expect("encode sync request");
    let compressed = lz4_flex::compress_prepend_size(&json);
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/sync/progress")
        .header("content-type", SYNC_LZ4_CONTENT_TYPE)
        .header("accept", SYNC_LZ4_CONTENT_TYPE);
    if !client.cookies.is_empty() {
        builder = builder.header("cookie", &client.cookies);
    }
    if !client.csrf.is_empty() {
        builder = builder.header("x-csrf-token", &client.csrf);
    }
    let http_req = builder.body(Body::from(compressed)).expect("build request");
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

    app.shutdown().await;
}
