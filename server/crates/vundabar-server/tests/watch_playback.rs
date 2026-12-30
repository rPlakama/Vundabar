//! Watch playback integration tests: planner tier negotiation, direct HTTP
//! Range streaming and fMP4 HLS session lifecycle.
//!
//! Rows are seeded directly into `library.db` (fixed ids, pointing at the
//! read-only fixtures in `tests/fixtures/watch-library`) so the playback
//! pipeline is tested independently of the scanner. Shared seeding helpers live
//! in `watch_playback_support`; ACL/CSRF coverage lives in `watch_subtitles.rs`
//! and `watch_playback_sessions.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

mod common;
mod watch_playback_support;

use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use common::{TestApp, TestClient, TestResponse};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tower::ServiceExt as _;
use watch_playback_support::{
    E01_ITEM, E01_MF, FILM_ITEM, FILM_MF, app_with_hw, expect_ok, fixture_path, fixture_tree,
    generate_synthetic_mkv, get_body_until_ok, playback_json, probe_duration_ms,
    probe_first_video_pts_ms, run_sql, seed_generated_episode, seed_library, seed_watch,
    session_dir, stop_session, wait_snapshot,
};

/// Send a request with arbitrary extra headers (Range / HEAD tests).
async fn send(
    app: &TestApp,
    client: &TestClient,
    method: Method,
    path: &str,
    extra: &[(&str, &str)],
) -> TestResponse {
    let mut builder = Request::builder().method(method).uri(path);
    if !client.cookies.is_empty() {
        builder = builder.header("cookie", &client.cookies);
    }
    for (name, value) in extra {
        builder = builder.header(*name, *value);
    }
    let request = builder.body(Body::empty()).unwrap();
    let response = app.app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers: HeaderMap = response.headers().clone();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    TestResponse {
        status,
        headers,
        body,
    }
}

async fn range_get(app: &TestApp, client: &TestClient, url: &str, value: &str) -> TestResponse {
    send(app, client, Method::GET, url, &[("range", value)]).await
}

async fn get_until(
    client: &TestClient,
    path: &str,
    timeout_ms: u64,
    ready: impl Fn(&TestResponse) -> bool,
) -> TestResponse {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let response = client.get(path).await;
        if ready(&response) {
            return response;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out polling {path}: {} {}",
            response.status,
            response.text()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn get_until_playlist(client: &TestClient, path: &str) -> TestResponse {
    let ready = |r: &TestResponse| {
        r.status == StatusCode::OK && r.text().contains("#EXTM3U") && r.text().contains("#EXTINF:")
    };
    get_until(client, path, 10_000, ready).await
}

async fn get_until_body(client: &TestClient, path: &str) -> TestResponse {
    get_until(client, path, 10_000, |r| {
        r.status == StatusCode::OK && !r.body.is_empty()
    })
    .await
}

#[tokio::test]
async fn playback_info_film_is_direct_play_with_external_subtitle_track() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;

    // An empty body is accepted as the default request.
    let info = playback_json(&admin, FILM_ITEM, None).await;
    assert_eq!(info["item_id"], FILM_ITEM);
    assert_eq!(info["media_file_id"], FILM_MF);
    assert_eq!(info["tier"], "direct_play");
    let direct = info["direct_url"].as_str().unwrap_or_default();
    let prefix = format!("/api/v1/watch/stream/direct/{FILM_MF}");
    assert!(direct == prefix || direct.starts_with(&format!("{prefix}?ticket=")));
    assert!(info["hls"].is_null() && info["hls_url"].is_null() && info["session_id"].is_null());
    assert!(info["reason"].as_str().unwrap().contains("mp4"));
    assert_eq!(info["duration_ms"], 1500);
    assert_eq!(info["selected_audio_index"], 1);
    assert!(info["selected_subtitle_index"].is_null());
    assert_eq!(info["video_streams"].as_array().unwrap().len(), 1);
    assert_eq!(info["video_streams"][0]["level"], 12);
    assert_eq!(info["audio_streams"].as_array().unwrap().len(), 1);
    assert_eq!(info["audio_streams"][0]["index"], 1);
    assert!(info["chapters"].as_array().unwrap().is_empty());
    assert!(info["segments"].as_array().unwrap().is_empty());
    assert!(info["fonts"].as_array().unwrap().is_empty());

    // The sibling `.srt` is discovered at plan time with synthetic index 1000.
    let tracks = info["subtitle_tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0]["index"], 1000);
    assert_eq!(tracks[0]["codec"], "subrip");
    assert_eq!(tracks[0]["format"], "vtt");
    assert_eq!(tracks[0]["requires_burn_in"], false);
    assert!(tracks[0]["language"].is_null());
    assert_eq!(
        tracks[0]["url"],
        format!("/api/v1/watch/subtitles/{FILM_MF}/1000")
    );
    let streams = info["subtitle_streams"].as_array().unwrap();
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0]["is_external"], true);
    assert_eq!(streams[0]["index"], 1000);

    // Explicit subtitle selection and the "off" sentinel.
    let body = json!({ "subtitle_stream_index": 1000 });
    let with_sub = playback_json(&admin, FILM_ITEM, Some(body)).await;
    assert_eq!(with_sub["selected_subtitle_index"], 1000);
    let off_body = json!({ "subtitle_stream_index": -1 });
    let off = playback_json(&admin, FILM_ITEM, Some(off_body)).await;
    assert!(off["selected_subtitle_index"].is_null());

    // Unknown audio index falls back to the default stream; direct play stays.
    let fallback_body = json!({ "audio_stream_index": 999 });
    let fallback = playback_json(&admin, FILM_ITEM, Some(fallback_body)).await;
    assert_eq!(fallback["selected_audio_index"], 1);
    assert_eq!(fallback["tier"], "direct_play");
}

