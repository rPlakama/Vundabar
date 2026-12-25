//! Shared helpers for the Watch playback integration test binaries
//! (`watch_playback.rs`, `watch_playback_contract.rs`,
//! `watch_playback_sessions.rs`): deterministic `library.db` seeding against
//! the read-only fixture library, custom hardware-config apps and typed JSON
//! playback/session request helpers.
#![allow(
    dead_code,
    reason = "shared helpers used by a subset of the Watch playback test binaries"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use vundabar_server::startup_trace::StartupTrace;
use vundabar_server::{build_app, build_state};

use super::common::{TestApp, TestClient, TestResponse};

pub const FIXTURE_MOVIE: &str = "Films/Test Film (2020)/Test Film (2020).mp4";
pub const FIXTURE_EPISODE: &str = "Series/Test Show/Season 01/Test.Show.S01E01.1080p.mkv";
pub const FIXTURE_EPISODE_SRT: &str = "Series/Test Show/Season 01/Test.Show.S01E01.en.srt";
pub const FILM_ITEM: i64 = 1;
pub const FILM_MF: i64 = 1;
pub const E01_ITEM: i64 = 2;
pub const E01_MF: i64 = 2;

/// Seeded ids + canonical fixture paths.
pub struct Seed {
    pub root: PathBuf,
    pub film_path: PathBuf,
    pub e01_path: PathBuf,
    pub library_id: i64,
}

#[must_use]
pub fn fixture_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/fixtures/watch-library")
        .join(relative)
}

pub async fn run_sql(app: &TestApp, sql: &str) {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_owned()))
        .execute(app.state.db.library())
        .await
        .unwrap();
}

pub fn sql_literal(value: &str) -> String {
    value.replace('\'', "''")
}

/// Seed the film (item/media id 1) and E01 (item/media id 2):
/// - film: H.264 Main L1.2 + AAC stereo, no DB subtitle row (sibling `.srt`
///   is discovered at plan time with synthetic index 1000);
/// - E01: MKV with two AAC audio tracks, embedded subrip (index 3), font
///   attachment stream (index 4) + scanner-persisted external `.en.srt` row
///   (index 5), two chapters, intro/outro segments and one attachment row.
fn seed_sql(library_id: i64, root: &Path) -> String {
    let canon = |rel: &str| std::fs::canonicalize(root.join(rel)).unwrap();
    let film_path = canon(FIXTURE_MOVIE);
    let e01_path = canon(FIXTURE_EPISODE);
    let ext_path = canon(FIXTURE_EPISODE_SRT);
    let film_size = std::fs::metadata(&film_path).unwrap().len();
    let e01_size = std::fs::metadata(&e01_path).unwrap().len();
    let film = sql_literal(&film_path.to_string_lossy());
    let e01 = sql_literal(&e01_path.to_string_lossy());
    let ext = sql_literal(&ext_path.to_string_lossy());
    format!(
        r#"
INSERT INTO watch_items (id, library_id, kind, title, sort_title, duration_ms, added_at, updated_at) VALUES
 (1, {library_id}, 'film', 'Test Film', 'Test Film', 1500, 1000, 1000),
 (2, {library_id}, 'episode', 'Test Show S01E01', 'Test Show S01E01', 1521, 1000, 1000);
INSERT INTO watch_media_files (id, item_id, library_id, fs_path, fs_size, fs_mtime_ns, container, duration_ms, width, height, video_codec, audio_codec, probed_at) VALUES
 (1, 1, {library_id}, '{film}', {film_size}, 0, 'mp4', 1500, 320, 180, 'h264', 'aac', 1000),
 (2, 2, {library_id}, '{e01}', {e01_size}, 0, 'mkv', 1521, 320, 180, 'h264', 'aac', 1000);
INSERT INTO watch_streams (media_file_id, stream_index, kind, codec, profile, language, title, width, height, channels, bitrate, level, is_default, is_forced, is_external, ext_path) VALUES
 (1, 0, 'video', 'h264', 'Main', NULL, NULL, 320, 180, NULL, NULL, 12, 1, 0, 0, NULL),
 (1, 1, 'audio', 'aac', 'LC', 'eng', NULL, NULL, NULL, 2, 64000, NULL, 1, 0, 0, NULL),
 (2, 0, 'video', 'h264', 'Main', NULL, NULL, 320, 180, NULL, NULL, 12, 1, 0, 0, NULL),
 (2, 1, 'audio', 'aac', 'LC', 'eng', 'English', NULL, NULL, 2, NULL, NULL, 1, 0, 0, NULL),
 (2, 2, 'audio', 'aac', 'LC', 'jpn', 'Japanese', NULL, NULL, 2, NULL, NULL, 0, 0, 0, NULL),
 (2, 3, 'subtitle', 'subrip', NULL, 'eng', 'English', NULL, NULL, NULL, NULL, NULL, 0, 0, 0, NULL),
 (2, 4, 'attachment', 'font/ttf', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 0, 0, 0, NULL),
 (2, 5, 'subtitle', 'subrip', NULL, 'en', NULL, NULL, NULL, NULL, NULL, NULL, 0, 0, 1, '{ext}');
INSERT INTO watch_chapters (media_file_id, start_ms, end_ms, title) VALUES (2, 0, 750, 'Opening'), (2, 750, 1500, 'Closing');
INSERT INTO watch_segments (media_file_id, kind, start_ms, end_ms, source) VALUES (2, 'intro', 0, 750, 'auto'), (2, 'outro', 750, 1500, 'auto');
INSERT INTO watch_attachments (media_file_id, attachment_index, stream_index, file_name, mime_type) VALUES (2, 0, 4, 'Font.ttf', 'font/ttf');
"#
    )
}

