//! Integration tests for Watch HLS transcoding and session lifecycle across
//! the 3-tier isolated external bridge (`allow_subprocesses` gate, validation,
//! playlists, heartbeat, stop, and cross-account session isolation).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "external_bridge_support/mod.rs"]
mod bridge_support;
#[path = "common/mod.rs"]
mod common;

use axum::http::{Method, StatusCode, header};
use bridge_support::{BridgeHarness, create_key_via_http};
use serde_json::json;

async fn seed_playable_mkv(app: &common::TestApp) -> (i64, i64, i64) {
    let media_dir = app.dir.path().join("media");
    std::fs::create_dir_all(&media_dir).expect("create media dir");
    let media_path = media_dir.join("sample.mkv");
    std::fs::write(&media_path, b"placeholder-mkv-bytes").expect("write media file");
    let now_mtime = std::fs::metadata(&media_path)
        .expect("stat")
        .modified()
        .expect("mtime")
        .duration_since(std::time::UNIX_EPOCH)
        .expect("epoch")
        .as_nanos() as i64;
    let size = std::fs::metadata(&media_path).expect("stat").len() as i64;

    let db = app.state.db.library();
    let watch_lib: i64 = sqlx::query_scalar(
        "INSERT INTO libraries (name, space, kind, root_path, options_json, declarative, created_at)
         VALUES ('TranscodeWatch', 'watch', 'films', ?1, '{}', 0, 1) RETURNING id",
    )
    .bind(media_dir.to_string_lossy().as_ref())
    .fetch_one(db)
    .await
    .expect("insert watch lib");

    let item_id: i64 = sqlx::query_scalar(
        "INSERT INTO watch_items (library_id, kind, title, sort_title, duration_ms, added_at, updated_at)
         VALUES (?1, 'film', 'Transcode Film', 'transcode film', 18000, 1, 1) RETURNING id",
    )
    .bind(watch_lib)
    .fetch_one(db)
    .await
    .expect("insert item");

    let media_file_id: i64 = sqlx::query_scalar(
        "INSERT INTO watch_media_files (item_id, library_id, fs_path, fs_size, fs_mtime_ns, container, duration_ms, probe_version, probed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 'mkv', 18000, 1, 1) RETURNING id",
    )
    .bind(item_id)
    .bind(watch_lib)
    .bind(media_path.to_string_lossy().as_ref())
    .bind(size)
    .bind(now_mtime)
    .fetch_one(db)
    .await
    .expect("insert media file");

    sqlx::query(
        "INSERT INTO watch_streams (media_file_id, stream_index, kind, codec, width, height, is_default, is_forced, is_external)
         VALUES (?1, 0, 'video', 'hevc', 1920, 1080, 1, 0, 0)",
    )
    .bind(media_file_id)
    .execute(db)
    .await
    .expect("insert video stream");

    sqlx::query(
        "INSERT INTO watch_streams (media_file_id, stream_index, kind, codec, channels, language, is_default, is_forced, is_external)
         VALUES (?1, 1, 'audio', 'aac', 2, 'eng', 1, 0, 0)",
    )
    .bind(media_file_id)
    .execute(db)
    .await
    .expect("insert audio stream");

    (watch_lib, item_id, media_file_id)
}

#[tokio::test]
async fn external_bridge_denies_hls_when_subprocesses_disabled() {
    let h = BridgeHarness::start(false, false).await;
    let admin = h.app.setup_admin("admin", "AdminPass123!").await;
    let (watch_lib, item_id, _) = seed_playable_mkv(&h.app).await;

    let _ = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({
                "username": "alice",
                "password": "AlicePassword123!",
                "role": "member",
                "library_ids": [watch_lib],
            })),
        )
        .await;
    let alice = h.app.login("alice", "AlicePassword123!").await;
    let (st, key_json) = create_key_via_http(&alice, "alice-ext", &["read:watch"], true).await;
    assert_eq!(st, StatusCode::OK);
    let tok = key_json["token"].as_str().expect("token");

    let (st, _, _) = h
        .edge_req(
            Method::POST,
            &format!("/api/v1/watch/items/{item_id}/playback-info"),
            Some(tok),
            None,
            Some(json!({ "force_transcode": true })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);

    for (method, path) in [
        (
            Method::GET,
            "/api/v1/watch/stream/hls/valid_sid/master.m3u8",
        ),
        (
            Method::POST,
            "/api/v1/watch/playback/sessions/valid_sid/heartbeat",
        ),
        (Method::DELETE, "/api/v1/watch/playback/sessions/valid_sid"),
    ] {
        let (st, _, _) = h.edge_req(method, path, Some(tok), None, None).await;
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{path}");
    }

    h.shutdown().await;
}