#[tokio::test]
async fn playback_info_episode_remux_returns_tracks_fonts_and_hls() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;

    let info = playback_json(&admin, E01_ITEM, Some(json!({}))).await;
    assert_eq!(info["tier"], "remux");
    assert!(info["direct_url"].is_null());
    assert_eq!(info["item_id"], E01_ITEM);
    assert_eq!(info["media_file_id"], E01_MF);
    assert_eq!(info["duration_ms"], 1521);
    assert_eq!(info["selected_audio_index"], 1);
    assert!(info["selected_subtitle_index"].is_null());
    let reason = info["reason"].as_str().unwrap();
    assert!(
        reason.contains("mkv") && reason.contains("remux"),
        "reason: {reason}"
    );

    let hls = &info["hls"];
    let session_id = info["session_id"].as_str().unwrap().to_owned();
    assert_eq!(hls["session_id"], session_id.as_str());
    assert_eq!(hls["segment_format"], "fmp4");
    assert_eq!(hls["codecs"], "avc1.4D400C,mp4a.40.2");
    let master = format!("/api/v1/watch/stream/hls/{session_id}/master.m3u8");
    let playlist = format!("/api/v1/watch/stream/hls/{session_id}/stream.m3u8");
    assert_eq!(hls["master_url"], master.as_str());
    assert_eq!(hls["playlist_url"], playlist.as_str());
    assert_eq!(info["hls_url"], master.as_str());
    assert!(hls["expires_at"].as_i64().unwrap() > 0);

    let videos = info["video_streams"].as_array().unwrap();
    assert_eq!(videos.len(), 1);
    assert_eq!(videos[0]["index"], 0);
    assert_eq!(videos[0]["level"], 12);
    let audio = info["audio_streams"].as_array().unwrap();
    assert_eq!(audio.len(), 2);
    assert_eq!(audio[1]["index"], 2);
    assert_eq!(audio[1]["language"], "jpn");

    // Embedded subrip (3) + scanner-indexed external `.en.srt` (5), with no
    // synthetic duplicate for the sibling already persisted by the scanner.
    let tracks = info["subtitle_tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 2);
    let embedded = &tracks[0];
    assert_eq!(embedded["index"], 3);
    assert_eq!(embedded["codec"], "subrip");
    assert_eq!(embedded["language"], "eng");
    assert_eq!(embedded["title"], "English");
    assert_eq!(embedded["requires_burn_in"], false);
    assert_eq!(
        embedded["url"],
        format!("/api/v1/watch/subtitles/{E01_MF}/3")
    );
    let external = &tracks[1];
    assert_eq!(external["index"], 5);
    assert_eq!(external["language"], "en");
    assert_eq!(external["requires_burn_in"], false);
    assert_eq!(
        external["url"],
        format!("/api/v1/watch/subtitles/{E01_MF}/5")
    );
    let streams = info["subtitle_streams"].as_array().unwrap();
    assert_eq!(streams.len(), 2);
    assert_eq!(streams[0]["is_external"], false);
    assert_eq!(streams[1]["is_external"], true);

    let fonts = info["fonts"].as_array().unwrap();
    assert_eq!(fonts.len(), 1);
    assert_eq!(fonts[0]["index"], 0);
    assert_eq!(fonts[0]["file_name"], "Font.ttf");
    assert_eq!(fonts[0]["mime_type"], "font/ttf");
    assert_eq!(fonts[0]["url"], format!("/api/v1/watch/fonts/{E01_MF}/0"));

    let chapters = info["chapters"].as_array().unwrap();
    assert_eq!(chapters.len(), 2);
    assert_eq!(chapters[0]["title"], "Opening");
    assert_eq!(chapters[0]["start_ms"], 0);
    assert_eq!(chapters[0]["end_ms"], 750);
    assert_eq!(chapters[1]["title"], "Closing");
    assert_eq!(chapters[1]["start_ms"], 750);
    let segments = info["segments"].as_array().unwrap();
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0]["kind"], "intro");
    assert_eq!(segments[0]["start_ms"], 0);
    assert_eq!(segments[0]["end_ms"], 750);
    assert_eq!(segments[0]["source"], "auto");
    assert_eq!(segments[1]["kind"], "outro");
    assert_eq!(segments[1]["start_ms"], 750);

    // Session directory lives under transcode_dir with mode 0700 and is removed
    // when the session is stopped.
    let transcode_root = std::fs::canonicalize(&app.state.config.transcode_dir).unwrap();
    let session_dir = transcode_root.join(&session_id);
    assert!(session_dir.is_dir());
    // Lazy start: playback-info records the plan only; ffmpeg has not run yet.
    assert_eq!(std::fs::read_dir(&session_dir).unwrap().count(), 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&session_dir)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
    }
    stop_session(&admin, &session_id).await;
    assert!(
        !session_dir.exists(),
        "session directory must be removed on stop"
    );

    // Explicit subtitle selection.
    let picked = json!({ "subtitle_stream_index": 5 });
    let selected = playback_json(&admin, E01_ITEM, Some(picked)).await;
    assert_eq!(selected["selected_subtitle_index"], 5);
    stop_session(&admin, selected["session_id"].as_str().unwrap()).await;
}

