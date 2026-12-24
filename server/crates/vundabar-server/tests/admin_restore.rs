//! Admin backup restore integration tests (W4-S3): dry-run validation with no
//! state change, confirm import transactionally reverting branding/retention,
//! restoring passwords/grants and re-inserting deleted users while keeping the
//! current admin session + non-backup accounts/libraries; rejection of
//! traversal/bad names, symlink escapes, corrupt files, missing tables/columns
//! and invalid backup rows (all typed 422s with no server path / SQL leaks).

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;

use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use common::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

const SQLITE_HEADER: &[u8] = b"SQLite format 3\0";

fn backups_dir(app: &TestApp) -> PathBuf {
    app.state.config.data_dir.join("backups")
}

fn lib_dir(app: &TestApp, name: &str) -> PathBuf {
    let dir = app.dir.path().join("media").join(name);
    std::fs::create_dir_all(&dir).expect("create library temp dir");
    dir
}

fn details(response: &TestResponse) -> Value {
    let body: Value = response.json();
    body.pointer("/error/details")
        .cloned()
        .unwrap_or(Value::Null)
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

async fn create_user(
    admin: &TestClient,
    username: &str,
    password: &str,
    library_ids: Value,
) -> i64 {
    let response = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({
                "username": username,
                "password": password,
                "role": "member",
                "library_ids": library_ids,
            })),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    response.json::<Value>()["id"].as_i64().expect("user id")
}

async fn export_backup(admin: &TestClient) -> Value {
    let response = admin.post("/api/v1/admin/backup/export", None).await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "export: {} {}",
        response.status,
        response.text()
    );
    response.json()
}

async fn restore(admin: &TestClient, file_name: &str, confirm: bool) -> TestResponse {
    admin
        .post(
            "/api/v1/admin/backup/restore",
            Some(json!({"file_name": file_name, "confirm": confirm})),
        )
        .await
}

fn sorted_ids(ids: &[i64]) -> Vec<i64> {
    let mut sorted = ids.to_vec();
    sorted.sort_unstable();
    sorted
}

async fn users(admin: &TestClient) -> Vec<Value> {
    admin.get("/api/v1/admin/users").await.json()
}

fn user_by_name<'a>(users: &'a [Value], username: &str) -> &'a Value {
    users
        .iter()
        .find(|user| user["username"] == username)
        .unwrap_or_else(|| panic!("user '{username}' not found"))
}

fn library_names(_admin: &TestClient, libs: &[Value]) -> Vec<String> {
    libs.iter()
        .map(|lib| lib["name"].as_str().expect("library name").to_owned())
        .collect()
}

/// Create a plain SQLite database at `path` (rollback journal, not WAL) with
/// the given DDL/INSERT statements.
async fn make_sqlite(path: &Path, statements: &[&str]) {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("open temp sqlite");
    for statement in statements {
        sqlx::query(sqlx::AssertSqlSafe((*statement).to_owned()))
            .execute(&pool)
            .await
            .unwrap_or_else(|err| panic!("statement failed: {err}"));
    }
    pool.close().await;
}

const FULL_SCHEMA: [&str; 4] = [
    "CREATE TABLE accounts (id INTEGER PRIMARY KEY AUTOINCREMENT, username TEXT NOT NULL UNIQUE COLLATE NOCASE, password_hash TEXT NOT NULL, role TEXT NOT NULL, disabled INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL)",
    "CREATE TABLE libraries (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE COLLATE NOCASE, space TEXT NOT NULL, kind TEXT NOT NULL, root_path TEXT NOT NULL UNIQUE, options_json TEXT NOT NULL DEFAULT '{}', declarative INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL)",
    "CREATE TABLE account_library_access (account_id INTEGER NOT NULL, library_id INTEGER NOT NULL, PRIMARY KEY (account_id, library_id))",
    "CREATE TABLE server_settings (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL, updated_at INTEGER NOT NULL)",
];

