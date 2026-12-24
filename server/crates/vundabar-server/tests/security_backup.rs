//! W5-C1 security & privacy regression suite — backup export/download/restore.
//!
//! Backups are SQLite snapshots under `<data_dir>/backups`. The download and
//! restore handlers must only ever resolve server-generated `[A-Za-z0-9._-]+.db`
//! names inside that directory: traversal (`../`, percent-encoded, absolute,
//! backslash), symlink escapes and foreign extensions are rejected without
//! exposing any outside file. Restore is a validated dry-run unless `confirm`
//! is explicitly `true`, and a rejected restore leaves accounts untouched.
//!
//! Admin RBAC/CSRF for the backup routes themselves is covered in
//! `security_admin.rs` and `security_admin_ops.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use axum::http::StatusCode;
use security_support::common::TestApp;
use security_support::*;
use serde_json::json;

async fn scalar_i64(app: &TestApp, sql: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_one(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("scalar query `{sql}`: {err}"))
}

#[tokio::test]
async fn backup_paths_are_confined_and_restore_requires_confirmation() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;

    let export = admin.post("/api/v1/admin/backup/export", Some(json!({}))).await;
    assert_eq!(export.status, StatusCode::OK, "export: {}", export.text());
    let backup_name = export.json_value()["backup"]["file_name"]
        .as_str()
        .expect("backup file name")
        .to_owned();
    assert!(backup_name.starts_with("library-"), "server-generated name: {backup_name}");

    // An outside file with a unique marker: no traversal request may expose it.
    let marker = "OUTSIDE_BACKUP_SECRET_MARKER_7f3a";
    let outside = app.dir.path().join("outside-secret.txt");
    std::fs::write(&outside, marker).expect("write outside secret");
    let backups_dir = app.state.config.data_dir.join("backups");
    std::fs::create_dir_all(&backups_dir).expect("create backups dir");

    // --- Download traversal variants: 400/404 envelopes, never the marker. ---
    let traversal_paths = [
        "/api/v1/admin/backup/download/..%2f..%2foutside-secret.txt",
        "/api/v1/admin/backup/download/%2e%2e%2f%2e%2e%2foutside-secret.txt",
        "/api/v1/admin/backup/download/..%2f..%2f..%2f..%2fetc%2fpasswd",
        "/api/v1/admin/backup/download/%2fetc%2fpasswd",
        "/api/v1/admin/backup/download/..",
        "/api/v1/admin/backup/download/library-..%2f..%2foutside-secret.db",
        "/api/v1/admin/backup/download/../outside-secret.txt",
        "/api/v1/admin/backup/download/..%5c..%5coutside-secret.txt",
        "/api/v1/admin/backup/download/library-evil.db",
    ];
    for path in traversal_paths {
        let response = raw_request(
            &app,
            "GET",
            path,
            &[("cookie", &admin.cookies)],
            None,
        )
        .await;
        assert!(
            response.status == StatusCode::BAD_REQUEST || response.status == StatusCode::NOT_FOUND,
            "traversal download `{path}` must be 400/404, got {} ({})",
            response.status,
            response.text().chars().take(120).collect::<String>()
        );
        assert!(
            !response.text().contains(marker),
            "traversal download `{path}` leaked the outside file"
        );
        assert!(
            !response.body.starts_with(b"root:"),
            "traversal download `{path}` leaked /etc/passwd"
        );
        assert_not_html(&response, &format!("traversal download {path}"));
    }

    // --- Symlink inside the backups directory must not escape. ---
    let link = backups_dir.join("library-link.db");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&outside, &link).expect("symlink backup escape");
    let linked = raw_request(
        &app,
        "GET",
        "/api/v1/admin/backup/download/library-link.db",
        &[("cookie", &admin.cookies)],
        None,
    )
    .await;
    assert!(
        linked.status == StatusCode::NOT_FOUND || linked.status == StatusCode::BAD_REQUEST,
        "symlink escape in backups dir must be rejected, got {}",
        linked.status
    );
    assert!(
        !linked.text().contains(marker),
        "symlink escape must never expose the outside file"
    );

    // --- Restore: traversal file names rejected; `confirm` is required. ---
    let accounts_before = scalar_i64(&app, "SELECT count(*) FROM accounts").await;
    for file_name in [
        "../outside-secret.txt",
        "../../etc/passwd",
        "..%2f..%2foutside-secret.txt",
        "/etc/passwd",
        "library-link.db",
        "not-a-backup.txt",
        ".hidden.db",
    ] {
        let response = admin
            .post(
                "/api/v1/admin/backup/restore",
                Some(json!({"file_name": file_name, "confirm": true})),
            )
            .await;
        assert!(
            response.status == StatusCode::BAD_REQUEST
                || response.status == StatusCode::NOT_FOUND
                || response.status == StatusCode::UNPROCESSABLE_ENTITY,
            "restore file_name `{file_name}` must be rejected, got {} ({})",
            response.status,
            response.text()
        );
        assert!(
            !response.text().contains(marker),
            "restore response leaked outside content for `{file_name}`"
        );
    }
    assert_eq!(
        scalar_i64(&app, "SELECT count(*) FROM accounts").await,
        accounts_before,
        "rejected restore attempts must not modify accounts"
    );
    // `confirm: false` (and omitted) is a validated dry-run only.
    let dry = admin
        .post(
            "/api/v1/admin/backup/restore",
            Some(json!({"file_name": backup_name, "confirm": false})),
        )
        .await;
    assert_eq!(dry.status, StatusCode::OK, "dry-run restore: {}", dry.text());
    assert_eq!(dry.json_value()["restored"], false);
    assert_eq!(
        scalar_i64(&app, "SELECT count(*) FROM accounts").await,
        accounts_before,
        "confirm=false restore must not modify accounts"
    );

    // Download remains confined to the server-generated name.
    let ok = admin
        .get(&format!("/api/v1/admin/backup/download/{backup_name}"))
        .await;
    assert_eq!(ok.status, StatusCode::OK);
    assert!(ok.body.starts_with(b"SQLite format 3\0"));

    app.shutdown().await;
}