#[tokio::test]
async fn playback_info_selects_audio_and_transcodes_unsupported_audio() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;

    // Non-default Japanese AAC track: still stream-copy remux, audio ordinal 1.
    let jpn_body = json!({ "audio_stream_index": 2 });
    let jpn = playback_json(&admin, E01_ITEM, Some(jpn_body)).await;
    assert_eq!(jpn["tier"], "remux");
    assert_eq!(jpn["selected_audio_index"], 2);
    assert_eq!(jpn["hls"]["codecs"], "avc1.4D400C,mp4a.40.2");
    stop_session(&admin, jpn["session_id"].as_str().unwrap()).await;

    // FLAC audio cannot be copied/decoded: audio-only transcode, video copy.
    run_sql(
        &app,
        "UPDATE watch_streams SET codec = 'flac' WHERE media_file_id = 2 AND kind = 'audio'",
    )
    .await;
    let flac_body = json!({ "audio_stream_index": 2 });
    let flac = playback_json(&admin, E01_ITEM, Some(flac_body)).await;
    assert_eq!(flac["tier"], "audio_transcode");
    assert_eq!(flac["selected_audio_index"], 2);
    assert_eq!(flac["hls"]["codecs"], "avc1.4D400C,mp4a.40.2");
    assert!(flac["reason"].as_str().unwrap().contains("flac"));
    stop_session(&admin, flac["session_id"].as_str().unwrap()).await;

    // Default audio FLAC in an MKV is also an audio transcode.
    let default_flac = playback_json(&admin, E01_ITEM, Some(json!({}))).await;
    assert_eq!(default_flac["tier"], "audio_transcode");
    assert_eq!(default_flac["selected_audio_index"], 1);
    stop_session(&admin, default_flac["session_id"].as_str().unwrap()).await;
}