#[tokio::test]
async fn backup_restore_dry_run_and_confirm_roundtrip() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let films_dir = lib_dir(&app, "films");
    let manga_dir = lib_dir(&app, "manga");
    let films_id = create_library(&admin, "Films", "watch", "films", &films_dir).await;
    let manga_id = create_library(&admin, "Manga", "read", "manga", &manga_dir).await;
    let bob_id = create_user(&admin, "bob", "memberpass1", json!([films_id, manga_id])).await;
    let dave_id = create_user(&admin, "dave", "davepass123", json!([films_id])).await;
    let r = admin
        .put(
            "/api/v1/admin/settings",
            Some(json!({
                "branding": {"title": "Backup Brand", "tagline": "snap", "accent": "#112233"},
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);

    // Snapshot: admin + bob + dave; Films + Manga; grants bob→2, dave→1; 7 settings.
    let exported = export_backup(&admin).await;
    let file_name = exported["backup"]["file_name"]
        .as_str()
        .expect("file_name")
        .to_owned();

    // Mutate state after the backup.
    let r = admin
        .put(
            "/api/v1/admin/settings",
            Some(json!({
                "branding": {"title": "Modified Brand", "tagline": "changed", "accent": null},
                "backup_retention": 9,
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = admin
        .patch(
            &format!("/api/v1/admin/users/{bob_id}"),
            Some(json!({"password": "changedpass1", "disabled": true, "library_ids": []})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let r = admin
        .delete(&format!("/api/v1/admin/users/{dave_id}"))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let carol_id = create_user(&admin, "carol", "carolpass1", json!([])).await;
    let carol_client = app.login("carol", "carolpass1").await;
    let extra_dir = lib_dir(&app, "extra");
    let extra_id = create_library(&admin, "Extra", "watch", "series", &extra_dir).await;

    // Dry run: validates + reports backup counts, changes nothing.
    let r = restore(&admin, &file_name, false).await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "dry run: {} {}",
        r.status,
        r.text()
    );
    let dry: Value = r.json();
    assert_eq!(dry["validated"], true);
    assert_eq!(dry["restored"], false);
    assert_eq!(dry["accounts"], 3, "admin + bob + dave");
    assert_eq!(dry["libraries"], 2, "Films + Manga");
    assert_eq!(dry["access_grants"], 3, "bob 2 + dave 1");
    assert_eq!(dry["settings"], 7);
    assert!(dry["message"].as_str().unwrap_or("").contains("dry-run"));
    assert!(dry["message"].as_str().unwrap_or("").contains(&file_name));

    let settings: Value = admin.get("/api/v1/admin/settings").await.json();
    assert_eq!(
        settings["branding"]["title"], "Modified Brand",
        "dry-run must not change branding"
    );
    assert_eq!(
        settings["backup_retention"], 9,
        "dry-run must not change retention"
    );
    let current_users = users(&admin).await;
    assert_eq!(current_users.len(), 3, "admin + bob + carol (dave deleted)");
    let bob = user_by_name(&current_users, "bob");
    assert_eq!(bob["disabled"], true);
    assert_eq!(bob["library_ids"], json!([]));
    assert!(current_users.iter().all(|user| user["username"] != "dave"));
    let libs: Vec<Value> = admin.get("/api/v1/admin/libraries").await.json();
    assert_eq!(
        library_names(&admin, &libs).len(),
        3,
        "Extra + Films + Manga"
    );
    // Still disabled + old password rejected; deleted dave still absent.
    let blocked = app
        .client()
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "bob", "password": "changedpass1"})),
        )
        .await;
    assert_eq!(blocked.status, StatusCode::FORBIDDEN);
    assert_eq!(blocked.error_code().as_deref(), Some("account_disabled"));
    let dave_gone = app
        .client()
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "dave", "password": "davepass123"})),
        )
        .await;
    assert_eq!(dave_gone.status, StatusCode::UNAUTHORIZED);

    // Confirm: transactional import applies the backup over current state.
    let rev_before = app.state.db.meta_counter("library_rev").await.unwrap();
    let r = restore(&admin, &file_name, true).await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "confirm: {} {}",
        r.status,
        r.text()
    );
    let restored: Value = r.json();
    assert_eq!(restored["validated"], true);
    assert_eq!(restored["restored"], true);
    assert_eq!(restored["accounts"], 3);
    assert_eq!(restored["libraries"], 2);
    assert_eq!(restored["access_grants"], 3);
    assert_eq!(restored["settings"], 7);
    assert!(
        restored["message"]
            .as_str()
            .unwrap_or("")
            .contains("restored")
    );
    assert!(
        app.state.db.meta_counter("library_rev").await.unwrap() > rev_before,
        "restore bumps library_rev"
    );

    // Current admin session is still valid; branding reverted (+ /meta).
    let current: Vec<Value> = users(&admin).await;
    assert_eq!(current.len(), 4, "admin + bob + dave + carol (carol kept)");
    let settings: Value = admin.get("/api/v1/admin/settings").await.json();
    assert_eq!(settings["branding"]["title"], "Backup Brand");
    assert_eq!(settings["branding"]["tagline"], "snap");
    assert_eq!(settings["branding"]["accent"], "#112233");
    assert_eq!(
        settings["backup_retention"], 7,
        "retention reverted to backup value"
    );
    let meta: Value = app.client().get("/api/v1/meta").await.json();
    assert_eq!(meta["branding"]["title"], "Backup Brand");
    let admin_login = app.login("admin", "password123").await;
    assert_eq!(
        admin_login.get("/api/v1/admin/users").await.status,
        StatusCode::OK
    );

    // Bob: password reverted, re-enabled, grants restored (mapped by name).
    let bob_row = user_by_name(&current, "bob");
    assert_eq!(bob_row["disabled"], false);
    assert_eq!(bob_row["role"], "member");
    assert_eq!(
        bob_row["library_ids"],
        json!(sorted_ids(&[films_id, manga_id]))
    );
    let bob_client = app.login("bob", "memberpass1").await;
    assert_eq!(
        bob_client.get("/api/v1/auth/me").await.status,
        StatusCode::OK
    );
    let changed_login = app
        .client()
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "bob", "password": "changedpass1"})),
        )
        .await;
    assert_eq!(
        changed_login.status,
        StatusCode::UNAUTHORIZED,
        "post-backup password no longer valid"
    );
    assert_eq!(
        changed_login.error_code().as_deref(),
        Some("invalid_credentials")
    );

    // Dave: re-inserted from the backup with his grant; login works again.
    let dave_row = user_by_name(&current, "dave");
    assert_eq!(dave_row["disabled"], false);
    assert_eq!(dave_row["library_ids"], json!([films_id]));
    let dave_client = app.login("dave", "davepass123").await;
    assert_eq!(
        dave_client.get("/api/v1/auth/me").await.status,
        StatusCode::OK
    );
    assert_eq!(
        dave_client.get("/api/v1/auth/me").await.json::<Value>()["account"]["username"],
        "dave"
    );

    // Carol (created after the backup) and the Extra library are untouched.
    let carol_row = user_by_name(&current, "carol");
    assert_eq!(carol_row["id"], carol_id);
    assert_eq!(carol_row["library_ids"], json!([]));
    assert_eq!(
        carol_client.get("/api/v1/auth/me").await.status,
        StatusCode::OK
    );
    let libs: Vec<Value> = admin.get("/api/v1/admin/libraries").await.json();
    let names = library_names(&admin, &libs);
    assert_eq!(names.len(), 3, "Extra + Films + Manga: {names:?}");
    assert!(names.contains(&"Extra".to_owned()));
    let extra_row = libs
        .iter()
        .find(|lib| lib["id"] == extra_id)
        .expect("Extra library kept");
    assert_eq!(
        extra_row["root_path"],
        std::fs::canonicalize(&extra_dir)
            .unwrap()
            .to_string_lossy()
            .into_owned()
    );
    let films_row = libs
        .iter()
        .find(|lib| lib["name"] == "Films")
        .expect("Films");
    assert_eq!(films_row["id"], films_id, "matched by name, id preserved");
    let manga_row = libs
        .iter()
        .find(|lib| lib["name"] == "Manga")
        .expect("Manga");
    assert_eq!(manga_row["id"], manga_id);

    // Restore activity is logged and never contains credentials.
    let activity: Value = admin
        .get("/api/v1/admin/activity?kind=backup&limit=50")
        .await
        .json();
    let entries = activity["entries"].as_array().expect("entries");
    assert!(
        entries
            .iter()
            .any(|entry| entry["kind"] == "admin.backup_restore_validated")
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry["kind"] == "admin.backup_restored"
                && entry["message"].as_str().unwrap_or("").contains(&file_name))
    );
    for entry in entries {
        let message = entry["message"].as_str().unwrap_or("");
        for secret in [
            "memberpass1",
            "changedpass1",
            "davepass123",
            "carolpass1",
            "password123",
        ] {
            assert!(
                !message.contains(secret),
                "activity leaked {secret}: {message}"
            );
        }
    }
    app.shutdown().await;
}

