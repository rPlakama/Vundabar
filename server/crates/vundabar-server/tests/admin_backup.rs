//! Admin backup export/list/download/retention + restore library-collision
//! integration tests (W4-S3): online `VACUUM INTO` export (SQLite header,
//! SHA-256, size, list, attachment download, 0700 backups dir, retention
//! pruning), and root_path collision handling on restore (adopt by root_path;
//! skip + report when a differently-named library owns the backup root).
//!
//! Restore round-trip / dry-run / corruption / traversal tests live in
//! `admin_restore.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use axum::http::StatusCode;
use common::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const SQLITE_HEADER: &[u8] = b"SQLite format 3\0";

fn backups_dir(app: &TestApp) -> PathBuf {
    app.state.config.data_dir.join("backups")
}

fn lib_dir(app: &TestApp, name: &str) -> PathBuf {
    let dir = app.dir.path().join("media").join(name);
    std::fs::create_dir_all(&dir).expect("create library temp dir");
    dir
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn old_mtime(path: &Path, age: Duration) {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open for mtime");
    file.set_modified(SystemTime::now() - age)
        .expect("set mtime");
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

#[tokio::test]
async fn backup_export_list_download_and_retention() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let r = admin
        .put(
            "/api/v1/admin/settings",
            Some(json!({
                "branding": {"title": "Backup Brand", "tagline": "snapshots", "accent": null},
                "backup_retention": 5,
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());

    // CSRF is required for cookie sessions.
    let r = admin
        .without_csrf()
        .post("/api/v1/admin/backup/export", None)
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));

    // Export → backup file created, hashed, listed, downloadable.
    let first = export_backup(&admin).await;
    let backup = &first["backup"];
    let file_name = backup["file_name"].as_str().expect("file_name").to_owned();
    assert!(file_name.starts_with("library-"), "file_name: {file_name}");
    assert!(file_name.ends_with(".db"), "file_name: {file_name}");
    assert!(
        file_name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')),
        "file_name charset: {file_name}"
    );
    let expected_url = format!("/api/v1/admin/backup/download/{file_name}");
    assert_eq!(first["download_url"], expected_url);
    let path = backups_dir(&app).join(&file_name);
    assert!(path.is_file(), "backup file exists at {}", path.display());
    let file_bytes = std::fs::read(&path).expect("read backup file");
    assert!(file_bytes.starts_with(SQLITE_HEADER), "SQLite header");
    let reported_bytes = backup["bytes"].as_u64().expect("bytes");
    assert_eq!(reported_bytes, file_bytes.len() as u64);
    assert_eq!(
        backup["sha256"].as_str().expect("sha256"),
        sha256_hex(&file_bytes)
    );
    assert_eq!(backup["path"], path.to_string_lossy().into_owned());
    let created_at = backup["created_at"].as_i64().expect("created_at");
    let now = vundabar_server::db::now_ms();
    assert!((created_at - now).abs() < 60_000, "created_at near now");
    // Backups directory is private (0700).
    let dir_mode = std::fs::metadata(backups_dir(&app))
        .expect("backups dir metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700, "backups dir mode");

    // GET /admin/backup lists the backup with matching metadata.
    let listed: Vec<Value> = admin.get("/api/v1/admin/backup").await.json();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["file_name"], file_name);
    assert_eq!(listed[0]["sha256"], backup["sha256"]);
    assert_eq!(listed[0]["bytes"], backup["bytes"]);
    assert_eq!(listed[0]["created_at"], backup["created_at"]);

    // Download: attachment headers + exact bytes.
    let download = admin.get(&expected_url).await;
    assert_eq!(download.status, StatusCode::OK, "{}", download.text());
    assert_eq!(
        download.header("content-type").as_deref(),
        Some("application/vnd.sqlite3")
    );
    assert_eq!(
        download.header("content-disposition").as_deref(),
        Some(format!("attachment; filename=\"{file_name}\"").as_str())
    );
    assert_eq!(
        download.header("content-length").as_deref(),
        Some(file_bytes.len().to_string().as_str())
    );
    assert_eq!(
        download.header("cache-control").as_deref(),
        Some("no-store")
    );
    assert_eq!(download.body.as_ref(), file_bytes.as_slice());
    assert_eq!(
        sha256_hex(&download.body),
        backup["sha256"].as_str().expect("sha256")
    );

    // Second export gets a distinct file name; list is newest first.
    let second = export_backup(&admin).await;
    let second_name = second["backup"]["file_name"]
        .as_str()
        .expect("second name")
        .to_owned();
    assert_ne!(second_name, file_name);
    let listed: Vec<Value> = admin.get("/api/v1/admin/backup").await.json();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["file_name"], second_name, "newest backup first");
    assert!(listed.iter().any(|entry| entry["file_name"] == file_name));

    // Retention: a 30-day-old `library-*.db` is pruned on the next export;
    // fresh backups survive, and non-`library-*` files are left alone.
    let stale = backups_dir(&app).join("library-20200101-000000.db");
    std::fs::write(&stale, b"stale backup").expect("write stale backup");
    old_mtime(&stale, Duration::from_secs(30 * 86_400));
    let foreign = backups_dir(&app).join("notes.db");
    std::fs::write(&foreign, b"not a backup").expect("write foreign db");
    old_mtime(&foreign, Duration::from_secs(30 * 86_400));
    let third = export_backup(&admin).await;
    let third_name = third["backup"]["file_name"]
        .as_str()
        .expect("third name")
        .to_owned();
    assert!(!stale.exists(), "stale library backup pruned");
    assert!(foreign.exists(), "non-library backup file untouched");
    assert!(path.is_file(), "recent backup kept");
    assert!(
        backups_dir(&app).join(&second_name).is_file(),
        "recent backup kept"
    );
    assert!(
        backups_dir(&app).join(&third_name).is_file(),
        "fresh backup kept"
    );
    let listed: Vec<Value> = admin.get("/api/v1/admin/backup").await.json();
    let names: Vec<String> = listed
        .iter()
        .map(|entry| entry["file_name"].as_str().expect("backup name").to_owned())
        .collect();
    assert_eq!(
        names.len(),
        4,
        "three fresh library backups + foreign notes.db listed: {names:?}"
    );
    assert!(names.contains(&third_name) && names.contains(&second_name));
    assert!(names.contains(&"notes.db".to_owned()));
    assert!(!names.contains(&"library-20200101-000000.db".to_owned()));

    // Export activity logged (once per successful export), never secrets.
    let activity: Value = admin
        .get("/api/v1/admin/activity?kind=backup&limit=50")
        .await
        .json();
    let entries = activity["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 3, "three exports logged: {entries:?}");
    assert!(
        entries
            .iter()
            .all(|entry| entry["kind"] == "admin.backup_exported" && entry["username"] == "admin")
    );
    assert!(entries.iter().any(|entry| {
        entry["message"]
            .as_str()
            .unwrap_or("")
            .contains(&third_name)
    }));
    app.shutdown().await;
}

#[tokio::test]
async fn restore_handles_library_root_collisions() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let dir_a = lib_dir(&app, "a");
    let dir_b = lib_dir(&app, "b");
    let films_id = create_library(&admin, "Films", "watch", "films", &dir_a).await;

    // Phase A: the backup's library was renamed in current state but keeps the
    // same root → the backup identity is adopted by root_path match.
    let backup1 = export_backup(&admin).await;
    let file1 = backup1["backup"]["file_name"]
        .as_str()
        .expect("file1")
        .to_owned();
    let r = admin
        .patch(
            &format!("/api/v1/admin/libraries/{films_id}"),
            Some(json!({"name": "Movies", "space": "watch", "kind": "films", "root_path": dir_a.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let libs: Vec<Value> = admin.get("/api/v1/admin/libraries").await.json();
    assert_eq!(library_names(&admin, &libs), vec!["Movies".to_owned()]);
    let r = restore(&admin, &file1, true).await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "adopt restore: {} {}",
        r.status,
        r.text()
    );
    let restored: Value = r.json();
    assert_eq!(restored["restored"], true);
    assert_eq!(restored["accounts"], 1);
    assert_eq!(restored["libraries"], 1);
    assert_eq!(restored["access_grants"], 0);
    let libs: Vec<Value> = admin.get("/api/v1/admin/libraries").await.json();
    assert_eq!(
        library_names(&admin, &libs),
        vec!["Films".to_owned()],
        "renamed back from backup"
    );
    assert_eq!(
        libs[0]["id"], films_id,
        "existing row adopted, id preserved"
    );
    assert_eq!(
        libs[0]["root_path"],
        std::fs::canonicalize(&dir_a)
            .unwrap()
            .to_string_lossy()
            .into_owned()
    );

    // Phase B: root_path collision with a differently-named library → the
    // library is skipped (existing rows untouched) and reported in the message.
    let bob_id = create_user(&admin, "bob", "memberpass1", json!([films_id])).await;
    let backup2 = export_backup(&admin).await;
    let file2 = backup2["backup"]["file_name"]
        .as_str()
        .expect("file2")
        .to_owned();
    // Current state: Films moved to dir_b, and "Other" now owns the old root.
    let r = admin
        .patch(
            &format!("/api/v1/admin/libraries/{films_id}"),
            Some(json!({"name": "Films", "space": "watch", "kind": "films", "root_path": dir_b.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let other_id = create_library(&admin, "Other", "watch", "series", &dir_a).await;
    let r = restore(&admin, &file2, true).await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "collision restore: {} {}",
        r.status,
        r.text()
    );
    let restored: Value = r.json();
    assert_eq!(restored["validated"], true);
    assert_eq!(restored["restored"], true);
    assert_eq!(restored["accounts"], 2, "admin + bob");
    assert_eq!(restored["libraries"], 0, "conflicting library skipped");
    assert_eq!(
        restored["access_grants"], 1,
        "bob's grant mapped to the existing Films row"
    );
    let message = restored["message"].as_str().unwrap_or("");
    assert!(message.contains("skipped 1 library"), "message: {message}");
    assert!(message.contains("Films"), "message: {message}");
    // No rows lost or renamed: Films still at dir_b, Other still owns dir_a.
    let libs: Vec<Value> = admin.get("/api/v1/admin/libraries").await.json();
    let mut names = library_names(&admin, &libs);
    names.sort();
    assert_eq!(names, vec!["Films".to_owned(), "Other".to_owned()]);
    let films_row = libs
        .iter()
        .find(|lib| lib["id"] == films_id)
        .expect("Films");
    assert_eq!(
        films_row["root_path"],
        std::fs::canonicalize(&dir_b)
            .unwrap()
            .to_string_lossy()
            .into_owned()
    );
    let other_row = libs
        .iter()
        .find(|lib| lib["id"] == other_id)
        .expect("Other");
    assert_eq!(
        other_row["root_path"],
        std::fs::canonicalize(&dir_a)
            .unwrap()
            .to_string_lossy()
            .into_owned()
    );
    // Bob's grant from the backup is mapped to the existing "Films" row.
    let current = users(&admin).await;
    let bob = user_by_name(&current, "bob");
    assert_eq!(bob["id"], bob_id);
    assert_eq!(bob["library_ids"], json!([films_id]));
    app.shutdown().await;
}