#[tokio::test]
async fn playback_info_transcodes_video_in_software_and_hardware() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;

    // max_height downscale on a 180p source -> SwTranscode; the generated
    // ffmpeg args must actually produce playable fMP4 HLS output.
    let downscale = json!({ "max_height": 120 });
    let info = playback_json(&admin, E01_ITEM, Some(downscale)).await;
    assert_eq!(info["tier"], "sw_transcode");
    assert_eq!(info["hls"]["codecs"], "avc1.640028,mp4a.40.2");
    assert!(info["reason"].as_str().unwrap().contains("max_height 120"));
    let session_id = info["session_id"].as_str().unwrap().to_owned();
    let master = admin.get(info["hls"]["master_url"].as_str().unwrap()).await;
    assert_eq!(master.status, StatusCode::OK);
    assert!(master.text().contains("stream.m3u8"));
    let playlist = get_until_playlist(&admin, info["hls"]["playlist_url"].as_str().unwrap()).await;
    assert!(playlist.text().contains("seg_00000.m4s"));
    let init_url = format!("/api/v1/watch/stream/hls/{session_id}/init.mp4");
    let init = get_until_body(&admin, &init_url).await;
    assert_eq!(&init.body[4..8], b"ftyp");
    stop_session(&admin, &session_id).await;

    // Stopping a session while ffmpeg is still encoding kills the process and
    // removes the session directory.
    let running = playback_json(&admin, E01_ITEM, Some(json!({ "max_height": 120 }))).await;
    let running_id = running["session_id"].as_str().unwrap().to_owned();
    let master = admin
        .get(running["hls"]["master_url"].as_str().unwrap())
        .await;
    assert_eq!(master.status, StatusCode::OK);
    stop_session(&admin, &running_id).await;
    let running_dir = std::fs::canonicalize(&app.state.config.transcode_dir)
        .unwrap()
        .join(&running_id);
    assert!(
        !running_dir.exists(),
        "running session dir must be removed on stop"
    );

    // Unsupported source video codec -> SwTranscode without downscaling.
    run_sql(
        &app,
        "UPDATE watch_streams SET codec = 'mpeg4' WHERE media_file_id = 2 AND stream_index = 0",
    )
    .await;
    let mpeg4 = playback_json(&admin, E01_ITEM, Some(json!({}))).await;
    assert_eq!(mpeg4["tier"], "sw_transcode");
    assert!(mpeg4["reason"].as_str().unwrap().contains("mpeg4"));
    stop_session(&admin, mpeg4["session_id"].as_str().unwrap()).await;

    // Configured hardware encoder present in ffmpeg -> HwTranscode.
    let hw_app = app_with_hw("vaapi").await;
    let admin_hw = hw_app.setup_admin("admin", "password123").await;
    let hw_library: i64 = sqlx::query_scalar("SELECT id FROM libraries WHERE name = 'Watch'")
        .fetch_one(hw_app.state.db.library())
        .await
        .unwrap();
    seed_library(&hw_app, hw_library, &fixture_path("")).await;
    let downscale = json!({ "max_height": 120 });
    let hw = playback_json(&admin_hw, E01_ITEM, Some(downscale)).await;
    assert_eq!(hw["tier"], "hw_transcode");
    assert!(hw["reason"].as_str().unwrap().contains("vaapi"));
    assert_eq!(hw["hls"]["codecs"], "avc1.640028,mp4a.40.2");
    stop_session(&admin_hw, hw["session_id"].as_str().unwrap()).await;
}

