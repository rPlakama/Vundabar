//! W5-C1 security & privacy regression suite — admin operations.
//!
//! Every admin mutation family rejects missing/mismatched/forged CSRF tokens
//! with `401 invalid_csrf` and **no side effects** (accounts, libraries,
//! sessions, API keys, activity, tasks, backups, settings and old activity
//! rows are all byte-for-byte unchanged); valid CSRF / admin-scope Bearer
//! succeeds. The valid-CSRF CRUD happy path lives in `security_admin_crud.rs`.
//!
//! Activity secret-freeness + pagination/filtering lives in
//! `security_secrets.rs`; backup path confinement in `security_backup.rs`.
//! Watch/Read CSRF families are in `security_watch.rs` / `security_read.rs`;
//! auth + collections CSRF are in `security_csrf.rs`.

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

async fn insert_old_activity(app: &TestApp, kind: &str, days_old: i64) -> i64 {
    let now = vundabar_server::db::now_ms();
    let created_at = now - days_old * 86_400_000;
    let result = sqlx::query(
        "INSERT INTO activity_log (kind, level, message, created_at) VALUES (?1, 'info', 'old fixture activity entry', ?2)",
    )
    .bind(kind)
    .bind(created_at)
    .execute(app.state.db.library())
    .await;
    match result {
        Ok(done) => done.last_insert_rowid(),
        Err(err) => panic!("insert old activity: {err}"),
    }
}

async fn scalar_i64(app: &TestApp, sql: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_one(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("scalar query `{sql}`: {err}"))
}

/// Full observable admin-mutation state snapshot used to prove rejected CSRF
/// attempts changed nothing.
async fn admin_state_snapshot(app: &TestApp, admin: &TestClient, watch_lib_id: i64) -> Value {
    let backups: Vec<Value> = admin.get("/api/v1/admin/backup").await.json();
    let settings: Value = admin.get("/api/v1/admin/settings").await.json();
    let tasks: Vec<Value> = admin.get("/api/v1/admin/tasks").await.json();
    let task1 = tasks
        .iter()
        .find(|task| task["id"] == 1)
        .cloned()
        .unwrap_or(Value::Null);
    let bob_disabled: i64 =
        sqlx::query_scalar("SELECT disabled FROM accounts WHERE username = 'bob'")
            .fetch_one(app.state.db.library())
            .await
            .unwrap_or(-1);
    json!({
        "accounts": scalar_i64(app, "SELECT count(*) FROM accounts").await,
        "libraries": scalar_i64(app, "SELECT count(*) FROM libraries").await,
        "sessions": scalar_i64(app, "SELECT count(*) FROM sessions").await,
        "api_keys": scalar_i64(app, "SELECT count(*) FROM api_keys").await,
        "task_runs": scalar_i64(app, "SELECT count(*) FROM task_runs").await,
        "activity": scalar_i64(app, "SELECT count(*) FROM activity_log").await,
        "old_activity": scalar_i64(app, "SELECT count(*) FROM activity_log WHERE kind = 'test.old_activity'").await,
        "scan_snapshots": app.state.jobs.scans().len() as i64,
        "watch_lib_exists": scalar_i64(app, &format!("SELECT count(*) FROM libraries WHERE id = {watch_lib_id}")).await,
        "bob_disabled": bob_disabled,
        "backup_names": backups.iter().filter_map(|b| b["file_name"].as_str()).collect::<Vec<_>>(),
        "settings": settings,
        "task1": task1,
    })
}

