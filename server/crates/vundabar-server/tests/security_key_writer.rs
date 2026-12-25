//! W5-C1 security & privacy regression suite — combined writer API key.
//!
//! A key carrying `read:watch` + `read:read` + `write:progress` can read both
//! catalogs and perform every Watch/Read/AO3/translation/collection mutation
//! through Bearer auth (CSRF-exempt): progress, played, favorite, read progress,
//! like, bookmark, annotation, translation prefs and AO3 handoff all persist.
//! Read-only and write-only scope rules live in `security_key_scopes_spaces.rs`;
//! core search/collection matrix in `security_api_keys.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use axum::http::StatusCode;
use security_support::common::{TestApp, TestClient};
use security_support::*;
use serde_json::json;

struct SpaceFixture {
    bob: TestClient,
    bob_id: i64,
    watch_item: i64,
    read_work: i64,
}

/// Admin + member bob granted one Watch library and one Read library, both
/// scanned from fixtures, plus the target item/work ids.
async fn seed_spaces(app: &TestApp) -> SpaceFixture {
    let _admin = app.setup_admin("admin", "password123").await;
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;
    let watch_lib = app
        .insert_library("Writer Watch", "watch", "films", &watch_library_root())
        .await;
    let read_lib = app
        .insert_library("Writer Read", "read", "manga", &read_manga_root())
        .await;
    app.grant_access(bob_id, watch_lib).await;
    app.grant_access(bob_id, read_lib).await;
    scan_library(app, watch_lib).await;
    scan_library(app, read_lib).await;
    let watch_item = watch_item_for_media(app, watch_lib, "Test Film")
        .await
        .expect("watch fixture film");
    let read_work = read_work_for(app, read_lib, "Vol. 1 Ch. 1.cbz")
        .await
        .expect("read fixture CBZ");
    SpaceFixture {
        bob,
        bob_id,
        watch_item,
        read_work,
    }
}

async fn count1(app: &TestApp, sql: &str, a: i64) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .bind(a)
        .fetch_one(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("count `{sql}`: {err}"))
}

async fn count2(app: &TestApp, sql: &str, a: i64, b: i64) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .bind(a)
        .bind(b)
        .fetch_one(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("count `{sql}`: {err}"))
}

/// A combined writer key can read both catalogs and persist every mutation.
#[tokio::test]
async fn writer_key_reads_both_spaces_and_persists_every_mutation() {
    let app = TestApp::new().await;
    let fx = seed_spaces(&app).await;
    let bob = &fx.bob;
    let item = fx.watch_item;
    let work = fx.read_work;
    let bookmarks_before = count2(
        &app,
        "SELECT count(*) FROM read_bookmarks WHERE account_id = ?1 AND work_id = ?2",
        fx.bob_id,
        work,
    )
    .await;
    let annotations_before = count2(
        &app,
        "SELECT count(*) FROM read_annotations WHERE account_id = ?1 AND work_id = ?2",
        fx.bob_id,
        work,
    )
    .await;

    // --- writer key (read:watch + read:read + write:progress): the full
    //     catalog is readable and every space mutation succeeds. ---
    let (_, writer_token) = create_api_key(
        bob,
        "bob-writer",
        &["read:watch", "read:read", "write:progress"],
    )
    .await;
    let writer = app.client().with_bearer(&writer_token);
    for path in [
        "/api/v1/watch/home".to_owned(),
        "/api/v1/watch/libraries".to_owned(),
        format!("/api/v1/watch/items/{item}"),
        "/api/v1/read/home".to_owned(),
        "/api/v1/read/libraries".to_owned(),
        format!("/api/v1/read/works/{work}"),
    ] {
        assert_eq!(
            writer.get(&path).await.status,
            StatusCode::OK,
            "writer key GET {path}"
        );
    }
    let w_progress = writer
        .post(
            &format!("/api/v1/watch/items/{item}/progress"),
            Some(json!({"position_ms": 12_345, "duration_ms": 60_000})),
        )
        .await;
    assert_eq!(
        w_progress.status,
        StatusCode::OK,
        "writer watch progress: {} {}",
        w_progress.status,
        w_progress.text()
    );
    let w_played = writer
        .post(
            &format!("/api/v1/watch/items/{item}/played"),
            Some(json!({"watched": true})),
        )
        .await;
    assert_eq!(
        w_played.status,
        StatusCode::OK,
        "writer watch played: {}",
        w_played.text()
    );
    let w_favorite = writer
        .post(
            &format!("/api/v1/watch/items/{item}/favorite"),
            Some(json!({"favorite": true})),
        )
        .await;
    assert_eq!(
        w_favorite.status,
        StatusCode::OK,
        "writer watch favorite: {}",
        w_favorite.text()
    );
    let r_progress = writer
        .post(
            &format!("/api/v1/read/works/{work}/progress"),
            Some(json!({"chapter_idx": 2, "pct": 0.75})),
        )
        .await;
    assert_eq!(
        r_progress.status,
        StatusCode::OK,
        "writer read progress: {} {}",
        r_progress.status,
        r_progress.text()
    );
    let r_like = writer
        .post(
            &format!("/api/v1/read/works/{work}/like"),
            Some(json!({"liked": true})),
        )
        .await;
    assert_eq!(
        r_like.status,
        StatusCode::OK,
        "writer read like: {}",
        r_like.text()
    );
    let w_bookmark = writer
        .post(
            &format!("/api/v1/read/works/{work}/bookmarks"),
            Some(json!({"chapter_idx": 0, "label": "writer-mark"})),
        )
        .await;
    assert_eq!(
        w_bookmark.status,
        StatusCode::OK,
        "writer bookmark create: {}",
        w_bookmark.text()
    );
    let w_annotation = writer
        .post(
            &format!("/api/v1/read/works/{work}/annotations"),
            Some(json!({
                "chapter_idx": 0,
                "start_block": 0,
                "start_char": 0,
                "end_block": 0,
                "end_char": 5,
                "quote": "writer quote",
                "note": "writer-note",
            })),
        )
        .await;
    assert_eq!(
        w_annotation.status,
        StatusCode::OK,
        "writer annotation create: {}",
        w_annotation.text()
    );
    let w_prefs = writer
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({"target_language": "fr"})),
        )
        .await;
    assert_eq!(
        w_prefs.status,
        StatusCode::OK,
        "writer prefs update: {}",
        w_prefs.text()
    );
    assert_eq!(w_prefs.json_value()["target_language"], "fr");

    let w_handoff = writer
        .post(
            "/api/v1/read/ao3/session/handoff",
            Some(json!({"cookies": [{"name": "_otwarchive_session", "value": "writer-cookie"}]})),
        )
        .await;
    assert_eq!(
        w_handoff.status,
        StatusCode::OK,
        "writer AO3 handoff: {} {}",
        w_handoff.status,
        w_handoff.text()
    );

    // Mutations from the writer key landed.
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM watch_progress WHERE account_id = ?1 AND item_id = ?2",
            fx.bob_id,
            item
        )
        .await,
        1
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM likes WHERE account_id = ?1 AND space = 'watch' AND entry_id = ?2",
            fx.bob_id,
            item
        )
        .await,
        1
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM likes WHERE account_id = ?1 AND space = 'read' AND entry_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        1
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_progress WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        1
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_bookmarks WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        bookmarks_before + 1
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_annotations WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        annotations_before + 1
    );
    assert_eq!(
        count1(
            &app,
            "SELECT count(*) FROM ao3_sessions WHERE account_id = ?1",
            fx.bob_id
        )
        .await,
        1
    );

    app.shutdown().await;
}