#[tokio::test]
async fn direct_stream_supports_ranges_head_and_rejects_invalid_ranges() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let full = std::fs::read(&seed.film_path).unwrap();
    let total = full.len() as u64;
    let url = format!("/api/v1/watch/stream/direct/{FILM_MF}");

    // Full body.
    let response = admin.get(&url).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body.as_ref(), full.as_slice());
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("video/mp4")
    );
    assert_eq!(response.header("accept-ranges").as_deref(), Some("bytes"));
    assert_eq!(
        response.header("content-disposition").as_deref(),
        Some("inline")
    );
    assert_eq!(response.header("content-length"), Some(total.to_string()));

    // 0-99: 100 bytes starting with the MP4 `ftyp` atom.
    let response = range_get(&app, &admin, &url, "bytes=0-99").await;
    assert_eq!(response.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.body.len(), 100);
    assert_eq!(&response.body[..], &full[..100]);
    assert_eq!(&response.body[4..8], b"ftyp");
    assert_eq!(
        response.header("content-range"),
        Some(format!("bytes 0-99/{total}"))
    );
    assert_eq!(response.header("content-length"), Some("100".to_owned()));
    assert_eq!(response.header("accept-ranges").as_deref(), Some("bytes"));
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("video/mp4")
    );
    assert_eq!(
        response.header("content-disposition").as_deref(),
        Some("inline")
    );

    // Mid-file range.
    let response = range_get(&app, &admin, &url, "bytes=1000-1099").await;
    assert_eq!(response.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(&response.body[..], &full[1000..1100]);
    assert_eq!(
        response.header("content-range"),
        Some(format!("bytes 1000-1099/{total}"))
    );

    // Open-ended, suffix and clamped-end ranges.
    let tail_start = total - 20;
    let tail_range = format!("bytes={tail_start}-");
    let response = range_get(&app, &admin, &url, &tail_range).await;
    assert_eq!(response.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(&response.body[..], &full[tail_start as usize..]);
    let expected = format!("bytes {tail_start}-{}/{total}", total - 1);
    assert_eq!(response.header("content-range"), Some(expected));
    let response = range_get(&app, &admin, &url, "bytes=-50").await;
    assert_eq!(response.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(&response.body[..], &full[full.len() - 50..]);
    let expected = format!("bytes {}-{}/{total}", total - 50, total - 1);
    assert_eq!(response.header("content-range"), Some(expected));
    let clamp_start = total - 10;
    let clamp_range = format!("bytes={clamp_start}-999999");
    let response = range_get(&app, &admin, &url, &clamp_range).await;
    assert_eq!(response.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.body.len(), 10);
    let expected = format!("bytes {clamp_start}-{}/{total}", total - 1);
    assert_eq!(response.header("content-range"), Some(expected));

    // HEAD: headers only, full and ranged.
    let response = send(&app, &admin, Method::HEAD, &url, &[]).await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(response.body.is_empty());
    assert_eq!(response.header("content-length"), Some(total.to_string()));
    let response = send(&app, &admin, Method::HEAD, &url, &[("range", "bytes=0-99")]).await;
    assert_eq!(response.status, StatusCode::PARTIAL_CONTENT);
    assert!(response.body.is_empty());
    assert_eq!(response.header("content-length"), Some("100".to_owned()));
    assert_eq!(
        response.header("content-range"),
        Some(format!("bytes 0-99/{total}"))
    );

    // Unsatisfiable / malformed ranges -> 416 with `bytes */total`.
    for bad in [
        "bytes=999999-",
        "bytes=100-50",
        "bytes=abc",
        "bytes=0-1,5-6",
        "bytes=-0",
    ] {
        let response = range_get(&app, &admin, &url, bad).await;
        assert_eq!(
            response.status,
            StatusCode::RANGE_NOT_SATISFIABLE,
            "range {bad}"
        );
        assert_eq!(
            response.header("content-range"),
            Some(format!("bytes */{total}"))
        );
        assert_eq!(response.header("accept-ranges").as_deref(), Some("bytes"));
        assert!(response.body.is_empty());
    }

    // MKV is served as-is with the Matroska content type.
    let mkv_url = format!("/api/v1/watch/stream/direct/{E01_MF}");
    let mkv_size = std::fs::metadata(&seed.e01_path).unwrap().len();
    let response = admin.get(&mkv_url).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("video/x-matroska")
    );
    assert_eq!(
        response.header("content-length"),
        Some(mkv_size.to_string())
    );
    assert_eq!(response.body.len() as u64, mkv_size);
    let response = range_get(&app, &admin, &mkv_url, "bytes=0-15").await;
    assert_eq!(response.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.body.len(), 16);

    // Missing media / malformed id map to typed envelopes.
    let missing = admin.get("/api/v1/watch/stream/direct/999999").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.error_code().as_deref(), Some("not_found"));
    let bad_id = admin.get("/api/v1/watch/stream/direct/not-a-number").await;
    assert_eq!(bad_id.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_id.error_code().as_deref(), Some("bad_request"));
}

