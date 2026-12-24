//! Admin activity-log integration tests (W4-S3): LEFT JOIN usernames, keyset
//! pagination by id (top-level + `page.next_cursor`), kind/level filters
//! (including the Admin UI category filters like `admin`/`auth`/`backup`),
//! limit clamping, invalid cursor, retention pruning of `activity_log` +
//! `translation_audit`, and CSRF on prune.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;

use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use common::{TestApp, TestClient};
use serde_json::{Value, json};

fn lib_dir(app: &TestApp, name: &str) -> PathBuf {
    let dir = app.dir.path().join("media").join(name);
    std::fs::create_dir_all(&dir).expect("create library temp dir");
    dir
}

async fn create_library(
    admin: &TestClient,
    name: &str,
    space: &str,
    kind: &str,
    root: &Path,
) -> i64 {
    let response = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({
                "name": name,
                "space": space,
                "kind": kind,
                "root_path": root.to_string_lossy(),
            })),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    response.json::<Value>()["id"].as_i64().expect("library id")
}

#[tokio::test]
async fn activity_listing_filters_pagination_and_prune() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let now = app.state.now_ms();

    // Server-generated activity across kinds: admin.library_*, admin.user_*,
    // admin.settings_updated, auth.login.
    let lib_root = lib_dir(&app, "activity-lib");
    let lib_id = create_library(&admin, "Activity Lib", "watch", "films", &lib_root).await;
    let bob = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({"username": "bob", "password": "memberpass1", "role": "member"})),
        )
        .await;
    assert_eq!(bob.status, StatusCode::OK);
    let bob_id = bob.json::<Value>()["id"].as_i64().expect("bob id");
    let bob_client = app.login("bob", "memberpass1").await;
    let r = admin
        .put(
            "/api/v1/admin/settings",
            Some(json!({"backup_retention": 9})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = admin
        .delete(&format!("/api/v1/admin/libraries/{lib_id}"))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    // The auth.login entry resolves bob's username while the account still exists.
    let login: Value = admin
        .get("/api/v1/admin/activity?kind=auth.login&limit=10")
        .await
        .json();
    assert!(
        login["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .any(|entry| entry["username"] == "bob"),
        "auth.login entry joined to bob: {login}"
    );
    let r = admin.delete(&format!("/api/v1/admin/users/{bob_id}")).await;
    assert_eq!(r.status, StatusCode::OK);
    let _ = bob_client;

    // Synthetic rows for deterministic pagination/filter/prune checks.
    for index in 0..25 {
        let kind = if index % 2 == 0 {
            "test.alpha"
        } else {
            "test.beta"
        };
        let level = if index % 5 == 0 { "warn" } else { "info" };
        sqlx::query(
            "INSERT INTO activity_log (kind, level, message, account_id, library_id, created_at)
             VALUES (?1, ?2, ?3, NULL, NULL, ?4)",
        )
        .bind(kind)
        .bind(level)
        .bind(format!("synthetic entry {index}"))
        .bind(now - 10_000 + index * 10)
        .execute(app.state.db.library())
        .await
        .expect("insert synthetic activity");
    }
    // Old rows that retention pruning must remove (activity + translation audit).
    let old_ts = now - 200 * 86_400_000;
    sqlx::query(
        "INSERT INTO activity_log (kind, level, message, account_id, library_id, created_at)
         VALUES ('test.old', 'info', 'ancient entry', NULL, NULL, ?1)",
    )
    .bind(old_ts)
    .execute(app.state.db.library())
    .await
    .expect("insert old activity");
    sqlx::query(
        "INSERT INTO translation_audit (account_id, work_id, chapter_idx, provider, target_language, chars, cached, status, created_at)
         VALUES (NULL, NULL, NULL, 'test-provider', 'en', 42, 0, 'ok', ?1)",
    )
    .bind(old_ts)
    .execute(app.state.db.library())
    .await
    .expect("insert old translation audit");

    let total_rows: i64 = sqlx::query_scalar("SELECT count(*) FROM activity_log")
        .fetch_one(app.state.db.library())
        .await
        .expect("count activity");
    assert!(total_rows >= 30, "total rows: {total_rows}");

    // Default page: limit 20, newest first, top-level + page next_cursor agree.
    let first: Value = admin.get("/api/v1/admin/activity").await.json();
    let entries = first["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 20);
    assert_eq!(first["page"]["limit"], 20);
    assert_eq!(first["page"]["total"], total_rows);
    let first_cursor = first["next_cursor"]
        .as_str()
        .expect("next_cursor")
        .to_owned();
    assert_eq!(first["page"]["next_cursor"], first_cursor.as_str());
    let first_ids: Vec<i64> = entries
        .iter()
        .map(|e| e["id"].as_i64().expect("id"))
        .collect();
    assert!(
        first_ids.windows(2).all(|pair| pair[0] > pair[1]),
        "id DESC"
    );
    assert_eq!(first_ids[0], total_rows, "newest entry first");
    // LEFT JOIN accounts resolves usernames (admin.* entry filtered by kind).
    let admin_entry: Value = admin
        .get("/api/v1/admin/activity?kind=admin.user_created&limit=10")
        .await
        .json();
    let admin_entries = admin_entry["entries"].as_array().expect("entries");
    assert_eq!(admin_entries.len(), 1);
    assert_eq!(admin_entries[0]["username"], "admin");
    assert_eq!(admin_entries[0]["kind"], "admin.user_created");
    assert!(
        admin_entries[0]["account_id"].as_i64().is_some(),
        "actor account id present: {admin_entries:?}"
    );

    // Keyset paginate through everything with limit=7: unique, descending,
    // cursor excludes the previous page, total matches when exhausted.
    let mut collected: Vec<i64> = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let path = match &cursor {
            Some(cursor) => format!("/api/v1/admin/activity?limit=7&cursor={cursor}"),
            None => "/api/v1/admin/activity?limit=7".to_owned(),
        };
        let page: Value = admin.get(&path).await.json();
        assert_eq!(page["page"]["limit"], 7);
        assert_eq!(page["page"]["total"], total_rows);
        let page_entries = page["entries"].as_array().expect("entries");
        assert!(page_entries.len() <= 7);
        for entry in page_entries {
            collected.push(entry["id"].as_i64().expect("id"));
        }
        cursor = page["next_cursor"].as_str().map(str::to_owned);
        assert_eq!(
            page["page"]["next_cursor"].as_str().map(str::to_owned),
            cursor,
            "top-level and page cursors agree"
        );
        pages += 1;
        if cursor.is_none() {
            break;
        }
        assert!(pages < 20, "pagination must terminate");
    }
    assert_eq!(collected.len() as i64, total_rows);
    assert!(
        collected.windows(2).all(|pair| pair[0] > pair[1]),
        "strictly descending"
    );
    let mut unique = collected.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), collected.len(), "no duplicates across pages");
    assert!(pages >= 4);

    // Level filter (exact) + kind filter (exact OR contains) + combined.
    let warns: Value = admin
        .get("/api/v1/admin/activity?level=warn&limit=100")
        .await
        .json();
    let warn_entries = warns["entries"].as_array().expect("entries");
    assert_eq!(warn_entries.len(), 5, "5 synthetic warn rows");
    assert!(warn_entries.iter().all(|entry| entry["level"] == "warn"));
    assert_eq!(warns["page"]["total"], 5);
    let alpha: Value = admin
        .get("/api/v1/admin/activity?kind=test.alpha&limit=100")
        .await
        .json();
    let alpha_entries = alpha["entries"].as_array().expect("entries");
    assert_eq!(alpha_entries.len(), 13);
    assert!(
        alpha_entries
            .iter()
            .all(|entry| entry["kind"] == "test.alpha")
    );
    assert_eq!(alpha["page"]["total"], 13);
    let alpha_warn: Value = admin
        .get("/api/v1/admin/activity?kind=test.alpha&level=warn&limit=100")
        .await
        .json();
    assert_eq!(alpha_warn["entries"].as_array().expect("entries").len(), 3);
    let beta: Value = admin
        .get("/api/v1/admin/activity?kind=test.beta&limit=100")
        .await
        .json();
    assert_eq!(beta["entries"].as_array().expect("entries").len(), 12);

    // Category filters from the Admin UI: `admin` (all admin.*), `admin.user`
    // (admin.user_created + admin.user_deleted), `auth` (auth.*), `backup`.
    let admin_cat: Value = admin
        .get("/api/v1/admin/activity?kind=admin&limit=100")
        .await
        .json();
    let admin_entries = admin_cat["entries"].as_array().expect("entries");
    assert_eq!(
        admin_entries.len(),
        5,
        "admin.* entries: {:?}",
        admin_entries
            .iter()
            .map(|e| e["kind"].clone())
            .collect::<Vec<_>>()
    );
    assert!(
        admin_entries
            .iter()
            .all(|entry| entry["kind"].as_str().unwrap_or("").starts_with("admin."))
    );
    let user_cat: Value = admin
        .get("/api/v1/admin/activity?kind=admin.user&limit=100")
        .await
        .json();
    let user_entries = user_cat["entries"].as_array().expect("entries");
    assert_eq!(user_entries.len(), 2);
    assert!(user_entries.iter().all(|entry| matches!(
        entry["kind"].as_str(),
        Some("admin.user_created" | "admin.user_deleted")
    )));
    let auth_cat: Value = admin
        .get("/api/v1/admin/activity?kind=auth&limit=100")
        .await
        .json();
    assert!(
        auth_cat["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .all(|entry| entry["kind"].as_str().unwrap_or("").starts_with("auth."))
    );
    let backup_cat: Value = admin
        .get("/api/v1/admin/activity?kind=backup&limit=100")
        .await
        .json();
    assert_eq!(backup_cat["entries"].as_array().expect("entries").len(), 0);

    // Limit clamping + invalid cursor.
    let clamped: Value = admin.get("/api/v1/admin/activity?limit=1000").await.json();
    assert_eq!(clamped["page"]["limit"], 100);
    assert_eq!(
        clamped["entries"].as_array().expect("entries").len(),
        usize::try_from(total_rows).expect("row count fits usize")
    );
    let zero: Value = admin.get("/api/v1/admin/activity?limit=0").await.json();
    assert_eq!(zero["page"]["limit"], 1);
    assert_eq!(zero["entries"].as_array().expect("entries").len(), 1);
    assert_eq!(
        zero["next_cursor"],
        zero["entries"][0]["id"].as_i64().expect("id").to_string()
    );
    let bad: Value = admin
        .get("/api/v1/admin/activity?cursor=not-a-number")
        .await
        .json();
    assert_eq!(bad["error"]["code"], "bad_request");

    // Prune: CSRF required; validation; removes old activity + translation audit.
    let r = admin
        .without_csrf()
        .post(
            "/api/v1/admin/activity/prune",
            Some(json!({"retention_days": 90})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));
    for bad_days in [0, -5, 4000] {
        let r = admin
            .post(
                "/api/v1/admin/activity/prune",
                Some(json!({"retention_days": bad_days})),
            )
            .await;
        assert_eq!(
            r.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "retention {bad_days}"
        );
    }
    let r = admin
        .post(
            "/api/v1/admin/activity/prune",
            Some(json!({"retention_days": 90})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let pruned: Value = r.json();
    assert_eq!(pruned["ok"], true);
    assert_eq!(pruned["retention_days"], 90);
    assert_eq!(pruned["pruned"], 1, "only the 200-day-old activity row");
    assert_eq!(pruned["translation_audit_pruned"], 1);
    let old: Value = admin
        .get("/api/v1/admin/activity?kind=test.old&limit=10")
        .await
        .json();
    assert_eq!(old["entries"].as_array().expect("entries").len(), 0);
    let recent: Value = admin
        .get("/api/v1/admin/activity?kind=test.alpha&limit=100")
        .await
        .json();
    assert_eq!(recent["entries"].as_array().expect("entries").len(), 13);
    let audit_left: i64 = sqlx::query_scalar("SELECT count(*) FROM translation_audit")
        .fetch_one(app.state.db.library())
        .await
        .expect("count translation_audit");
    assert_eq!(audit_left, 0);
    let new_total: i64 = sqlx::query_scalar("SELECT count(*) FROM activity_log")
        .fetch_one(app.state.db.library())
        .await
        .expect("count activity");
    assert_eq!(
        new_total, total_rows,
        "one old row removed, one prune log added"
    );

    // Bodyless prune uses the settings default retention (90 days).
    let r = admin.post("/api/v1/admin/activity/prune", None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let body: Value = r.json();
    assert_eq!(body["ok"], true);
    assert_eq!(body["retention_days"], 90);
    assert_eq!(body["pruned"], 0);
    let prune_log: Value = admin
        .get("/api/v1/admin/activity?kind=admin.activity_pruned&limit=10")
        .await
        .json();
    assert_eq!(prune_log["entries"].as_array().expect("entries").len(), 2);
    assert_eq!(prune_log["entries"][0]["username"], "admin");
    app.shutdown().await;
}
