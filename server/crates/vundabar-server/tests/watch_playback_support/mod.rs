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
use std::time::Duration;

use serde_json::Value;
use vundabar_server::startup_trace::StartupTrace;
use vundabar_server::watch::playback::vod_runner::RunnerSnapshot;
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
    let pv = vundabar_probe::PROBE_SCHEMA_VERSION;
    format!(
        r#"
INSERT INTO watch_items (id, library_id, kind, title, sort_title, duration_ms, added_at, updated_at) VALUES
 (1, {library_id}, 'film', 'Test Film', 'Test Film', 1500, 1000, 1000),
 (2, {library_id}, 'episode', 'Test Show S01E01', 'Test Show S01E01', 1521, 1000, 1000);
INSERT INTO watch_media_files (id, item_id, library_id, fs_path, fs_size, fs_mtime_ns, container, duration_ms, width, height, video_codec, audio_codec, probed_at, probe_version) VALUES
 (1, 1, {library_id}, '{film}', {film_size}, 0, 'mp4', 1500, 320, 180, 'h264', 'aac', 1000, {pv}),
 (2, 2, {library_id}, '{e01}', {e01_size}, 0, 'mkv', 1521, 320, 180, 'h264', 'aac', 1000, {pv});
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

// ---------------------------------------------------------------------------
// Generated media fixtures (never committed, never inside library roots)
// ---------------------------------------------------------------------------

/// Resolve the `ffmpeg`/`ffprobe` pair the server would use.
pub fn ffmpeg_bin() -> String {
    std::env::var("VUNDABAR_FFMPEG")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "ffmpeg".to_owned())
}

pub fn ffprobe_bin() -> String {
    std::env::var("VUNDABAR_FFPROBE")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| {
            let ffmpeg = ffmpeg_bin();
            match Path::new(&ffmpeg)
                .file_name()
                .and_then(|name| name.to_str())
            {
                Some(name) if name.contains("ffmpeg") => {
                    ffmpeg.replace(name, &name.replace("ffmpeg", "ffprobe"))
                }
                _ => "ffprobe".to_owned(),
            }
        })
}

async fn run_ffmpeg(args: &[String], what: &str) {
    let output = tokio::process::Command::new(ffmpeg_bin())
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .unwrap_or_else(|err| panic!("spawn ffmpeg for {what}: {err}"));
    assert!(
        output.status.success(),
        "ffmpeg {what} failed ({:?}): {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Generate a synthetic H.264/AAC Matroska file (160x90 @ 24 fps, closed GOP
/// every `gop_secs` seconds so 6 s VOD boundaries land on keyframes).
///
/// `video_secs` and `audio_secs` are independent so tests can reproduce an
/// audio tail past the video end.
pub async fn generate_synthetic_mkv(
    path: &Path,
    video_secs: f64,
    audio_secs: f64,
    gop_secs: u32,
) -> PathBuf {
    let gop_frames = 24 * gop_secs;
    let args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        format!("testsrc2=size=160x90:rate=24:duration={video_secs}"),
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        format!("sine=frequency=440:sample_rate=48000:duration={audio_secs}"),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "ultrafast".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-g".into(),
        gop_frames.to_string(),
        "-keyint_min".into(),
        gop_frames.to_string(),
        "-sc_threshold".into(),
        "0".into(),
        "-bf".into(),
        "0".into(),
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "64k".into(),
        path.to_string_lossy().into_owned(),
    ];
    run_ffmpeg(&args, "generate synthetic mkv").await;
    path.to_path_buf()
}

/// Generate a long synthetic Matroska file cheaply: encode one short blue
/// 160x90/24 fps/2 s-GOP base segment, then stream-copy concatenate it
/// `repeats` times (closed-GOP keyframes stay aligned to 6 s boundaries).
pub async fn generate_long_mkv(
    base_dir: &Path,
    path: &Path,
    base_secs: f64,
    repeats: u32,
) -> PathBuf {
    let base = base_dir.join("long-base.mkv");
    let gop_frames = 48u32;
    let args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        format!("color=c=blue:size=160x90:rate=24:duration={base_secs}"),
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        format!("sine=frequency=440:sample_rate=48000:duration={base_secs}"),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "ultrafast".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-g".into(),
        gop_frames.to_string(),
        "-keyint_min".into(),
        gop_frames.to_string(),
        "-sc_threshold".into(),
        "0".into(),
        "-bf".into(),
        "0".into(),
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "48k".into(),
        base.to_string_lossy().into_owned(),
    ];
    run_ffmpeg(&args, "generate long base mkv").await;
    let base_abs = std::fs::canonicalize(&base).unwrap();
    let list = base_dir.join("long-concat.txt");
    let mut text = String::new();
    for _ in 0..repeats {
        text.push_str(&format!("file '{}'\n", base_abs.display()));
    }
    std::fs::write(&list, text).unwrap();
    let concat_args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-f".into(),
        "concat".into(),
        "-safe".into(),
        "0".into(),
        "-i".into(),
        list.to_string_lossy().into_owned(),
        "-c".into(),
        "copy".into(),
        path.to_string_lossy().into_owned(),
    ];
    run_ffmpeg(&concat_args, "concat long mkv").await;
    path.to_path_buf()
}

/// Probe a media file's container duration in milliseconds.
pub async fn probe_duration_ms(path: &Path) -> i64 {
    let output = tokio::process::Command::new(ffprobe_bin())
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(path)
        .output()
        .await
        .unwrap_or_else(|err| panic!("spawn ffprobe: {err}"));
    assert!(output.status.success(), "ffprobe duration failed");
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let seconds: f64 = text
        .parse()
        .unwrap_or_else(|_| panic!("bad ffprobe duration: {text}"));
    (seconds * 1000.0).round() as i64
}

