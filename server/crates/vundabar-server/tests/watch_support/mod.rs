//! Shared helpers for the Watch integration tests (`watch_scan.rs`,
//! `watch_catalog.rs`, `watch_trickplay.rs`): fixture path, isolated library
//! insertion, scan triggering/polling, fixture copying and tree snapshots.
#![allow(
    dead_code,
    reason = "shared helpers used by a subset of the Watch test binaries"
)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use sqlx::Row;

use vundabar_server::auth::acl::get_library;
use vundabar_server::scanners::spawn_library_scan;
use vundabar_server::state::AppState;
use vundabar_types::admin::ScanProgressDto;
use vundabar_types::events::ScanPhase;

use super::common::{TestApp, TestClient, TestResponse};

/// Absolute path of the committed read-only Watch fixture library.
#[must_use]
pub fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/fixtures/watch-library")
}

/// Path string of the fixture library (for `insert_library`).
#[must_use]
pub fn fixture_root_str() -> String {
    fixture_root().to_string_lossy().into_owned()
}

/// Insert a Watch library with arbitrary options (e.g. `trickplay_enabled`).
pub async fn insert_watch_library(
    app: &TestApp,
    name: &str,
    kind: &str,
    root: &Path,
    options: Value,
) -> i64 {
    let now = vundabar_server::db::now_ms();
    let result = sqlx::query(
        "INSERT INTO libraries (name, space, kind, root_path, options_json, declarative, created_at)
         VALUES (?1, 'watch', ?2, ?3, ?4, 0, ?5)",
    )
    .bind(name)
    .bind(kind)
    .bind(root.to_string_lossy().into_owned())
    .bind(options.to_string())
    .bind(now)
    .execute(app.state.db.library())
    .await;
    match result {
        Ok(done) => done.last_insert_rowid(),
        Err(err) => panic!("insert watch library {name}: {err}"),
    }
}

/// Update a library's `options_json` (e.g. toggle `trickplay_enabled`).
pub async fn set_library_options(app: &TestApp, library_id: i64, options: Value) {
    let result = sqlx::query("UPDATE libraries SET options_json = ?1 WHERE id = ?2")
        .bind(options.to_string())
        .bind(library_id)
        .execute(app.state.db.library())
        .await;
    assert!(result.is_ok(), "update options: {:?}", result.err());
}

/// Trigger a scan of one library and wait for its terminal snapshot.
pub async fn scan_now(app: &TestApp, library_id: i64) -> ScanProgressDto {
    let library = get_library(&app.state.db, library_id)
        .await
        .expect("library row");
    let accepted = match spawn_library_scan(&app.state, &library, "test") {
        Ok(accepted) => accepted,
        Err(err) => panic!("spawn scan: {err}"),
    };
    wait_scan(&app.state, &accepted.scan_id).await
}

