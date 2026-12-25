//! W5-C1 security & privacy regression suite — Watch/Read/AO3/translation
//! mutations: CSRF rejection + API-key write-scope enforcement.
//!
//! Watch progress/played/favorite, Read progress/like/bookmarks/annotations,
//! translation prefs/jobs and AO3 session handoff/logout: every cookie-session
//! mutation family rejects missing, cookie-only, mismatched and forged CSRF
//! with `401 invalid_csrf` and leaves state untouched; the matching header
//! succeeds.
//!
//! Read-only vs write-only API-key scope behaviour for the same routes lives in
//! `security_key_scopes_spaces.rs`. Auth + collections CSRF live in
//! `security_csrf.rs`; admin mutations in `security_admin_ops.rs`.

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
use serde_json::{Value, json};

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
        .insert_library("CSRF Watch", "watch", "films", &watch_library_root())
        .await;
    let read_lib = app
        .insert_library("CSRF Read", "read", "manga", &read_manga_root())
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

async fn count0(app: &TestApp, sql: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_one(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("count `{sql}`: {err}"))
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

/// Watch/Read/AO3/translation mutations with a cookie session: all CSRF
/// variants rejected + state unchanged, then the valid header succeeds.
#[tokio::test]
async fn csrf_rejects_watch_read_ao3_and_translation_mutations() {
    let app = TestApp::new().await;
    let fx = seed_spaces(&app).await;
    let bob = &fx.bob;
    let item = fx.watch_item;
    let work = fx.read_work;

    let watch_progress_body =
        json!({"position_ms": 30_000, "duration_ms": 90_000, "watched": false});
    let watch_played_body = json!({"watched": true});
    let watch_favorite_body = json!({"favorite": true});
    let read_progress_body =
        json!({"chapter_idx": 0, "block_idx": 0, "char_offset": 0, "pct": 0.25, "page_idx": 0});
    let read_like_body = json!({"liked": true});
    let bookmark_body = json!({"chapter_idx": 0, "block_idx": 0, "char_offset": 0, "pct": 0.1, "label": "csrf-mark"});
    let annotation_body = json!({
        "chapter_idx": 0,
        "start_block": 0,
        "start_char": 0,
        "end_block": 0,
        "end_char": 5,
        "quote": "hello",
        "note": "csrf-note",
    });

    // ================= Watch mutations =================
    // progress
    assert_csrf_rejected(
        &app,
        bob,
        "POST",
        &format!("/api/v1/watch/items/{item}/progress"),
        Some(watch_progress_body.clone()),
        "watch progress",
    )
    .await;
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM watch_progress WHERE account_id = ?1 AND item_id = ?2",
            fx.bob_id,
            item
        )
        .await,
        0,
        "rejected CSRF watch progress must not write a row"
    );
    let ok = bob
        .post(
            &format!("/api/v1/watch/items/{item}/progress"),
            Some(watch_progress_body),
        )
        .await;
    assert_eq!(
        ok.status,
        StatusCode::OK,
        "valid watch progress: {} {}",
        ok.status,
        ok.text()
    );
    let progress: Value = ok.json();
    assert_eq!(progress["position_ms"], 30_000);
    assert_eq!(progress["duration_ms"], 90_000);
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

    // played
    assert_csrf_rejected(
        &app,
        bob,
        "POST",
        &format!("/api/v1/watch/items/{item}/played"),
        Some(watch_played_body.clone()),
        "watch played",
    )
    .await;
    assert_eq!(
        count2(&app, "SELECT count(*) FROM watch_progress WHERE account_id = ?1 AND item_id = ?2 AND watched = 1", fx.bob_id, item).await,
        0,
        "rejected CSRF watch played must not mark watched"
    );
    let ok = bob
        .post(
            &format!("/api/v1/watch/items/{item}/played"),
            Some(watch_played_body),
        )
        .await;
    assert_eq!(
        ok.status,
        StatusCode::OK,
        "valid watch played: {} {}",
        ok.status,
        ok.text()
    );
    assert_eq!(
        count2(&app, "SELECT count(*) FROM watch_progress WHERE account_id = ?1 AND item_id = ?2 AND watched = 1", fx.bob_id, item).await,
        1,
        "valid played must persist watched state"
    );

    // favorite
    assert_csrf_rejected(
        &app,
        bob,
        "POST",
        &format!("/api/v1/watch/items/{item}/favorite"),
        Some(watch_favorite_body.clone()),
        "watch favorite",
    )
    .await;
    assert_eq!(
        count2(&app, "SELECT count(*) FROM likes WHERE account_id = ?1 AND space = 'watch' AND entry_id = ?2", fx.bob_id, item).await,
        0,
        "rejected CSRF favorite must not write a like row"
    );
    let ok = bob
        .post(
            &format!("/api/v1/watch/items/{item}/favorite"),
            Some(watch_favorite_body),
        )
        .await;
    assert_eq!(
        ok.status,
        StatusCode::OK,
        "valid watch favorite: {} {}",
        ok.status,
        ok.text()
    );
    assert_eq!(
        count2(&app, "SELECT count(*) FROM likes WHERE account_id = ?1 AND space = 'watch' AND entry_id = ?2", fx.bob_id, item).await,
        1
    );

    // trickplay force-regenerate (write scope + CSRF; must not generate on 401)
    assert_csrf_rejected(
        &app,
        bob,
        "POST",
        &format!("/api/v1/watch/items/{item}/trickplay"),
        None,
        "watch trickplay regenerate",
    )
    .await;
    let trickplay_rows: i64 = sqlx::query_scalar("SELECT count(*) FROM trickplay_cache")
        .fetch_one(app.state.db.media())
        .await
        .expect("count trickplay_cache rows");
    assert_eq!(
        trickplay_rows, 0,
        "rejected CSRF trickplay regenerate must not generate or cache a sprite sheet"
    );

    // ================= Read mutations =================
    // progress
    assert_csrf_rejected(
        &app,
        bob,
        "POST",
        &format!("/api/v1/read/works/{work}/progress"),
        Some(read_progress_body.clone()),
        "read progress",
    )
    .await;
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_progress WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        0,
        "rejected CSRF read progress must not write a row"
    );
    let ok = bob
        .post(
            &format!("/api/v1/read/works/{work}/progress"),
            Some(read_progress_body),
        )
        .await;
    assert_eq!(
        ok.status,
        StatusCode::OK,
        "valid read progress: {} {}",
        ok.status,
        ok.text()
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

    // like
    assert_csrf_rejected(
        &app,
        bob,
        "POST",
        &format!("/api/v1/read/works/{work}/like"),
        Some(read_like_body.clone()),
        "read like",
    )
    .await;
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM likes WHERE account_id = ?1 AND space = 'read' AND entry_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        0,
        "rejected CSRF like must not write a like row"
    );
    let ok = bob
        .post(
            &format!("/api/v1/read/works/{work}/like"),
            Some(read_like_body),
        )
        .await;
    assert_eq!(
        ok.status,
        StatusCode::OK,
        "valid read like: {} {}",
        ok.status,
        ok.text()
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

    // bookmark create + delete
    assert_csrf_rejected(
        &app,
        bob,
        "POST",
        &format!("/api/v1/read/works/{work}/bookmarks"),
        Some(bookmark_body.clone()),
        "bookmark create",
    )
    .await;
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_bookmarks WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        0,
        "rejected CSRF bookmark create must not write a row"
    );
    let bookmark = bob
        .post(
            &format!("/api/v1/read/works/{work}/bookmarks"),
            Some(bookmark_body),
        )
        .await;
    assert_eq!(
        bookmark.status,
        StatusCode::OK,
        "valid bookmark create: {} {}",
        bookmark.status,
        bookmark.text()
    );
    let bookmark_id = bookmark.json_value()["id"].as_i64().expect("bookmark id");
    let bookmark_del_path = format!("/api/v1/read/bookmarks/{bookmark_id}");
    assert_csrf_rejected(
        &app,
        bob,
        "DELETE",
        &bookmark_del_path,
        None,
        "bookmark delete",
    )
    .await;
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_bookmarks WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        1,
        "rejected CSRF bookmark delete must keep the bookmark"
    );
    let deleted = bob.delete(&bookmark_del_path).await;
    assert_eq!(
        deleted.status,
        StatusCode::OK,
        "valid bookmark delete: {} {}",
        deleted.status,
        deleted.text()
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_bookmarks WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        0
    );

    // annotation create + patch + delete
    assert_csrf_rejected(
        &app,
        bob,
        "POST",
        &format!("/api/v1/read/works/{work}/annotations"),
        Some(annotation_body.clone()),
        "annotation create",
    )
    .await;
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_annotations WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        0,
        "rejected CSRF annotation create must not write a row"
    );
    let annotation = bob
        .post(
            &format!("/api/v1/read/works/{work}/annotations"),
            Some(annotation_body),
        )
        .await;
    assert_eq!(
        annotation.status,
        StatusCode::OK,
        "valid annotation create: {} {}",
        annotation.status,
        annotation.text()
    );
    let annotation_id = annotation.json_value()["id"]
        .as_i64()
        .expect("annotation id");
    let annotation_path = format!("/api/v1/read/annotations/{annotation_id}");
    let patch_body = json!({"note": "updated-note"});
    assert_csrf_rejected(
        &app,
        bob,
        "PATCH",
        &annotation_path,
        Some(patch_body.clone()),
        "annotation update",
    )
    .await;
    let stored_note: String = sqlx::query_scalar("SELECT note FROM read_annotations WHERE id = ?1")
        .bind(annotation_id)
        .fetch_one(app.state.db.library())
        .await
        .expect("annotation note");
    assert_eq!(
        stored_note, "csrf-note",
        "rejected CSRF annotation update must not change the note"
    );
    let patched = bob.patch(&annotation_path, Some(patch_body)).await;
    assert_eq!(
        patched.status,
        StatusCode::OK,
        "valid annotation update: {} {}",
        patched.status,
        patched.text()
    );
    let stored_note: String = sqlx::query_scalar("SELECT note FROM read_annotations WHERE id = ?1")
        .bind(annotation_id)
        .fetch_one(app.state.db.library())
        .await
        .expect("annotation note");
    assert_eq!(stored_note, "updated-note");
    assert_csrf_rejected(
        &app,
        bob,
        "DELETE",
        &annotation_path,
        None,
        "annotation delete",
    )
    .await;
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_annotations WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        1,
        "rejected CSRF annotation delete must keep the annotation"
    );
    let deleted = bob.delete(&annotation_path).await;
    assert_eq!(
        deleted.status,
        StatusCode::OK,
        "valid annotation delete: {} {}",
        deleted.status,
        deleted.text()
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_annotations WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        0
    );

    // ================= Translation prefs + jobs =================
    let prefs_before: Value = bob.get("/api/v1/read/translations/prefs").await.json();
    let prefs_body = json!({"target_language": "fr"});
    assert_csrf_rejected(
        &app,
        bob,
        "PUT",
        "/api/v1/read/translations/prefs",
        Some(prefs_body.clone()),
        "translation prefs update",
    )
    .await;
    let prefs_after_rejected: Value = bob.get("/api/v1/read/translations/prefs").await.json();
    assert_eq!(
        prefs_before, prefs_after_rejected,
        "rejected CSRF translation prefs update must not change preferences"
    );
    let prefs_ok = bob
        .put("/api/v1/read/translations/prefs", Some(prefs_body))
        .await;
    assert_eq!(
        prefs_ok.status,
        StatusCode::OK,
        "valid translation prefs update: {} {}",
        prefs_ok.status,
        prefs_ok.text()
    );
    assert_eq!(prefs_ok.json_value()["target_language"], "fr");

    // Configure a loopback endpoint explicitly (accepted as an operator
    // endpoint or rejected by validation; both keep the job-creation check
    // below deterministic — no external network is ever contacted).
    let endpoint_put = bob
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({
                "provider": "openai",
                "endpoint": "http://127.0.0.1:9/v1",
                "target_language": "fr",
            })),
        )
        .await;
    let endpoint_accepted = endpoint_put.status == StatusCode::OK;

    // The fixture manga work is fixed-page; a translation job targets cached
    // reflowable chapters, so seed one chapter for the job-creation CSRF check.
    let now = vundabar_server::db::now_ms();
    sqlx::query(
        "INSERT OR IGNORE INTO read_chapters (work_id, chapter_idx, title, word_count) VALUES (?1, 0, 'Chapter One', 2)",
    )
    .bind(work)
    .execute(app.state.db.library())
    .await
    .expect("seed read_chapters row");
    sqlx::query(
        "INSERT OR IGNORE INTO chapter_cache (work_id, chapter_idx, title, content_html, content_hash, word_count, created_at, updated_at)
         VALUES (?1, 0, 'Chapter One', '<p>Hello world.</p>', 'hash-csrf', 2, ?2, ?2)",
    )
    .bind(work)
    .bind(now)
    .execute(app.state.db.media())
    .await
    .expect("seed chapter_cache row");

    let job_body =
        json!({"work_id": work, "chapter_idx": 0, "target_language": "fr", "provider": "openai"});
    assert_csrf_rejected(
        &app,
        bob,
        "POST",
        "/api/v1/read/translations/jobs",
        Some(job_body.clone()),
        "translation job create",
    )
    .await;
    assert_eq!(
        count1(
            &app,
            "SELECT count(*) FROM translation_jobs WHERE account_id = ?1",
            fx.bob_id
        )
        .await,
        0,
        "rejected CSRF translation job create must not insert a job"
    );
    let job = bob
        .post("/api/v1/read/translations/jobs", Some(job_body))
        .await;
    assert_ne!(
        job.status,
        StatusCode::UNAUTHORIZED,
        "valid CSRF translation job create must not be rejected as CSRF: {}",
        job.text()
    );
    assert_ne!(
        job.error_code().as_deref(),
        Some("invalid_csrf"),
        "valid CSRF translation job create must pass the CSRF guard"
    );
    if job.status.is_success() {
        assert_eq!(
            count1(
                &app,
                "SELECT count(*) FROM translation_jobs WHERE account_id = ?1",
                fx.bob_id
            )
            .await,
            1,
            "valid CSRF translation job create must persist a job"
        );
    } else {
        assert!(
            job.status.is_client_error(),
            "translation job create with valid CSRF must be 2xx or a typed 4xx, got {}: {}",
            job.status,
            job.text()
        );
        assert_not_html(&job, "translation job create");
        assert!(
            !endpoint_accepted,
            "job creation must succeed once a provider endpoint was accepted: {}",
            job.text()
        );
        eprintln!(
            "security_csrf_spaces: translation job creation returned {} (provider endpoint rejected by validation); CSRF guard itself passed",
            job.status
        );
    }

    // ================= AO3 session handoff + logout =================
    let handoff_body = json!({"cookies": [{"name": "_otwarchive_session", "value": "csrf-sentinel-cookie-value"}]});
    assert_csrf_rejected(
        &app,
        bob,
        "POST",
        "/api/v1/read/ao3/session/handoff",
        Some(handoff_body.clone()),
        "AO3 handoff",
    )
    .await;
    assert_eq!(
        count1(
            &app,
            "SELECT count(*) FROM ao3_sessions WHERE account_id = ?1",
            fx.bob_id
        )
        .await,
        0,
        "rejected CSRF AO3 handoff must not store a session"
    );
    let handoff = bob
        .post("/api/v1/read/ao3/session/handoff", Some(handoff_body))
        .await;
    assert_eq!(
        handoff.status,
        StatusCode::OK,
        "valid AO3 handoff: {} {}",
        handoff.status,
        handoff.text()
    );
    assert_eq!(
        count1(
            &app,
            "SELECT count(*) FROM ao3_sessions WHERE account_id = ?1",
            fx.bob_id
        )
        .await,
        1,
        "valid AO3 handoff must store an encrypted session row"
    );
    assert_csrf_rejected(
        &app,
        bob,
        "DELETE",
        "/api/v1/read/ao3/session",
        None,
        "AO3 logout",
    )
    .await;
    assert_eq!(
        count1(
            &app,
            "SELECT count(*) FROM ao3_sessions WHERE account_id = ?1",
            fx.bob_id
        )
        .await,
        1,
        "rejected CSRF AO3 logout must keep the session row"
    );
    let ao3_logout = bob.delete("/api/v1/read/ao3/session").await;
    assert_eq!(
        ao3_logout.status,
        StatusCode::OK,
        "valid AO3 logout: {} {}",
        ao3_logout.status,
        ao3_logout.text()
    );
    assert_eq!(
        count1(
            &app,
            "SELECT count(*) FROM ao3_sessions WHERE account_id = ?1",
            fx.bob_id
        )
        .await,
        0,
        "valid AO3 logout must clear the stored session"
    );

    app.shutdown().await;
}