#[tokio::test]
async fn admin_mutations_reject_bad_csrf_without_side_effects() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let admin_id = admin.get("/api/v1/auth/me").await.json_value()["account"]["id"]
        .as_i64()
        .expect("admin id");

    // Seed state: a Watch library (through the admin API), bob, an extra admin
    // session, an API key, a backup, and an old activity row for prune checks.
    let lib = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({
                "name": "CSRF Watch",
                "space": "watch",
                "kind": "films",
                "root_path": watch_library_root(),
            })),
        )
        .await;
    assert_eq!(lib.status, StatusCode::OK, "seed library: {}", lib.text());
    let watch_lib_id = lib.json_value()["id"].as_i64().expect("watch lib id");
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let _ = admin_id;

    let admin2 = app.login("admin", "password123").await;
    let own_sessions = admin.get("/api/v1/auth/sessions").await.json_value();
    let other_session_id = own_sessions
        .as_array()
        .expect("sessions array")
        .iter()
        .find(|session| session["current"] == false)
        .and_then(|session| session["id"].as_i64())
        .expect("second admin session");
    let (key_id, key_token) = create_api_key(&admin, "csrf-probe-key", &["read:watch"]).await;
    let key_bearer = app.client().with_bearer(&key_token);

    let export = admin
        .post("/api/v1/admin/backup/export", Some(json!({})))
        .await;
    assert_eq!(
        export.status,
        StatusCode::OK,
        "seed backup export: {}",
        export.text()
    );
    let backup_name = export.json_value()["backup"]["file_name"]
        .as_str()
        .expect("backup file name")
        .to_owned();
    let old_activity_id = insert_old_activity(&app, "test.old_activity", 120).await;

    // Optional metadata queue: exercise approve/reject CSRF only when mounted.
    let mut metadata_routes: Vec<(&'static str, String, Option<Value>)> = Vec::new();
    let queue_probe = admin.get("/api/v1/admin/metadata/queue").await;
    let mut queue_id: Option<i64> = None;
    if queue_probe.status == StatusCode::OK {
        let read_lib_id = app
            .insert_library("CSRF Read", "read", "novels", &read_novels_root())
            .await;
        let work_id = insert_read_work(&app, read_lib_id, "CSRF Review Work").await;
        let now = vundabar_server::db::now_ms();
        let inserted = sqlx::query(
            "INSERT INTO metadata_review_queue (work_id, provider, provider_id, candidate_json, status, created_at)
             VALUES (?1, 'openlibrary', 'OL-CSRF-1', '{\"title\":\"Candidate\"}', 'pending', ?2)",
        )
        .bind(work_id)
        .bind(now)
        .execute(app.state.db.library())
        .await;
        if let Ok(done) = inserted {
            let qid = done.last_insert_rowid();
            queue_id = Some(qid);
            metadata_routes.push((
                "metadata approve",
                format!("/api/v1/admin/metadata/queue/{qid}/approve"),
                Some(json!({})),
            ));
            metadata_routes.push((
                "metadata reject",
                format!("/api/v1/admin/metadata/queue/{qid}/reject"),
                Some(json!({})),
            ));
        }
    }

    // --- Every admin mutation family, rejected via all CSRF variants. ---
    let mut mutations: Vec<(&'static str, &'static str, String, Option<Value>)> = vec![
        (
            "library create",
            "POST",
            "/api/v1/admin/libraries".to_owned(),
            Some(json!({
                "name": "CSRF New Library",
                "space": "watch",
                "kind": "films",
                "root_path": watch_library_root(),
            })),
        ),
        (
            "library update",
            "PATCH",
            format!("/api/v1/admin/libraries/{watch_lib_id}"),
            Some(json!({
                "name": "CSRF Renamed Library",
                "space": "watch",
                "kind": "films",
                "root_path": watch_library_root(),
            })),
        ),
        (
            "library delete",
            "DELETE",
            format!("/api/v1/admin/libraries/{watch_lib_id}"),
            None,
        ),
        (
            "library scan",
            "POST",
            format!("/api/v1/admin/libraries/{watch_lib_id}/scan"),
            None,
        ),
        (
            "scan all",
            "POST",
            "/api/v1/admin/scan".to_owned(),
            Some(json!({"library_id": watch_lib_id})),
        ),
        (
            "scan cancel",
            "POST",
            "/api/v1/admin/scan/cancel".to_owned(),
            Some(json!({})),
        ),
        (
            "user create",
            "POST",
            "/api/v1/admin/users".to_owned(),
            Some(
                json!({"username": "csrf-new-user", "password": "csrfpassword1", "role": "member"}),
            ),
        ),
        (
            "user update",
            "PATCH",
            format!("/api/v1/admin/users/{bob_id}"),
            Some(json!({"disabled": true})),
        ),
        (
            "user delete",
            "DELETE",
            format!("/api/v1/admin/users/{bob_id}"),
            None,
        ),
        (
            "session delete",
            "DELETE",
            format!("/api/v1/admin/sessions/{other_session_id}"),
            None,
        ),
        (
            "api key delete",
            "DELETE",
            format!("/api/v1/admin/api-keys/{key_id}"),
            None,
        ),
        (
            "task update",
            "PATCH",
            "/api/v1/admin/tasks/1".to_owned(),
            Some(json!({"enabled": true, "interval_secs": 7200})),
        ),
        (
            "task run",
            "POST",
            "/api/v1/admin/tasks/1/run".to_owned(),
            None,
        ),
        (
            "task cancel",
            "POST",
            "/api/v1/admin/tasks/1/cancel".to_owned(),
            None,
        ),
        (
            "activity prune",
            "POST",
            "/api/v1/admin/activity/prune".to_owned(),
            Some(json!({"retention_days": 1})),
        ),
        (
            "settings update",
            "PUT",
            "/api/v1/admin/settings".to_owned(),
            Some(json!({"backup_retention": 3})),
        ),
        (
            "backup export",
            "POST",
            "/api/v1/admin/backup/export".to_owned(),
            Some(json!({})),
        ),
        (
            "backup restore",
            "POST",
            "/api/v1/admin/backup/restore".to_owned(),
            Some(json!({"file_name": backup_name, "confirm": true})),
        ),
    ];
    for (label, path, body) in metadata_routes {
        mutations.push((label, "POST", path, body));
    }

    let before = admin_state_snapshot(&app, &admin, watch_lib_id).await;
    for (label, method, path, body) in &mutations {
        assert_csrf_rejected(
            &app,
            &admin,
            method,
            path,
            body.clone(),
            &format!("admin {label}"),
        )
        .await;
    }
    let after = admin_state_snapshot(&app, &admin, watch_lib_id).await;
    assert_eq!(
        before, after,
        "rejected admin CSRF attempts must not change any observable state"
    );

    // Independent checks for the most sensitive invariants.
    assert_eq!(
        admin2.get("/api/v1/auth/me").await.status,
        StatusCode::OK,
        "rejected admin session revoke must keep the target session"
    );
    assert_eq!(
        key_bearer.get("/api/v1/auth/me").await.status,
        StatusCode::OK,
        "rejected admin API-key revoke must keep the key valid"
    );
    assert_eq!(
        app.client()
            .post(
                "/api/v1/auth/login",
                Some(json!({"username": "bob", "password": "bobpassword1"})),
            )
            .await
            .status,
        StatusCode::OK,
        "rejected user disable/delete must keep bob able to log in"
    );
    let old_rows: i64 = sqlx::query_scalar("SELECT count(*) FROM activity_log WHERE id = ?1")
        .bind(old_activity_id)
        .fetch_one(app.state.db.library())
        .await
        .expect("old activity count");
    assert_eq!(
        old_rows, 1,
        "rejected prune must not remove the old activity row"
    );
    let scans = app.state.jobs.scans();
    assert!(
        scans.iter().all(|scan| scan.done),
        "rejected scan triggers must not start a running scan: {scans:?}"
    );
    assert!(
        scans.is_empty(),
        "rejected scan triggers must not create scan snapshots: {scans:?}"
    );
    if let Some(qid) = queue_id {
        let status: String =
            sqlx::query_scalar("SELECT status FROM metadata_review_queue WHERE id = ?1")
                .bind(qid)
                .fetch_one(app.state.db.library())
                .await
                .expect("queue status");
        assert_eq!(
            status, "pending",
            "rejected metadata approve/reject must leave the queue item pending"
        );
    }
    app.shutdown().await;
}
