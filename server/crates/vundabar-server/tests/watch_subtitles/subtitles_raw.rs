//! Raw subtitle extraction and concurrency tests split from
//! `watch_subtitles.rs` (via `#[path] mod subtitles_raw;`) to keep both test
//! files under the 800-LOC modularity cap: untouched `?format=raw` ASS for
//! `jassub`, embedded ASS/WebVTT conversion cached outside the library, and
//! coalesced concurrent cold-cache extraction.

use std::path::{Path, PathBuf};

use crate::common::TestApp;
use crate::{
    CUSTOM_ASS, E01_MF, FILM_MF, expect_ok, fixture_tree, run_sql, seed_watch, sql_literal,
};

/// FFmpeg binary the server itself would run (respects `VUNDABAR_FFMPEG`).
fn ffmpeg_bin() -> String {
    std::env::var("VUNDABAR_FFMPEG")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "ffmpeg".to_owned())
}

/// Build a tiny temporary MKV holding one embedded ASS track at stream index 0
/// (via the same FFmpeg the server runs), so embedded raw-ASS extraction can be
/// exercised without touching the shared read-only fixture library.
fn build_embedded_ass_mkv(dir: &Path) -> PathBuf {
    let source = dir.join("ass-source.ass");
    std::fs::write(&source, CUSTOM_ASS).unwrap();
    let mkv = dir.join("Ass.Film.mkv");
    let output = std::process::Command::new(ffmpeg_bin())
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-y",
            "-f",
            "ass",
            "-i",
        ])
        .arg(&source)
        .args(["-c:s", "copy", "-f", "matroska"])
        .arg(&mkv)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "building embedded ASS MKV failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    mkv
}

/// One-film library whose only media file is an MKV with an embedded ASS
/// subtitle track at stream index 0.
fn embedded_ass_sql(library_id: i64, mkv: &Path) -> String {
    let mkv = std::fs::canonicalize(mkv).unwrap();
    let size = std::fs::metadata(&mkv).unwrap().len();
    let path = sql_literal(&mkv.to_string_lossy());
    format!(
        r#"
INSERT INTO watch_items (id, library_id, kind, title, sort_title, duration_ms, added_at, updated_at) VALUES (1, {library_id}, 'film', 'ASS Film', 'ASS Film', 1500, 1000, 1000);
INSERT INTO watch_media_files (id, item_id, library_id, fs_path, fs_size, fs_mtime_ns, container, duration_ms, width, height, video_codec, audio_codec, probed_at) VALUES (1, 1, {library_id}, '{path}', {size}, 0, 'mkv', 1500, 320, 180, 'h264', 'aac', 1000);
INSERT INTO watch_streams (media_file_id, stream_index, kind, codec, language, title, is_default, is_external) VALUES (1, 0, 'subtitle', 'ass', 'eng', 'English ASS', 1, 0);
"#
    )
}

#[tokio::test]
async fn embedded_ass_serves_raw_script_and_webvtt_and_caches_outside_library() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let library_dir = app.dir.path().join("ass-library");
    std::fs::create_dir_all(&library_dir).unwrap();
    let mkv = build_embedded_ass_mkv(&library_dir);
    let library_id = app
        .insert_library("ASS", "watch", "films", &library_dir.to_string_lossy())
        .await;
    run_sql(&app, &embedded_ass_sql(library_id, &mkv)).await;
    let before = fixture_tree(&library_dir);
    let cache_root = std::fs::canonicalize(&app.state.config.cache_dir)
        .unwrap()
        .join("subtitles");

    // Raw ASS comes back untouched with the jassub MIME type.
    let raw_url = format!("/api/v1/watch/subtitles/{FILM_MF}/0?format=raw");
    let raw = admin.get(&raw_url).await;
    let raw_body = expect_ok(&raw, "embedded raw ASS");
    assert_eq!(
        raw.header("content-type").as_deref(),
        Some("text/x-ssa; charset=utf-8")
    );
    assert_eq!(
        raw.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        raw.header("cache-control").as_deref(),
        Some("private, max-age=300")
    );
    assert!(
        raw_body.contains("[Script Info]"),
        "raw ASS keeps the script header: {raw_body}"
    );
    assert!(
        raw_body.contains("Dialogue: 0,0:00:00.00,0:00:00.70,Default,,0,0,0,,Ass cue from sibling"),
        "raw ASS keeps the dialogue line: {raw_body}"
    );
    assert!(
        !raw_body.starts_with("WEBVTT"),
        "raw extraction must not convert to WebVTT: {raw_body}"
    );
    let raw_cache = cache_root.join(format!("{FILM_MF}-0.raw.ass"));
    assert!(
        raw_cache.is_file(),
        "embedded raw ASS must be cached at {raw_cache:?}"
    );
    assert_eq!(std::fs::read_to_string(&raw_cache).unwrap(), raw_body);
    assert_eq!(
        expect_ok(&admin.get(&raw_url).await, "cached embedded raw ASS"),
        raw_body,
        "second raw request is served from the raw cache"
    );

    // The default format still converts the embedded ASS track to sanitized
    // WebVTT (ASS headers and dialogue commands do not leak into the cues).
    let vtt = admin
        .get(&format!("/api/v1/watch/subtitles/{FILM_MF}/0"))
        .await;
    let vtt_body = expect_ok(&vtt, "embedded ASS to WebVTT");
    assert_eq!(
        vtt.header("content-type").as_deref(),
        Some("text/vtt; charset=utf-8")
    );
    assert!(vtt_body.starts_with("WEBVTT"), "{vtt_body}");
    assert!(
        vtt_body.contains("Ass cue from sibling"),
        "converted ASS cue: {vtt_body}"
    );
    assert!(
        !vtt_body.contains("[Script Info]") && !vtt_body.contains("Dialogue:"),
        "WebVTT must not contain raw ASS headers: {vtt_body}"
    );

    assert_eq!(
        before,
        fixture_tree(&library_dir),
        "subtitle extraction must not write into the library"
    );
}