#[tokio::test]
async fn backup_restore_rejects_bad_names_traversal_and_corruption() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    // Create a real backup so the backups dir exists and holds a valid file.
    let exported = export_backup(&admin).await;
    let good_name = exported["backup"]["file_name"]
        .as_str()
        .expect("good name")
        .to_owned();
    let data_dir_text = app.state.config.data_dir.to_string_lossy().into_owned();

    // ---- Traversal / invalid names → 400; valid-but-missing → 404. ----
    for bad_name in [
        "../library.db",
        "../../etc/passwd",
        "/etc/passwd",
        "..",
        "sub/file.db",
        "..\\library.db",
        ".hidden.db",
        "",
    ] {
        let r = restore(&admin, bad_name, false).await;
        assert_eq!(
            r.status,
            StatusCode::BAD_REQUEST,
            "restore name {bad_name:?}: {}",
            r.text()
        );
        assert_eq!(r.error_code().as_deref(), Some("bad_request"));
        assert_eq!(details(&r)["reason"], "invalid_file_name");
    }
    for missing_name in ["library-20200101-000000.db", "library.db"] {
        let r = restore(&admin, missing_name, false).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "missing {missing_name}");
        let r = restore(&admin, missing_name, true).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "missing {missing_name}");
    }

    // Download traversal / missing (percent-encoded and raw) → rejected.
    for bad_path in [
        "/api/v1/admin/backup/download/..%2Flibrary.db",
        "/api/v1/admin/backup/download/%2e%2e%2f%2e%2e%2fdata%2flibrary.db",
        "/api/v1/admin/backup/download/%2Fetc%2Fpasswd",
        "/api/v1/admin/backup/download/..",
        "/api/v1/admin/backup/download/sub%2Ffile.db",
    ] {
        let r = admin.get(bad_path).await;
        assert_eq!(
            r.status,
            StatusCode::BAD_REQUEST,
            "download {bad_path}: {}",
            r.text()
        );
        assert_eq!(r.error_code().as_deref(), Some("bad_request"));
        assert!(!r.body.starts_with(SQLITE_HEADER));
    }
    let r = admin.get("/api/v1/admin/backup/download/missing.db").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code().as_deref(), Some("not_found"));
    // The legitimately exported file is still downloadable.
    let r = admin
        .get(&format!("/api/v1/admin/backup/download/{good_name}"))
        .await;
    assert_eq!(r.status, StatusCode::OK);

    // Symlink inside the backups dir pointing outside (data_dir/library.db) is
    // neither listed, downloadable nor restorable.
    let link = backups_dir(&app).join("library-link.db");
    std::os::unix::fs::symlink(app.state.config.data_dir.join("library.db"), &link)
        .expect("create symlink");
    let r = admin
        .get("/api/v1/admin/backup/download/library-link.db")
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "symlink escape rejected");
    let r = restore(&admin, "library-link.db", false).await;
    assert_eq!(
        r.status,
        StatusCode::NOT_FOUND,
        "symlink escape rejected on restore"
    );
    let listed: Vec<Value> = admin.get("/api/v1/admin/backup").await.json();
    assert!(
        listed
            .iter()
            .all(|entry| entry["file_name"] != "library-link.db"),
        "symlink not listed"
    );

    // ---- Corrupt files → 422 validation_failed, no internals leaked. ----
    // (a) Plain text (no SQLite magic header).
    let garbage = backups_dir(&app).join("garbage.db");
    std::fs::write(
        &garbage,
        b"this is definitely not a sqlite database, just junk bytes",
    )
    .expect("write garbage");
    let r = restore(&admin, "garbage.db", false).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.text());
    assert_eq!(r.error_code().as_deref(), Some("validation_failed"));
    assert_eq!(details(&r)["reason"], "invalid_sqlite_header");
    assert_eq!(details(&r)["file_name"], "garbage.db");
    let text = r.text();
    assert!(
        !text.contains(&data_dir_text),
        "no server path leak: {text}"
    );
    assert!(
        !text.to_ascii_lowercase().contains("sqlx"),
        "no sqlx leak: {text}"
    );
    let r = restore(&admin, "garbage.db", true).await;
    assert_eq!(
        r.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "confirm on corrupt file also 422"
    );
    assert_eq!(r.error_code().as_deref(), Some("validation_failed"));

    // (b) SQLite header followed by garbage.
    let corrupt = backups_dir(&app).join("corrupt.db");
    let mut corrupt_bytes = SQLITE_HEADER.to_vec();
    corrupt_bytes.extend_from_slice(&[0u8; 512]);
    std::fs::write(&corrupt, &corrupt_bytes).expect("write corrupt db");
    let r = restore(&admin, "corrupt.db", false).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.text());
    assert_eq!(r.error_code().as_deref(), Some("validation_failed"));
    let reason = details(&r)["reason"].as_str().unwrap_or("").to_owned();
    assert!(
        [
            "corrupt_backup",
            "missing_tables",
            "missing_columns",
            "invalid_backup_data"
        ]
        .contains(&reason.as_str()),
        "unexpected reason for corrupt file: {reason}"
    );
    let text = r.text();
    assert!(
        !text.contains(&data_dir_text),
        "no server path leak: {text}"
    );
    assert!(
        !text.to_ascii_lowercase().contains("sqlx"),
        "no sqlx leak: {text}"
    );

    // (c) Valid SQLite but missing required tables.
    let missing_tables = backups_dir(&app).join("missing-tables.db");
    make_sqlite(
        &missing_tables,
        &["CREATE TABLE foo (id INTEGER PRIMARY KEY)"],
    )
    .await;
    let r = restore(&admin, "missing-tables.db", false).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.text());
    assert_eq!(r.error_code().as_deref(), Some("validation_failed"));
    let body = details(&r);
    assert_eq!(body["reason"], "missing_tables");
    let missing = body["missing_tables"].as_array().expect("missing_tables");
    assert!(missing.iter().any(|name| name == "accounts"));
    assert!(missing.iter().any(|name| name == "server_settings"));

    // (d) Required tables present but required columns missing.
    let missing_columns = backups_dir(&app).join("missing-columns.db");
    let mut statements: Vec<&str> = vec![
        "CREATE TABLE accounts (id INTEGER PRIMARY KEY, username TEXT)",
        "CREATE TABLE libraries (id INTEGER PRIMARY KEY, name TEXT)",
        FULL_SCHEMA[2],
        FULL_SCHEMA[3],
    ];
    statements.push("INSERT INTO accounts (id, username) VALUES (1, 'admin')");
    make_sqlite(&missing_columns, &statements).await;
    let r = restore(&admin, "missing-columns.db", false).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.text());
    assert_eq!(r.error_code().as_deref(), Some("validation_failed"));
    let body = details(&r);
    assert_eq!(body["reason"], "missing_columns");
    assert_eq!(body["table"], "accounts");
    let cols = body["missing_columns"].as_array().expect("missing_columns");
    assert!(cols.iter().any(|col| col == "password_hash"));
    assert!(cols.iter().any(|col| col == "role"));

    // (e) Valid schema but invalid account role.
    let bad_role = backups_dir(&app).join("bad-role.db");
    let mut statements: Vec<&str> = FULL_SCHEMA.to_vec();
    statements.push("INSERT INTO accounts (id, username, password_hash, role, disabled, created_at) VALUES (1, 'admin', '$argon2id$fake', 'root', 0, 1)");
    make_sqlite(&bad_role, &statements).await;
    let r = restore(&admin, "bad-role.db", false).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.text());
    assert_eq!(r.error_code().as_deref(), Some("validation_failed"));
    assert_eq!(details(&r)["reason"], "invalid_backup_data");
    assert_eq!(details(&r)["table"], "accounts");
    assert_eq!(details(&r)["row_id"], 1);

    // (f) Valid rows but an access grant referencing a missing library.
    let bad_access = backups_dir(&app).join("bad-access.db");
    let mut statements: Vec<&str> = FULL_SCHEMA.to_vec();
    statements.push("INSERT INTO accounts (id, username, password_hash, role, disabled, created_at) VALUES (1, 'admin', '$argon2id$fake', 'admin', 0, 1)");
    statements.push("INSERT INTO libraries (id, name, space, kind, root_path, options_json, declarative, created_at) VALUES (1, 'Films', 'watch', 'films', '/media/films', '{}', 0, 1)");
    statements.push("INSERT INTO account_library_access (account_id, library_id) VALUES (1, 999)");
    make_sqlite(&bad_access, &statements).await;
    let r = restore(&admin, "bad-access.db", true).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.text());
    assert_eq!(r.error_code().as_deref(), Some("validation_failed"));
    assert_eq!(details(&r)["reason"], "invalid_backup_data");
    assert_eq!(details(&r)["table"], "account_library_access");

    // (g) A backup that would demote the only admin to member leaves zero
    // active admins → rejected and rolled back (no lockout).
    let no_admin = backups_dir(&app).join("no-admin.db");
    let mut statements: Vec<&str> = FULL_SCHEMA.to_vec();
    statements.push("INSERT INTO accounts (id, username, password_hash, role, disabled, created_at) VALUES (1, 'admin', '$argon2id$fake', 'member', 0, 1)");
    make_sqlite(&no_admin, &statements).await;
    let r = restore(&admin, "no-admin.db", true).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.text());
    assert_eq!(r.error_code().as_deref(), Some("validation_failed"));
    assert_eq!(details(&r)["reason"], "no_active_admin");

    // None of the rejected restores changed state.
    let current = users(&admin).await;
    assert_eq!(current.len(), 1);
    assert_eq!(current[0]["username"], "admin");
    assert_eq!(
        current[0]["role"], "admin",
        "aborted restore rolled back the demotion"
    );
    let settings: Value = admin.get("/api/v1/admin/settings").await.json();
    assert_eq!(settings["branding"]["title"], "Vundabar");
    let libs: Vec<Value> = admin.get("/api/v1/admin/libraries").await.json();
    assert!(
        libs.is_empty(),
        "no libraries imported by rejected restores"
    );
    app.shutdown().await;
}