/// Poll the job registry until the scan reaches a terminal snapshot.
pub async fn wait_scan(state: &AppState, scan_id: &str) -> ScanProgressDto {
    for _ in 0..1200 {
        if let Some(snapshot) = state.jobs.scan(scan_id)
            && snapshot.done
        {
            return snapshot;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let last = state.jobs.scan(scan_id);
    panic!("scan {scan_id} did not finish in time; last snapshot: {last:?}");
}

/// Assert a scan completed successfully.
pub fn assert_completed(snapshot: &ScanProgressDto) {
    assert_eq!(
        snapshot.phase,
        ScanPhase::Completed,
        "scan failed: {:?} (error: {:?})",
        snapshot.phase,
        snapshot.error
    );
    assert!(snapshot.done);
    assert_eq!(snapshot.errors, 0, "scan reported errors");
}

/// Insert a Watch library pointing at the committed fixture root, scan it and
/// return `(library_id, snapshot)`.
pub async fn scan_fixture(app: &TestApp, options: Value) -> (i64, ScanProgressDto) {
    let library_id =
        insert_watch_library(app, "Watch Fixture", "series", &fixture_root(), options).await;
    let snapshot = scan_now(app, library_id).await;
    assert_completed(&snapshot);
    (library_id, snapshot)
}

/// Create a member account, optionally grant library access and log in.
pub async fn member(app: &TestApp, username: &str, library_ids: &[i64]) -> TestClient {
    let account_id = app.insert_account(username, "memberpass1", "member").await;
    for library_id in library_ids {
        app.grant_access(account_id, *library_id).await;
    }
    app.login(username, "memberpass1").await
}

/// Count rows for a trusted static query (tests only).
pub async fn scalar(app: &TestApp, sql: &'static str) -> i64 {
    sqlx::query_scalar::<_, i64>(sql)
        .fetch_one(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("scalar query failed: {err}"))
}

/// Row-level helper on `library.db` (trusted static SQL with binds).
pub async fn db_i64(app: &TestApp, sql: &'static str, bind: i64) -> Option<i64> {
    sqlx::query_scalar::<_, i64>(sql)
        .bind(bind)
        .fetch_optional(app.state.db.library())
        .await
        .expect("db_i64 query")
}

/// Row-level helper on `media.db` (trusted static SQL with binds).
pub async fn media_i64(app: &TestApp, sql: &'static str, bind: i64) -> Option<i64> {
    sqlx::query_scalar::<_, i64>(sql)
        .bind(bind)
        .fetch_optional(app.state.db.media())
        .await
        .expect("media_i64 query")
}

/// Column helper returning a string from `library.db`.
pub async fn db_string(app: &TestApp, sql: &'static str, bind: i64) -> Option<String> {
    sqlx::query_scalar::<_, String>(sql)
        .bind(bind)
        .fetch_optional(app.state.db.library())
        .await
        .expect("db_string query")
}

/// One row selected with multiple column helpers (tests only).
pub async fn db_row(
    app: &TestApp,
    sql: &'static str,
    bind: i64,
) -> Option<sqlx::sqlite::SqliteRow> {
    sqlx::query(sql)
        .bind(bind)
        .fetch_optional(app.state.db.library())
        .await
        .expect("db_row query")
}

/// First row's string column.
pub fn row_string(row: &sqlx::sqlite::SqliteRow, column: &str) -> String {
    row.try_get::<String, _>(column)
        .unwrap_or_else(|err| panic!("column {column}: {err}"))
}

/// First row's integer column.
pub fn row_i64(row: &sqlx::sqlite::SqliteRow, column: &str) -> i64 {
    row.try_get::<i64, _>(column)
        .unwrap_or_else(|err| panic!("column {column}: {err}"))
}

/// Recursively copy a directory tree (used to exercise prune/empty-root on a
/// mutable copy; the committed fixtures are never written to).
pub fn copy_tree(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap_or_else(|err| panic!("mkdir {}: {err}", dst.display()));
    let entries =
        std::fs::read_dir(src).unwrap_or_else(|err| panic!("read {}: {err}", src.display()));
    for entry in entries {
        let entry = entry.expect("dir entry");
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if entry.file_type().expect("file type").is_dir() {
            copy_tree(&from, &to);
        } else {
            std::fs::copy(&from, &to)
                .unwrap_or_else(|err| panic!("copy {}: {err}", from.display()));
        }
    }
}

/// Snapshot every file under `root`: `(relative path, size, mtime_ns)` sorted.
/// Used to prove the scanner never writes/renames/deletes inside a library root.
pub fn tree_snapshot(root: &Path) -> Vec<(String, u64, i128)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, u64, i128)>) {
        let entries =
            std::fs::read_dir(dir).unwrap_or_else(|err| panic!("read {}: {err}", dir.display()));
        for entry in entries {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            let meta = entry.metadata().expect("metadata");
            if meta.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .expect("strip prefix")
                    .to_string_lossy()
                    .into_owned();
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos() as i128)
                    .unwrap_or(0);
                out.push((rel, meta.len(), mtime));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Read a JSON response body, panicking with the status/body on non-200.
pub fn expect_ok<T: serde::de::DeserializeOwned>(
    response: &super::common::TestResponse,
    context: &str,
) -> T {
    assert_eq!(
        response.status,
        axum::http::StatusCode::OK,
        "{context}: {} {}",
        response.status,
        response.text()
    );
    response.json::<T>()
}

/// Perform a GET with extra request headers (e.g. `If-None-Match`) using the
/// same cookie/bearer credentials as `client`.
pub async fn get_with_headers(
    client: &TestClient,
    path: &str,
    extra: &[(&str, &str)],
) -> TestResponse {
    let mut builder = axum::http::Request::builder()
        .method(axum::http::Method::GET)
        .uri(path);
    if !client.cookies.is_empty() {
        builder = builder.header("cookie", &client.cookies);
    }
    if let Some(token) = &client.bearer {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    for (name, value) in extra {
        builder = builder.header(*name, *value);
    }
    let request = builder
        .body(axum::body::Body::empty())
        .expect("build request");
    let response = tower::ServiceExt::oneshot(client.app.clone(), request)
        .await
        .expect("oneshot request");
    let status = response.status();
    let headers = response.headers().clone();
    let body = http_body_util::BodyExt::collect(response.into_body())
        .await
        .expect("collect body")
        .to_bytes();
    TestResponse {
        status,
        headers,
        body,
    }
}
