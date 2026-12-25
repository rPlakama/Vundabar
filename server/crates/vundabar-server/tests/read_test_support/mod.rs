//! Shared helpers for the Read format integration tests
//! (`tests/read_formats.rs`, `tests/read_reflowable.rs`).
//!
//! Lives in a subdirectory so Cargo does not compile it as a test target; each
//! test crate includes it with `mod read_test_support;`.

#![allow(dead_code, reason = "shared helpers used by a subset of read tests")]

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request};
use http_body_util::BodyExt as _;
use sqlx::Row;
use tower::ServiceExt as _;
use vundabar_types::admin::ScanProgressDto;
use vundabar_types::events::ScanPhase;

use crate::common::{TestApp, TestResponse};

pub(crate) fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("repo root")
}

pub(crate) fn fixtures(rel: &str) -> PathBuf {
    repo_root().join("tests/fixtures").join(rel)
}

pub(crate) fn fixture_str(rel: &str) -> String {
    fixtures(rel).to_string_lossy().into_owned()
}

pub(crate) async fn scan_library(app: &TestApp, library_id: i64) -> ScanProgressDto {
    let library = vundabar_server::auth::acl::get_library(&app.state.db, library_id)
        .await
        .expect("library row");
    let initial = vundabar_server::scanners::spawn_library_scan(&app.state, &library, "test")
        .expect("spawn scan");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(snapshot) = app.state.jobs.scan(&initial.scan_id)
            && snapshot.done
        {
            assert_eq!(
                snapshot.phase,
                ScanPhase::Completed,
                "scan failed: {snapshot:?}"
            );
            return snapshot;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "scan did not finish"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// GET with custom request headers (for `If-None-Match` / ETag tests).
pub(crate) async fn get_with_headers(
    app: &TestApp,
    path: &str,
    cookies: &str,
    headers: &[(&str, &str)],
) -> TestResponse {
    let mut builder = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header("user-agent", "VundabarTests/1.0");
    if !cookies.is_empty() {
        builder = builder.header("cookie", cookies);
    }
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder.body(Body::empty()).unwrap();
    let response = app.app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let response_headers = response.headers().clone();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    TestResponse {
        status,
        headers: response_headers,
        body,
    }
}

pub(crate) async fn work_id(app: &TestApp, library_id: i64, title: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM read_works WHERE library_id = ?1 AND title = ?2")
        .bind(library_id)
        .bind(title)
        .fetch_one(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("work {title:?} not found: {err}"))
}

pub(crate) async fn series_id(app: &TestApp, library_id: i64, title: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM read_series WHERE library_id = ?1 AND title = ?2")
        .bind(library_id)
        .bind(title)
        .fetch_one(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("series {title:?} not found: {err}"))
}

pub(crate) fn png_dimensions(bytes: &[u8]) -> (u32, u32) {
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG");
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    (width, height)
}

pub(crate) fn zip_entry(archive_path: &Path, entry: &str) -> Vec<u8> {
    let file = std::fs::File::open(archive_path).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    let mut entry = archive.by_name(entry).unwrap();
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).unwrap();
    bytes
}

pub(crate) fn tool_available(name: &str, probe_args: &[&str]) -> bool {
    std::process::Command::new(name)
        .args(probe_args)
        .output()
        .is_ok()
}

/// Minimal RAR4 archive writer (stored entries) for CBR tests — the dev shell
/// ships `unrar` (extractor only), so tests synthesize a valid RAR4 archive.
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

pub(crate) fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn build_rar4(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"Rar!\x1a\x07\x00");
    // Archive header: crc, type 0x73, flags 0, size 13, 6 reserved bytes.
    let mut archive_header = vec![0x73u8];
    push_u16(&mut archive_header, 0);
    push_u16(&mut archive_header, 13);
    archive_header.extend_from_slice(&[0u8; 6]);
    push_u16(&mut out, (crc32(&archive_header) & 0xFFFF) as u16);
    out.extend_from_slice(&archive_header);
    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let mut header = vec![0x74u8];
        push_u16(&mut header, 0x8020);
        push_u16(&mut header, 0);
        push_u32(&mut header, data.len() as u32);
        push_u32(&mut header, data.len() as u32);
        header.push(3); // HOST_OS unix
        push_u32(&mut header, crc32(data));
        push_u32(&mut header, 0x4707_8AA4); // fixed DOS timestamp
        header.push(29); // UNP_VER 2.9
        header.push(0x30); // METHOD store
        push_u16(&mut header, name_bytes.len() as u16);
        push_u32(&mut header, 0o100644);
        header.extend_from_slice(name_bytes);
        let header_size = (header.len() + 2) as u16; // includes HEAD_CRC
        header[3..5].copy_from_slice(&header_size.to_le_bytes());
        push_u16(&mut out, (crc32(&header) & 0xFFFF) as u16);
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
    }
    // End of archive block.
    let mut end = vec![0x7Bu8];
    push_u16(&mut end, 0x4000);
    push_u16(&mut end, 7);
    push_u16(&mut out, (crc32(&end) & 0xFFFF) as u16);
    out.extend_from_slice(&end);
    out
}