#[tokio::test]
async fn hls_session_lifecycle_serves_segments_and_cleans_up() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let before = fixture_tree(&seed.root);

    let info = playback_json(&admin, E01_ITEM, Some(json!({}))).await;
    assert_eq!(info["hls_start_ms"], 0);
    let session_id = info["session_id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/watch/stream/hls/{session_id}");
    let transcode_root = std::fs::canonicalize(&app.state.config.transcode_dir).unwrap();
    let session_dir = transcode_root.join(&session_id);

    // master.m3u8: static playlist. Playlists never start ffmpeg.
    let master = admin.get(&format!("{base}/master.m3u8")).await;
    assert_eq!(master.status, StatusCode::OK);
    assert_eq!(
        master.header("content-type").as_deref(),
        Some("application/vnd.apple.mpegurl")
    );
    assert_eq!(master.header("cache-control").as_deref(), Some("no-store"));
    let master_text = master.text();
    assert!(master_text.starts_with("#EXTM3U"));
    assert!(master_text.contains("#EXT-X-STREAM-INF:"));
    assert!(master_text.contains("BANDWIDTH="));
    assert!(master_text.contains("RESOLUTION=320x180"));
    assert!(master_text.contains("CODECS=\"avc1.4D400C,mp4a.40.2\""));
    assert!(master_text.lines().any(|line| line == "stream.m3u8"));

    // stream.m3u8: pre-computed full-timeline VOD playlist, returned
    // immediately with every declared segment and no ffmpeg process.
    let playlist = admin.get(&format!("{base}/stream.m3u8")).await;
    assert_eq!(playlist.status, StatusCode::OK);
    assert_eq!(
        playlist.header("content-type").as_deref(),
        Some("application/vnd.apple.mpegurl")
    );
    assert_eq!(
        playlist.header("cache-control").as_deref(),
        Some("no-store")
    );
    let playlist_text = playlist.text();
    assert_eq!(
        playlist_text,
        concat!(
            "#EXTM3U\n",
            "#EXT-X-VERSION:7\n",
            "#EXT-X-TARGETDURATION:6\n",
            "#EXT-X-MEDIA-SEQUENCE:0\n",
            "#EXT-X-PLAYLIST-TYPE:VOD\n",
            "#EXT-X-INDEPENDENT-SEGMENTS\n",
            "#EXT-X-MAP:URI=\"init.mp4\"\n",
            "#EXTINF:1.521000,\n",
            "seg_00000.m4s\n",
            "#EXT-X-ENDLIST\n",
        )
    );
    assert!(
        std::fs::read_dir(&session_dir).unwrap().next().is_none(),
        "playlist requests must not start ffmpeg or create files"
    );

    // init.mp4 -> ftyp; first segment -> styp; both are privately cacheable.
    let init = get_until_body(&admin, &format!("{base}/init.mp4")).await;
    assert_eq!(init.header("content-type").as_deref(), Some("video/mp4"));
    assert_eq!(
        init.header("cache-control").as_deref(),
        Some("private, max-age=3600")
    );
    assert!(init.body.len() > 100);
    assert_eq!(&init.body[4..8], b"ftyp");
    let segment = get_until_body(&admin, &format!("{base}/seg_00000.m4s")).await;
    assert_eq!(
        segment.header("content-type").as_deref(),
        Some("video/iso.segment")
    );
    assert_eq!(
        segment.header("cache-control").as_deref(),
        Some("private, max-age=3600")
    );
    assert!(segment.body.len() > 1_000);
    assert_eq!(&segment.body[4..8], b"styp");

    // Sessions list contains the live session; the metadata lease is 30 min.
    let sessions = expect_ok(
        &admin.get("/api/v1/watch/playback/sessions").await,
        "sessions list",
    );
    let list = sessions.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["id"], session_id.as_str());
    assert_eq!(list[0]["item_id"], E01_ITEM);
    assert_eq!(list[0]["media_file_id"], E01_MF);
    assert_eq!(list[0]["tier"], "remux");
    assert!(list[0]["created_at"].as_i64().unwrap() > 0);
    assert_eq!(
        list[0]["last_seen_at"].as_i64().unwrap() + 1_800_000,
        list[0]["expires_at"].as_i64().unwrap()
    );

    // Unknown session and unsafe/non-HLS filenames are typed 404s.
    let unknown = admin
        .get("/api/v1/watch/stream/hls/does-not-exist/master.m3u8")
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown.error_code().as_deref(), Some("not_found"));
    assert_eq!(
        unknown.json::<Value>()["error"]["details"]["state"],
        "expired",
        "missing HLS session must carry the expired lease state"
    );
    for bad in [
        "ffmpeg.log",
        "ffmpeg.m3u8",
        "seg_0000.m4s",
        "seg_00000.m4s.tmp",
    ] {
        let response = admin.get(&format!("{base}/{bad}")).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "file {bad}");
        assert_eq!(
            response.error_code().as_deref(),
            Some("not_found"),
            "file {bad}"
        );
    }
    // Segment indices outside the declared VOD playlist are an immediate 404
    // (1.5 s media declares exactly one segment).
    let missing = admin.get(&format!("{base}/seg_99999.m4s")).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.error_code().as_deref(), Some("not_found"));

    // DELETE stops the session and removes its temp directory.
    stop_session(&admin, &session_id).await;
    assert!(
        !session_dir.exists(),
        "session dir must be removed after DELETE"
    );
    let sessions = expect_ok(
        &admin.get("/api/v1/watch/playback/sessions").await,
        "sessions list after delete",
    );
    assert!(sessions.as_array().unwrap().is_empty());
    assert_eq!(
        admin.get(&format!("{base}/master.m3u8")).await.status,
        StatusCode::NOT_FOUND
    );
    let expired = admin.get(&format!("{base}/stream.m3u8")).await;
    assert_eq!(expired.status, StatusCode::NOT_FOUND);
    assert_eq!(expired.error_code().as_deref(), Some("not_found"));
    assert_eq!(
        expired.json::<Value>()["error"]["details"]["state"],
        "expired"
    );
    let expired_segment = admin.get(&format!("{base}/seg_00000.m4s")).await;
    assert_eq!(expired_segment.status, StatusCode::NOT_FOUND);
    assert_eq!(
        expired_segment.json::<Value>()["error"]["details"]["state"],
        "expired"
    );
    let delete_path = format!("/api/v1/watch/playback/sessions/{session_id}");
    let delete_again = admin.delete(&delete_path).await;
    assert_eq!(delete_again.status, StatusCode::NOT_FOUND);
    assert_eq!(delete_again.error_code().as_deref(), Some("not_found"));

    // Library roots stay strictly read-only.
    assert_eq!(before, fixture_tree(&seed.root));
}