#[tokio::test]
async fn external_bridge_allows_hls_lifecycle_with_owner_isolation() {
    let h = BridgeHarness::start(false, true).await;
    let admin = h.app.setup_admin("admin", "AdminPass123!").await;
    let (watch_lib, item_id, _) = seed_playable_mkv(&h.app).await;

    for user in ["alice", "bob"] {
        let resp = admin
            .post(
                "/api/v1/admin/users",
                Some(json!({
                    "username": user,
                    "password": "UserPassword123!",
                    "role": "member",
                    "library_ids": [watch_lib],
                })),
            )
            .await;
        assert_eq!(resp.status, StatusCode::OK);
    }
    let alice = h.app.login("alice", "UserPassword123!").await;
    let bob = h.app.login("bob", "UserPassword123!").await;

    let (_, alice_key) = create_key_via_http(&alice, "alice-ext", &["read:watch"], true).await;
    let (_, bob_key) = create_key_via_http(&bob, "bob-ext", &["read:watch"], true).await;
    let alice_tok = alice_key["token"].as_str().expect("alice token");
    let bob_tok = bob_key["token"].as_str().expect("bob token");

    // 1. playback-info preserves force_transcode and returns HLS URLs.
    let (st, info, _) = h
        .edge_req(
            Method::POST,
            &format!("/api/v1/watch/items/{item_id}/playback-info"),
            Some(alice_tok),
            None,
            Some(json!({
                "force_transcode": true,
                "supported_video_codecs": ["h264", "hevc"],
                "supported_containers": ["mp4", "mkv"]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "info={info}");
    let session_id = info["hls"]["session_id"]
        .as_str()
        .expect("hls.session_id")
        .to_owned();
    let master_url = info["hls"]["master_url"]
        .as_str()
        .expect("hls.master_url")
        .to_owned();
    let playlist_url = info["hls"]["playlist_url"]
        .as_str()
        .expect("hls.playlist_url")
        .to_owned();
    assert_eq!(info["tier"].as_str(), Some("sw_transcode"));

    // 2. master.m3u8 and stream.m3u8 serve VOD playlists with no-store.
    let (st, master_bytes, hdrs) = h
        .edge_req_raw(Method::GET, &master_url, Some(alice_tok), None, None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        hdrs.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("application/vnd.apple.mpegurl")
    );
    assert_eq!(
        hdrs.get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let master_text = String::from_utf8_lossy(&master_bytes);
    assert!(master_text.contains("stream.m3u8"), "master={master_text}");

    let (st, stream_bytes, _) = h
        .edge_req_raw(Method::GET, &playlist_url, Some(alice_tok), None, None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let stream_text = String::from_utf8_lossy(&stream_bytes);
    assert!(stream_text.contains("init.mp4"), "playlist={stream_text}");
    assert!(
        stream_text.contains("seg_00000.m4s"),
        "playlist={stream_text}"
    );

    // 3. Non-allowlisted HLS filenames are rejected.
    for bad in [
        "ffmpeg.log",
        "ffmpeg.m3u8",
        "seg_0000.m4s",
        "seg_00000.m4s.tmp",
    ] {
        let (st, _, _) = h
            .edge_req(
                Method::GET,
                &format!("/api/v1/watch/stream/hls/{session_id}/{bad}"),
                Some(alice_tok),
                None,
                None,
            )
            .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "bad hls file {bad}");
    }

    // 4. Heartbeat succeeds even when allow_writes = false.
    let hb_url = format!("/api/v1/watch/playback/sessions/{session_id}/heartbeat");
    let (st, hb, _) = h
        .edge_req(Method::POST, &hb_url, Some(alice_tok), None, None)
        .await;
    assert_eq!(st, StatusCode::OK, "hb={hb}");
    assert_eq!(hb["session_id"].as_str(), Some(session_id.as_str()));
    assert!(hb["expires_at"].as_i64().is_some());

    // 5. Cross-account isolation: Bob in the same library cannot read, heartbeat, or delete.
    let del_url = format!("/api/v1/watch/playback/sessions/{session_id}");
    for (method, path) in [
        (Method::GET, master_url.as_str()),
        (Method::POST, hb_url.as_str()),
        (Method::DELETE, del_url.as_str()),
    ] {
        let (st, _, _) = h.edge_req(method, path, Some(bob_tok), None, None).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "bob must not access {path}");
    }

    // 6. Owner DELETE stops the session and subsequent heartbeat returns 404.
    let (st, del_body, _) = h
        .edge_req(Method::DELETE, &del_url, Some(alice_tok), None, None)
        .await;
    assert_eq!(st, StatusCode::OK, "del={del_body}");
    assert_eq!(del_body["ok"].as_bool(), Some(true));

    let (st, _, _) = h
        .edge_req(Method::POST, &hb_url, Some(alice_tok), None, None)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    h.shutdown().await;
}