// ---------------------------------------------------------------------------
// Read scanner helpers (used by `tests/read_scan.rs`)
// ---------------------------------------------------------------------------

pub(crate) fn fixture_root(rel: &str) -> String {
    repo_root()
        .join("tests/fixtures")
        .join(rel)
        .to_string_lossy()
        .into_owned()
}

/// Recursive `(relative path, size, mtime_ns)` fingerprint used to prove the
/// scanner never writes inside a library root.
pub(crate) fn tree_fingerprint(root: &Path) -> Vec<(String, u64, i64)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, u64, i64)>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap_or_else(|err| panic!("read_dir {}: {err}", dir.display()))
            .map(|entry| entry.unwrap())
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let meta = std::fs::metadata(&path).unwrap();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if meta.is_dir() {
                walk(root, &path, out);
            } else {
                let mtime = meta
                    .modified()
                    .unwrap()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos() as i64;
                out.push((relative, meta.len(), mtime));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

/// A `read_works` row loaded for scanner assertions.
#[derive(Debug, Clone)]
pub(crate) struct Work {
    pub(crate) id: i64,
    pub(crate) title: String,
    pub(crate) sort_title: String,
    pub(crate) kind: String,
    pub(crate) format: String,
    pub(crate) series_id: Option<i64>,
    pub(crate) page_count: i64,
    pub(crate) chapter_count: i64,
    pub(crate) word_count: i64,
    pub(crate) palette_seed: Option<i64>,
    pub(crate) author: Option<String>,
    pub(crate) year: Option<i32>,
    pub(crate) language: Option<String>,
    pub(crate) source: String,
    pub(crate) fs_path: Option<String>,
}

pub(crate) async fn load_works(app: &TestApp, library_id: i64) -> Vec<Work> {
    let rows = sqlx::query(
        "SELECT id, title, sort_title, kind, format, series_id, page_count, chapter_count,
                word_count, palette_seed, author, year, language, source, fs_path
         FROM read_works WHERE library_id = ?1 ORDER BY sort_title ASC, id ASC",
    )
    .bind(library_id)
    .fetch_all(app.state.db.library())
    .await
    .expect("load works");
    rows.iter()
        .map(|row| Work {
            id: row.try_get("id").unwrap(),
            title: row.try_get("title").unwrap(),
            sort_title: row.try_get("sort_title").unwrap(),
            kind: row.try_get("kind").unwrap(),
            format: row.try_get("format").unwrap(),
            series_id: row.try_get("series_id").unwrap(),
            page_count: row.try_get("page_count").unwrap(),
            chapter_count: row.try_get("chapter_count").unwrap(),
            word_count: row.try_get("word_count").unwrap(),
            palette_seed: row.try_get("palette_seed").unwrap(),
            author: row.try_get("author").unwrap(),
            year: row.try_get("year").unwrap(),
            language: row.try_get("language").unwrap(),
            source: row.try_get("source").unwrap(),
            fs_path: row.try_get("fs_path").unwrap(),
        })
        .collect()
}

pub(crate) fn work_by_title<'a>(works: &'a [Work], title: &str) -> &'a Work {
    works
        .iter()
        .find(|work| work.title == title)
        .unwrap_or_else(|| {
            panic!(
                "missing work {title:?} in {:?}",
                works.iter().map(|w| &w.title).collect::<Vec<_>>()
            )
        })
}

pub(crate) async fn load_series(app: &TestApp, library_id: i64) -> Vec<(i64, String, String)> {
    let rows = sqlx::query(
        "SELECT id, title, sort_title FROM read_series WHERE library_id = ?1 ORDER BY sort_title ASC",
    )
    .bind(library_id)
    .fetch_all(app.state.db.library())
    .await
    .expect("load series");
    rows.iter()
        .map(|row| {
            (
                row.try_get("id").unwrap(),
                row.try_get("title").unwrap(),
                row.try_get("sort_title").unwrap(),
            )
        })
        .collect()
}

pub(crate) async fn count(app: &TestApp, sql: &str, id: i64) -> i64 {
    sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql.to_owned()))
        .bind(id)
        .fetch_one(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("query {sql}: {err}"))
}

pub(crate) async fn media_count(app: &TestApp, sql: &str, id: i64) -> i64 {
    sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql.to_owned()))
        .bind(id)
        .fetch_one(app.state.db.media())
        .await
        .unwrap_or_else(|err| panic!("media query {sql}: {err}"))
}

pub(crate) async fn media_total(app: &TestApp, sql: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_one(app.state.db.media())
        .await
        .unwrap_or_else(|err| panic!("media query {sql}: {err}"))
}