#[tokio::test]
async fn vod_forward_seek_restarts_ffmpeg_at_start_number_and_keeps_movie_pts() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let media_dir = app.dir.path().join("generated");
    std::fs::create_dir_all(&media_dir).unwrap();
    // 84.0 s video + AAC priming tail (~21 ms) folds into 14 full 6 s segments.
    let path = generate_synthetic_mkv(&media_dir.join("seek84.mkv"), 84.0, 84.0, 2).await;
    let duration_ms = probe_duration_ms(&path).await;
    assert!(
        (84_000..=84_250).contains(&duration_ms),
        "generated duration {duration_ms}"
    );
    let (item_id, _mf) = seed_generated_episode(&app, seed.library_id, &path, duration_ms).await;

    // Software transcode: the first segment is produced on demand and a
    // forward jump is requested before FFmpeg reaches the target segment.
    let info = playback_json(&admin, item_id, Some(json!({ "force_transcode": true }))).await;
    assert_eq!(info["tier"], "sw_transcode");
    assert_eq!(info["hls_start_ms"], 0);
    assert_eq!(info["duration_ms"], duration_ms);
    let session_id = info["session_id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/watch/stream/hls/{session_id}");
    let dir = session_dir(&app, &session_id);

    // VOD playlist is immediate: 14 full 6 s segments (tiny AAC-priming tail
    // folded) + ENDLIST.
    let playlist = admin.get(&format!("{base}/stream.m3u8")).await;
    assert_eq!(playlist.status, StatusCode::OK, "{}", playlist.text());
    let text = playlist.text();
    assert!(text.contains("#EXT-X-PLAYLIST-TYPE:VOD"));
    assert!(text.contains("#EXT-X-ENDLIST"));
    for index in 0..14 {
        assert!(
            text.contains(&format!("seg_{index:05}.m4s")),
            "missing seg {index}"
        );
    }
    assert!(text.contains("#EXTINF:6.000000,\nseg_00013.m4s"));
    assert!(!text.contains("seg_00014.m4s"));
    assert!(
        std::fs::read_dir(&dir).unwrap().next().is_none(),
        "playlist must not start ffmpeg"
    );

    // First request starts FFmpeg at seg0.
    let seg0 = get_body_until_ok(&admin, &format!("{base}/seg_00000.m4s"), 20_000).await;
    assert_eq!(&seg0.body[4..8], b"styp");
    let snap = wait_snapshot(&app, &session_id, 5_000, "seg0 started", |s| {
        s.active_start_seg == 0 && s.highest_ready_seg.is_some()
    })
    .await;
    assert_eq!(snap.start_history, vec![0]);

    // Jump to seg12 (movie time 72 s): beyond the active window -> FFmpeg is
    // restarted with `-start_number 12 -ss 72` while keeping real PTS.
    let seg12 = get_body_until_ok(&admin, &format!("{base}/seg_00012.m4s"), 20_000).await;
    assert_eq!(&seg12.body[4..8], b"styp");
    let snap = wait_snapshot(&app, &session_id, 5_000, "seg12 restarted run", |s| {
        s.active_start_seg == 12 && s.complete_segments.contains(&12)
    })
    .await;
    assert_eq!(snap.start_history, vec![0, 12]);
    assert_eq!(snap.last_requested_seg, 12);
    let pts = probe_first_video_pts_ms(&dir, 12).await;
    assert!(
        (71_700..=72_300).contains(&pts),
        "seg12 first video PTS {pts} ms, expected ~72000"
    );
    stop_session(&admin, &session_id).await;
    assert!(!dir.exists());

    // `start_position_ms` only selects the initial on-demand segment:
    // `hls_start_ms` stays 0 and the very first request spawns `-start_number 12`.
    let resumed = playback_json(
        &admin,
        item_id,
        Some(json!({ "force_transcode": true, "start_position_ms": 72_000 })),
    )
    .await;
    assert_eq!(resumed["hls_start_ms"], 0);
    let resumed_id = resumed["session_id"].as_str().unwrap().to_owned();
    let resumed_base = format!("/api/v1/watch/stream/hls/{resumed_id}");
    let resumed_dir = session_dir(&app, &resumed_id);
    let init = get_body_until_ok(&admin, &format!("{resumed_base}/init.mp4"), 20_000).await;
    assert_eq!(&init.body[4..8], b"ftyp");
    assert_eq!(
        init.header("cache-control").as_deref(),
        Some("private, max-age=3600")
    );
    let seg12 = get_body_until_ok(&admin, &format!("{resumed_base}/seg_00012.m4s"), 20_000).await;
    assert_eq!(&seg12.body[4..8], b"styp");
    let snap = wait_snapshot(&app, &resumed_id, 5_000, "resumed initial seg", |s| {
        s.active_start_seg == 12 && s.highest_ready_seg.is_some_and(|h| h >= 12)
    })
    .await;
    assert_eq!(snap.start_history, vec![12]);
    assert_eq!(snap.last_requested_seg, 12);
    let pts = probe_first_video_pts_ms(&resumed_dir, 12).await;
    assert!(
        (71_700..=72_300).contains(&pts),
        "resumed seg12 first video PTS {pts} ms, expected ~72000"
    );
    stop_session(&admin, &resumed_id).await;
}