#[tokio::test]
async fn concurrent_subtitle_requests_all_succeed_and_share_the_cache() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;
    let url = format!("/api/v1/watch/subtitles/{E01_MF}/3");

    // Fire a burst of identical cold-cache requests; single-flight coalesces
    // them onto one FFmpeg extraction and every caller must get the same VTT.
    let mut handles = Vec::new();
    for _ in 0..8 {
        let client = admin.clone();
        let url = url.clone();
        handles.push(tokio::spawn(async move { client.get(&url).await }));
    }
    let mut bodies = Vec::new();
    for handle in handles {
        let response = handle.await.unwrap();
        bodies.push(expect_ok(&response, "concurrent subtitle"));
    }
    let first = bodies.first().cloned().unwrap();
    assert!(first.starts_with("WEBVTT"), "{first}");
    assert!(
        first.contains("Embedded subtitle cue one."),
        "coalesced body: {first}"
    );
    assert!(
        bodies.iter().all(|body| *body == first),
        "every coalesced response must match"
    );

    // Exactly one cache row and one published VTT artifact were produced.
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM subtitle_cache WHERE media_file_id = ?1 AND stream_index = 3",
    )
    .bind(E01_MF)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(rows, 1, "coalesced extraction must record one cache row");
    let cache_root = std::fs::canonicalize(&app.state.config.cache_dir)
        .unwrap()
        .join("subtitles");
    let vtt_files: Vec<_> = std::fs::read_dir(&cache_root)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".vtt"))
        .collect();
    assert_eq!(
        vtt_files.len(),
        1,
        "single-flight must publish one VTT cache file: {vtt_files:?}"
    );
    assert!(
        vtt_files[0].path().starts_with(&cache_root),
        "cache artifact must live outside the library"
    );

    // The cache-hit path after the burst returns the same body without
    // touching the live extraction pipeline.
    let cached = admin.get(&url).await;
    assert_eq!(expect_ok(&cached, "cached subtitle after burst"), first);
}

#[tokio::test]
async fn batch_raw_extraction_populates_all_embedded_ass_tracks_in_one_pass() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let library_dir = app.dir.path().join("multi-ass-library");
    std::fs::create_dir_all(&library_dir).unwrap();
    let en_src = library_dir.join("en.ass");
    let pt_src = library_dir.join("pt.ass");
    let pt_ass = CUSTOM_ASS.replace("Ass cue from sibling", "Legenda em portugues");
    std::fs::write(&en_src, CUSTOM_ASS).unwrap();
    std::fs::write(&pt_src, &pt_ass).unwrap();
    let mkv = library_dir.join("Multi.Ass.Episode.mkv");
    let output = std::process::Command::new(ffmpeg_bin())
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-y",
            "-f",
            "ass",
            "-i",
        ])
        .arg(&en_src)
        .args(["-f", "ass", "-i"])
        .arg(&pt_src)
        .args([
            "-map", "0:0", "-map", "1:0", "-c:s", "copy", "-f", "matroska",
        ])
        .arg(&mkv)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "building multi-ASS MKV failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let library_id = app
        .insert_library(
            "MultiASS",
            "watch",
            "series",
            &library_dir.to_string_lossy(),
        )
        .await;
    let canon = std::fs::canonicalize(&mkv).unwrap();
    let size = std::fs::metadata(&canon).unwrap().len();
    let path = sql_literal(&canon.to_string_lossy());
    run_sql(
        &app,
        &format!(
            r#"
INSERT INTO watch_items (id, library_id, kind, title, sort_title, duration_ms, added_at, updated_at) VALUES (1, {library_id}, 'episode', 'Multi ASS Ep', 'Multi ASS Ep', 1500, 1000, 1000);
INSERT INTO watch_media_files (id, item_id, library_id, fs_path, fs_size, fs_mtime_ns, container, duration_ms, width, height, video_codec, audio_codec, probed_at) VALUES (1, 1, {library_id}, '{path}', {size}, 0, 'mkv', 1500, 320, 180, 'h264', 'aac', 1000);
INSERT INTO watch_streams (media_file_id, stream_index, kind, codec, language, title, is_default, is_external) VALUES
 (1, 0, 'subtitle', 'ass', 'eng', 'CR_English', 1, 0),
 (1, 1, 'subtitle', 'ass', 'por', 'CR_Portuguese(Brazil)', 0, 0);
"#
        ),
    )
    .await;

    let cache_root = std::fs::canonicalize(&app.state.config.cache_dir)
        .unwrap()
        .join("subtitles");
    // Request only stream 0; single-pass batch extraction must cache BOTH stream 0 and stream 1.
    let en_body = expect_ok(
        &admin.get("/api/v1/watch/subtitles/1/0?format=raw").await,
        "english raw ASS",
    );
    assert!(en_body.contains("Ass cue from sibling"), "{en_body}");
    let pt_cache = cache_root.join("1-1.raw.ass");
    assert!(
        pt_cache.is_file(),
        "sibling embedded track 1 must already be cached from single-pass extraction at {pt_cache:?}"
    );
    let pt_body = expect_ok(
        &admin.get("/api/v1/watch/subtitles/1/1?format=raw").await,
        "portuguese raw ASS",
    );
    assert!(pt_body.contains("Legenda em portugues"), "{pt_body}");
}