pub async fn seed_library(app: &TestApp, library_id: i64, root: &Path) -> Seed {
    let root = std::fs::canonicalize(root).unwrap();
    run_sql(app, &seed_sql(library_id, &root)).await;
    Seed {
        film_path: root.join(FIXTURE_MOVIE),
        e01_path: root.join(FIXTURE_EPISODE),
        root,
        library_id,
    }
}

pub async fn seed_watch(app: &TestApp) -> Seed {
    let root = std::fs::canonicalize(fixture_path("")).unwrap();
    let library_id = app
        .insert_library("Watch", "watch", "films", &root.to_string_lossy())
        .await;
    seed_library(app, library_id, &root).await
}

/// Seed the declarative fixture library created by [`app_with_hw`] (it already
/// exists at startup, so only the playback rows are inserted).
pub async fn seed_declarative_watch(app: &TestApp) -> Seed {
    let library_id: i64 = sqlx::query_scalar("SELECT id FROM libraries WHERE name = 'Watch'")
        .fetch_one(app.state.db.library())
        .await
        .unwrap();
    seed_library(app, library_id, &fixture_path("")).await
}

/// Build a `TestApp` whose YAML config sets `hw_transcode` and declares the
/// fixture root as a Watch library.
pub async fn app_with_hw(hw: &str) -> TestApp {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fixtures = fixture_path("");
    let yaml = format!(
        "storage: {{ data_dir: \"{root}/data\", cache_dir: \"{root}/cache\", transcode_dir: \"{root}/transcode\" }}\n\
         hw_transcode: \"{hw}\"\n\
         declarative_libraries:\n  - {{ name: \"Watch\", space: watch, kind: films, root_path: \"{fixtures}\" }}\n",
        root = root.display(),
        fixtures = fixtures.display(),
    );
    let config =
        vundabar_server::config::Config::from_yaml_and_env(Some(&yaml), &|_| None).unwrap();
    let state = build_state(config, &StartupTrace::new(false))
        .await
        .unwrap();
    let app = build_app(Arc::clone(&state));
    TestApp { state, app, dir }
}

pub fn fixture_tree(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.path().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

pub fn expect_ok(response: &TestResponse, what: &str) -> Value {
    assert_eq!(
        response.status,
        axum::http::StatusCode::OK,
        "{what} failed: {} {}",
        response.status,
        response.text()
    );
    response.json()
}

/// Parse the `error` envelope (code/message/details) from an error response.
pub fn error_envelope(response: &TestResponse) -> Value {
    response.json::<Value>()["error"].clone()
}

pub async fn playback_response(client: &TestClient, item_id: i64, body: Value) -> TestResponse {
    let path = format!("/api/v1/watch/items/{item_id}/playback-info");
    client.post(&path, Some(body)).await
}

pub async fn playback_json(client: &TestClient, item_id: i64, body: Option<Value>) -> Value {
    let path = format!("/api/v1/watch/items/{item_id}/playback-info");
    let response = client.post(&path, body).await;
    expect_ok(&response, "playback-info")
}

pub async fn stop_session(client: &TestClient, session_id: &str) {
    let response = client
        .delete(&format!("/api/v1/watch/playback/sessions/{session_id}"))
        .await;
    expect_ok(&response, "delete session");
}

/// Plan one item, stop the HLS session it opened (if any) and return the plan.
pub async fn plan_stopped(client: &TestClient, item_id: i64, body: Value) -> Value {
    let info = playback_json(client, item_id, Some(body)).await;
    if let Some(session_id) = info["session_id"].as_str() {
        stop_session(client, session_id).await;
    }
    info
}