/// First video packet PTS (ms) of `init.mp4 + seg_NNNNN.m4s`, proving the
/// segment starts on the real movie timeline (`-copyts` + `-ss N*6`).
pub async fn probe_first_video_pts_ms(session_dir: &Path, segment: u32) -> i64 {
    let init = std::fs::read(session_dir.join("init.mp4")).unwrap();
    let seg = std::fs::read(session_dir.join(format!("seg_{segment:05}.m4s"))).unwrap();
    let probe_path = session_dir.join(format!("probe-{segment:05}.mp4"));
    let mut bytes = init;
    bytes.extend_from_slice(&seg);
    std::fs::write(&probe_path, bytes).unwrap();
    let output = tokio::process::Command::new(ffprobe_bin())
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time",
            "-of",
            "csv=p=0",
        ])
        .arg(&probe_path)
        .output()
        .await
        .unwrap_or_else(|err| panic!("spawn ffprobe: {err}"));
    let _ = std::fs::remove_file(&probe_path);
    assert!(output.status.success(), "ffprobe packets failed");
    let text = String::from_utf8_lossy(&output.stdout);
    let first = text
        .lines()
        .next()
        .and_then(|line| line.split(',').next())
        .and_then(|raw| raw.trim().parse::<f64>().ok())
        .unwrap_or_else(|| panic!("no video PTS in probe output: {text}"));
    (first * 1000.0).round() as i64
}

/// Seed one generated MKV as a standalone Watch item/media file (auto ids)
/// under `library_id`, with a default H.264 video + AAC audio stream row.
pub async fn seed_generated_episode(
    app: &TestApp,
    library_id: i64,
    media_path: &Path,
    duration_ms: i64,
) -> (i64, i64) {
    let path = std::fs::canonicalize(media_path).unwrap();
    let size = std::fs::metadata(&path).unwrap().len() as i64;
    let item = sqlx::query(
        "INSERT INTO watch_items (library_id, kind, title, sort_title, duration_ms, added_at, updated_at)
         VALUES (?1, 'episode', 'Generated Fixture', 'Generated Fixture', ?2, 1000, 1000)",
    )
    .bind(library_id)
    .bind(duration_ms)
    .execute(app.state.db.library())
    .await
    .unwrap();
    let item_id = item.last_insert_rowid();
    let media = sqlx::query(
        "INSERT INTO watch_media_files (item_id, library_id, fs_path, fs_size, fs_mtime_ns, container, duration_ms, width, height, video_codec, audio_codec, probed_at, probe_version)
         VALUES (?1, ?2, ?3, ?4, 0, 'mkv', ?5, 160, 90, 'h264', 'aac', 1000, ?6)",
    )
    .bind(item_id)
    .bind(library_id)
    .bind(path.to_string_lossy().into_owned())
    .bind(size)
    .bind(duration_ms)
    .bind(vundabar_probe::PROBE_SCHEMA_VERSION)
    .execute(app.state.db.library())
    .await
    .unwrap();
    let media_id = media.last_insert_rowid();
    sqlx::query(
        "INSERT INTO watch_streams (media_file_id, stream_index, kind, codec, profile, language, title, width, height, channels, bitrate, level, is_default, is_forced, is_external, ext_path) VALUES
         (?1, 0, 'video', 'h264', 'Main', NULL, NULL, 160, 90, NULL, NULL, 12, 1, 0, 0, NULL),
         (?1, 1, 'audio', 'aac', 'LC', 'eng', NULL, NULL, NULL, 2, 64000, NULL, 1, 0, 0, NULL)",
    )
    .bind(media_id)
    .execute(app.state.db.library())
    .await
    .unwrap();
    (item_id, media_id)
}

// ---------------------------------------------------------------------------
// VOD runner / session helpers
// ---------------------------------------------------------------------------

/// Canonical session transcode directory (`transcode_dir/<session_id>`).
pub fn session_dir(app: &TestApp, session_id: &str) -> PathBuf {
    std::fs::canonicalize(&app.state.config.transcode_dir)
        .unwrap()
        .join(session_id)
}

/// Poll a GET until it returns 200 with a non-empty body (e.g. a segment the
/// runner is producing via FFmpeg); panics with the last response on timeout.
pub async fn get_body_until_ok(client: &TestClient, path: &str, timeout_ms: u64) -> TestResponse {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let response = client.get(path).await;
        if response.status == axum::http::StatusCode::OK && !response.body.is_empty() {
            return response;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for 200 body from {path}: {} {}",
            response.status,
            response.text()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Poll the runner snapshot until `ready`; panics with the last snapshot on
/// timeout.
pub async fn wait_snapshot(
    app: &TestApp,
    session_id: &str,
    timeout_ms: u64,
    what: &str,
    ready: impl Fn(&RunnerSnapshot) -> bool,
) -> RunnerSnapshot {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let snapshot = match app.state.transcode.runner_snapshot(session_id).await {
            Some(snapshot) => snapshot,
            None => panic!("session {session_id} vanished while waiting for {what}"),
        };
        if ready(&snapshot) {
            return snapshot;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}; last snapshot: {snapshot:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Run the deterministic sweeper at `now_ms() + delta_ms`.
pub async fn sweep_after(app: &TestApp, delta_ms: i64) {
    let now = vundabar_server::db::now_ms().saturating_add(delta_ms);
    app.state.transcode.sweep_idle_at(now).await;
}
