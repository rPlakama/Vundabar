//! HLS playback session lifecycle tests: 30-minute metadata lease heartbeat,
//! 90-second FFmpeg child parking vs metadata expiry (`sweep_idle_at` test
//! clock), SIGSTOP/SIGCONT runway throttling, behind-playhead segment pruning
//! and seek-back restart, end-of-stream 404 mapping, `details.state = "expired"`
//! on missing/invalid/expired sessions, and auth/scope/ACL/CSRF enforcement.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

mod common;
mod watch_playback_support;

use std::time::Duration;

use axum::http::StatusCode;
use common::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};
use vundabar_server::db::now_ms;
use watch_playback_support::{
    E01_ITEM, error_envelope, expect_ok, generate_long_mkv, generate_synthetic_mkv,
    get_body_until_ok, playback_json, probe_duration_ms, probe_first_video_pts_ms,
    seed_generated_episode, seed_watch, session_dir, stop_session, sweep_after, wait_snapshot,
};

fn assert_missing_expired(response: &TestResponse, what: &str) {
    assert_eq!(
        response.status,
        StatusCode::NOT_FOUND,
        "{what}: {}",
        response.text()
    );
    assert_eq!(
        response.error_code().as_deref(),
        Some("not_found"),
        "{what}"
    );
    let envelope = error_envelope(response);
    assert_eq!(envelope["details"]["state"], "expired", "{what}");
}

async fn create_key(admin: &TestClient, name: &str, scopes: &[&str]) -> String {
    let response = admin
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({ "name": name, "scopes": scopes })),
        )
        .await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "create api key failed: {} {}",
        response.status,
        response.text()
    );
    response.json::<Value>()["token"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn heartbeat_refreshes_lease_and_missing_sessions_report_expired_state() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;

    let info = playback_json(&admin, E01_ITEM, Some(json!({}))).await;
    let session_id = info["session_id"].as_str().unwrap().to_owned();
    let first_expiry = info["hls"]["expires_at"].as_i64().unwrap();
    let heartbeat_url = format!("/api/v1/watch/playback/sessions/{session_id}/heartbeat");

    // Heartbeat refreshes the 30 minute metadata lease and returns the new expiry.
    tokio::time::sleep(Duration::from_millis(60)).await;
    let beat = admin.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(beat.status, StatusCode::OK, "{}", beat.text());
    let beat_json: Value = beat.json();
    assert_eq!(
        beat_json.as_object().unwrap().len(),
        2,
        "heartbeat DTO shape: {beat_json}"
    );
    assert_eq!(beat_json["session_id"], session_id.as_str());
    let refreshed_expiry = beat_json["expires_at"].as_i64().unwrap();
    assert!(
        refreshed_expiry > first_expiry,
        "heartbeat must extend the lease: {first_expiry} -> {refreshed_expiry}"
    );
    let remaining = refreshed_expiry - now_ms();
    assert!(
        (1_799_000..=1_800_500).contains(&remaining),
        "heartbeat expiry should be ~30 min from now, got {remaining} ms"
    );

    // Session listing reflects the refreshed lease (listing does not touch it).
    let listed = expect_ok(
        &admin.get("/api/v1/watch/playback/sessions").await,
        "sessions list",
    );
    let rows = listed.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], session_id.as_str());
    assert_eq!(rows[0]["expires_at"], refreshed_expiry);
    assert_eq!(
        rows[0]["last_seen_at"].as_i64().unwrap() + 1_800_000,
        refreshed_expiry
    );

    // A second heartbeat on the live session does not regress the expiry.
    let again = admin.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.text());
    let again_expiry = again.json::<Value>()["expires_at"].as_i64().unwrap();
    assert!(again_expiry >= refreshed_expiry);

    // Explicit stop: heartbeat + HLS lookups now carry state=expired.
    stop_session(&admin, &session_id).await;
    let missing = admin.post(&heartbeat_url, Some(json!({}))).await;
    assert_missing_expired(&missing, "heartbeat after stop");
    for url in [
        format!("/api/v1/watch/stream/hls/{session_id}/master.m3u8"),
        format!("/api/v1/watch/stream/hls/{session_id}/stream.m3u8"),
        format!("/api/v1/watch/stream/hls/{session_id}/init.mp4"),
        format!("/api/v1/watch/stream/hls/{session_id}/seg_00000.m4s"),
    ] {
        assert_missing_expired(&admin.get(&url).await, &url);
    }

    // Unknown and invalid-shaped ids are indistinguishable from an expired
    // session: same 404 not_found + state=expired details.
    let long_id = "x".repeat(80);
    for id in ["does-not-exist", long_id.as_str()] {
        let heartbeat = format!("/api/v1/watch/playback/sessions/{id}/heartbeat");
        assert_missing_expired(&admin.post(&heartbeat, Some(json!({}))).await, &heartbeat);
        let hls = format!("/api/v1/watch/stream/hls/{id}/master.m3u8");
        assert_missing_expired(&admin.get(&hls).await, &hls);
    }
}

#[tokio::test]
async fn heartbeat_and_hls_sessions_enforce_auth_acl_and_csrf() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let anonymous = app.client();

    let info = playback_json(&admin, E01_ITEM, Some(json!({}))).await;
    let session_id = info["session_id"].as_str().unwrap().to_owned();
    let heartbeat_url = format!("/api/v1/watch/playback/sessions/{session_id}/heartbeat");

    // Unauthenticated heartbeat is 401.
    let anon = anonymous.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(
        (anon.status, anon.error_code().as_deref()),
        (StatusCode::UNAUTHORIZED, Some("unauthorized"))
    );

    // Member without a library grant: CSRF is checked before the ACL (401),
    // then the session ACL denies with 403.
    let member_id = app.insert_account("viewer", "memberpass1", "member").await;
    let member = app.login("viewer", "memberpass1").await;
    let denied_no_csrf = member
        .without_csrf()
        .post(&heartbeat_url, Some(json!({})))
        .await;
    assert_eq!(
        (
            denied_no_csrf.status,
            denied_no_csrf.error_code().as_deref()
        ),
        (StatusCode::UNAUTHORIZED, Some("invalid_csrf"))
    );
    let denied = member.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(
        (denied.status, denied.error_code().as_deref()),
        (StatusCode::FORBIDDEN, Some("forbidden"))
    );

    // After a library grant the member can heartbeat, but cookie sessions
    // still require CSRF on the POST.
    app.grant_access(member_id, seed.library_id).await;
    let granted_no_csrf = member
        .without_csrf()
        .post(&heartbeat_url, Some(json!({})))
        .await;
    assert_eq!(
        (
            granted_no_csrf.status,
            granted_no_csrf.error_code().as_deref()
        ),
        (StatusCode::UNAUTHORIZED, Some("invalid_csrf"))
    );
    let granted = member.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(granted.status, StatusCode::OK, "{}", granted.text());
    assert_eq!(granted.json::<Value>()["session_id"], session_id.as_str());

    // Grant does not turn a missing session into a 403/500: still 404 expired
    // (distinguishable from ACL and auth failures).
    let missing_hls = member
        .get("/api/v1/watch/stream/hls/does-not-exist/master.m3u8")
        .await;
    assert_missing_expired(&missing_hls, "granted member missing HLS session");

    // Bearer key without read:watch is rejected on heartbeat with 403.
    let read_read_key = create_key(&admin, "read-read", &["read:read"]).await;
    let read_read = anonymous.with_bearer(&read_read_key);
    let no_scope = read_read.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(
        (no_scope.status, no_scope.error_code().as_deref()),
        (StatusCode::FORBIDDEN, Some("forbidden"))
    );
    assert_eq!(
        error_envelope(&no_scope)["details"]["required_scope"],
        "read:watch"
    );

    // Bearer key carrying admin + read:watch can heartbeat without CSRF.
    let admin_key = create_key(&admin, "admin-watch", &["admin", "read:watch"]).await;
    let admin_bearer = anonymous.with_bearer(&admin_key);
    let bearer_beat = admin_bearer.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(bearer_beat.status, StatusCode::OK, "{}", bearer_beat.text());

    // Unauthenticated HLS playlist/segment lookups stay 401 (not 404 expired).
    let anon_master = anonymous
        .get(&format!(
            "/api/v1/watch/stream/hls/{session_id}/master.m3u8"
        ))
        .await;
    assert_eq!(
        (anon_master.status, anon_master.error_code().as_deref()),
        (StatusCode::UNAUTHORIZED, Some("unauthorized"))
    );
}

/// Linux `/proc/<pid>/stat` process state (first char after the comm field).
fn proc_state(pid: u32) -> Option<char> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    rest.trim_start().chars().next()
}

#[tokio::test]
async fn child_parks_after_ninety_seconds_and_respawns_on_next_segment() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let media_dir = app.dir.path().join("generated");
    std::fs::create_dir_all(&media_dir).unwrap();
    let path = generate_long_mkv(&media_dir, &media_dir.join("park12m.mkv"), 60.0, 12).await;
    let (item_id, _mf) = seed_generated_episode(&app, seed.library_id, &path, 720_000).await;

    let info = playback_json(
        &admin,
        item_id,
        Some(json!({ "supported_audio_codecs": ["opus"] })),
    )
    .await;
    assert_eq!(info["tier"], "audio_transcode");
    assert_eq!(info["hls_start_ms"], 0);
    let session_id = info["session_id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/watch/stream/hls/{session_id}");
    let dir = session_dir(&app, &session_id);
    let heartbeat = format!("/api/v1/watch/playback/sessions/{session_id}/heartbeat");

    // First segment starts the FFmpeg child and leaves it encoding ahead.
    let seg0 = get_body_until_ok(&admin, &format!("{base}/seg_00000.m4s"), 20_000).await;
    assert_eq!(&seg0.body[4..8], b"styp");
    let running = wait_snapshot(&app, &session_id, 5_000, "child running", |s| {
        s.child_running
    })
    .await;
    assert_eq!(running.active_start_seg, 0);
    assert_eq!(running.start_history, vec![0]);

    // A heartbeat refreshes metadata only: 90 s without an init/segment
    // request still parks the child (permit released, 0 % CPU), while the
    // session metadata and on-disk segments stay alive.
    let beat = admin.post(&heartbeat, Some(json!({}))).await;
    assert_eq!(beat.status, StatusCode::OK, "{}", beat.text());
    sweep_after(&app, 91_000).await;
    let parked = wait_snapshot(&app, &session_id, 5_000, "child parked", |s| {
        !s.child_running
    })
    .await;
    assert!(!parked.paused_pid, "parking clears the stopped-pid flag");
    assert_eq!(parked.active_start_seg, 0);
    assert_eq!(parked.start_history, vec![0]);
    assert!(dir.join("init.mp4").is_file(), "init.mp4 survives parking");
    assert!(
        dir.join("seg_00000.m4s").is_file(),
        "segments survive parking"
    );
    let sessions = expect_ok(
        &admin.get("/api/v1/watch/playback/sessions").await,
        "sessions list after park",
    );
    assert_eq!(sessions.as_array().unwrap().len(), 1);
    assert_eq!(
        admin.get(&format!("{base}/stream.m3u8")).await.status,
        StatusCode::OK
    );
    assert_eq!(
        admin.get(&format!("{base}/init.mp4")).await.status,
        StatusCode::OK
    );

    // The next missing segment transparently respawns FFmpeg at that segment
    // (`-start_number N` + `-ss N*6`), without reloading the session.
    let next = parked.highest_ready_seg.unwrap_or(0) + 2;
    assert!(
        next < 120,
        "next segment {next} must stay inside the playlist"
    );
    let respawned = get_body_until_ok(&admin, &format!("{base}/seg_{next:05}.m4s"), 20_000).await;
    assert_eq!(&respawned.body[4..8], b"styp");
    let snap = wait_snapshot(&app, &session_id, 5_000, "respawned at next segment", |s| {
        s.active_start_seg == next
    })
    .await;
    assert_eq!(snap.start_history.last().copied(), Some(next));
    assert_eq!(snap.last_requested_seg, next);
    assert!(
        snap.child_running,
        "respawned child should encode: {snap:?}"
    );

    // 30 minutes without any session access reaps metadata + temp directory;
    // the expired session then behaves exactly like any other lost lease.
    sweep_after(&app, 1_800_001).await;
    assert!(
        app.state
            .transcode
            .runner_snapshot(&session_id)
            .await
            .is_none()
    );
    assert!(!dir.exists(), "expired session directory must be removed");
    assert_missing_expired(
        &admin.get(&format!("{base}/stream.m3u8")).await,
        "stream after metadata expiry",
    );
    assert_missing_expired(
        &admin.post(&heartbeat, Some(json!({}))).await,
        "heartbeat after metadata expiry",
    );
    let list = expect_ok(
        &admin.get("/api/v1/watch/playback/sessions").await,
        "sessions list after expiry",
    );
    assert!(list.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn throttle_sends_sigstop_at_runway_and_sigcont_when_playhead_nears_head() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let media_dir = app.dir.path().join("generated");
    std::fs::create_dir_all(&media_dir).unwrap();
    let path = generate_long_mkv(&media_dir, &media_dir.join("throttle12m.mkv"), 60.0, 12).await;
    let (item_id, _mf) = seed_generated_episode(&app, seed.library_id, &path, 720_000).await;

    let info = playback_json(
        &admin,
        item_id,
        Some(json!({ "supported_audio_codecs": ["opus"] })),
    )
    .await;
    assert_eq!(info["tier"], "audio_transcode");
    let session_id = info["session_id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/watch/stream/hls/{session_id}");
    let dir = session_dir(&app, &session_id);

    let seg0 = get_body_until_ok(&admin, &format!("{base}/seg_00000.m4s"), 20_000).await;
    assert_eq!(&seg0.body[4..8], b"styp");

    // The 1 s sweeper computes ahead = highest_ready - last_requested and
    // sends SIGSTOP at 15 segments (~90 s) ahead.
    let paused = wait_snapshot(&app, &session_id, 30_000, "SIGSTOP at runway", |s| {
        s.paused_pid
    })
    .await;
    let head = paused
        .highest_ready_seg
        .expect("head is known while paused");
    assert!(head >= 15, "paused at head {head}, expected >= 15");
    assert_eq!(paused.last_requested_seg, 0);
    assert!(paused.child_running);
    let pid = paused.child_pid.expect("live child pid");
    assert_eq!(
        proc_state(pid),
        Some('T'),
        "FFmpeg must be SIGSTOP-stopped (process state T)"
    );

    // A request near the head updates last_requested (ahead <= 8) and sends
    // SIGCONT; the already-complete segment streams from disk immediately.
    let target = head.saturating_sub(5);
    assert!(target > 0 && target < head);
    let near = get_body_until_ok(&admin, &format!("{base}/seg_{target:05}.m4s"), 10_000).await;
    assert_eq!(&near.body[4..8], b"styp");
    let resumed = wait_snapshot(&app, &session_id, 5_000, "SIGCONT near head", |s| {
        !s.paused_pid && s.last_requested_seg == target
    })
    .await;
    assert!(
        resumed.child_running,
        "child should still be encoding: {resumed:?}"
    );
    // The OS-level process leaves the stopped state (or exits).
    let resumed_pid = resumed.child_pid.expect("live child pid");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        match proc_state(resumed_pid) {
            Some('T') if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Some('T') => panic!("FFmpeg stayed stopped after SIGCONT"),
            _ => break,
        }
    }

    stop_session(&admin, &session_id).await;
    assert!(!dir.exists(), "stop must remove the session dir");
}

#[tokio::test]
async fn pruned_seek_back_segment_restarts_ffmpeg_and_keeps_init() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let media_dir = app.dir.path().join("generated");
    std::fs::create_dir_all(&media_dir).unwrap();
    let path = generate_synthetic_mkv(&media_dir.join("rewind80.mkv"), 80.0, 80.0, 2).await;
    let duration_ms = probe_duration_ms(&path).await;
    let (item_id, _mf) = seed_generated_episode(&app, seed.library_id, &path, duration_ms).await;

    let info = playback_json(&admin, item_id, Some(json!({}))).await;
    assert_eq!(info["tier"], "remux");
    let session_id = info["session_id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/watch/stream/hls/{session_id}");
    let dir = session_dir(&app, &session_id);

    // Produce the whole 80 s remux (14 segments) from segment 0 and let the
    // child reach EOF; the internal state then knows every segment is complete.
    let seg0 = get_body_until_ok(&admin, &format!("{base}/seg_00000.m4s"), 20_000).await;
    assert_eq!(&seg0.body[4..8], b"styp");
    let done = wait_snapshot(&app, &session_id, 10_000, "remux reached EOF", |s| {
        s.clean_exit && s.highest_ready_seg == Some(13)
    })
    .await;
    assert_eq!(done.start_history, vec![0]);
    assert!(done.complete_segments.starts_with(&[0, 1, 2, 3, 4]));

    // Jump ahead to seg12 (movie 72 s): served from disk, and the behind-
    // playhead window deletes segments 0..3 (`K + 8 < 12`), keeping 4..13 and
    // never deleting init.mp4.
    let seg12 = admin.get(&format!("{base}/seg_00012.m4s")).await;
    assert_eq!(seg12.status, StatusCode::OK, "{}", seg12.text());
    assert_eq!(&seg12.body[4..8], b"styp");
    let pruned = wait_snapshot(&app, &session_id, 5_000, "behind-playhead prune", |s| {
        s.last_requested_seg == 12 && s.complete_segments == (4..=13).collect::<Vec<_>>()
    })
    .await;
    assert_eq!(
        pruned.active_start_seg, 0,
        "pruning does not reset active_start"
    );
    assert_eq!(
        pruned.highest_ready_seg,
        Some(13),
        "pruning does not reset head"
    );
    for gone in 0..=3 {
        assert!(
            !dir.join(format!("seg_{gone:05}.m4s")).exists(),
            "seg_{gone:05} must be pruned"
        );
    }
    assert!(
        dir.join("seg_00004.m4s").is_file(),
        "8 segments behind are kept"
    );
    assert!(dir.join("init.mp4").is_file(), "init.mp4 is never pruned");

    // Seeking back to the pruned seg2 (a hole) restarts FFmpeg at `-start_number 2
    // -ss 12` and regenerates it on the real movie timeline.
    let seg2 = get_body_until_ok(&admin, &format!("{base}/seg_00002.m4s"), 20_000).await;
    assert_eq!(&seg2.body[4..8], b"styp");
    let restarted = wait_snapshot(&app, &session_id, 5_000, "rewind restart at seg2", |s| {
        s.active_start_seg == 2 && s.complete_segments.contains(&2)
    })
    .await;
    assert_eq!(restarted.start_history, vec![0, 2]);
    assert_eq!(restarted.last_requested_seg, 2);
    assert!(dir.join("init.mp4").is_file());
    let pts = probe_first_video_pts_ms(&dir, 2).await;
    assert!(
        (11_700..=12_400).contains(&pts),
        "seg2 first video PTS {pts} ms, expected ~12000"
    );
    stop_session(&admin, &session_id).await;
    assert!(!dir.exists());
}

#[tokio::test]
async fn missing_declared_tail_after_clean_exit_reports_end_of_stream() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let media_dir = app.dir.path().join("generated");
    std::fs::create_dir_all(&media_dir).unwrap();
    // 36.0 s video + 36.5 s audio: FFmpeg reaches video EOF at 36 s and packs
    // the audio tail into seg_00005, so the declared tail (0.521 s, seg 6)
    // never exists even though the clean run succeeded.
    let path = generate_synthetic_mkv(&media_dir.join("audiotail.mkv"), 36.0, 36.5, 2).await;
    let duration_ms = probe_duration_ms(&path).await;
    assert!(
        (36_500..=36_560).contains(&duration_ms),
        "generated duration {duration_ms}"
    );
    let (item_id, _mf) = seed_generated_episode(&app, seed.library_id, &path, duration_ms).await;

    let info = playback_json(&admin, item_id, Some(json!({}))).await;
    assert_eq!(info["tier"], "remux");
    let session_id = info["session_id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/watch/stream/hls/{session_id}");
    let dir = session_dir(&app, &session_id);

    // Playlist declares 7 segments; the final one carries the 521 ms remainder.
    let playlist = admin.get(&format!("{base}/stream.m3u8")).await;
    assert_eq!(playlist.status, StatusCode::OK);
    let text = playlist.text();
    assert!(text.contains("#EXTINF:6.000000,\nseg_00005.m4s"), "{text}");
    assert!(text.contains("#EXTINF:0.521000,\nseg_00006.m4s"), "{text}");
    assert!(!text.contains("seg_00007.m4s"));

    // Normal playback from seg0 produces seg0..5 and exits cleanly.
    let seg0 = get_body_until_ok(&admin, &format!("{base}/seg_00000.m4s"), 20_000).await;
    assert_eq!(&seg0.body[4..8], b"styp");
    let done = wait_snapshot(&app, &session_id, 10_000, "clean EOF at seg5", |s| {
        s.clean_exit && s.highest_ready_seg == Some(5)
    })
    .await;
    assert_eq!(done.start_history, vec![0]);

    // The declared tail is a typed 404 `end_of_stream` — not a 503 retry loop,
    // not a respawn at/after EOF, and distinct from `expired`.
    let tail = admin.get(&format!("{base}/seg_00006.m4s")).await;
    assert_eq!(tail.status, StatusCode::NOT_FOUND, "{}", tail.text());
    assert_eq!(tail.error_code().as_deref(), Some("not_found"));
    let envelope = error_envelope(&tail);
    assert_eq!(envelope["details"]["state"], "end_of_stream");
    assert_eq!(envelope["details"]["segment_index"], 6);
    assert_eq!(envelope["details"]["session_id"], session_id.as_str());
    // The session itself is still alive: only the declared tail is missing.
    assert_eq!(
        admin.get(&format!("{base}/master.m3u8")).await.status,
        StatusCode::OK
    );
    assert_eq!(
        admin.get(&format!("{base}/stream.m3u8")).await.status,
        StatusCode::OK
    );
    let snap = wait_snapshot(&app, &session_id, 2_000, "still clean-exited", |s| {
        s.clean_exit && !s.child_running
    })
    .await;
    assert_eq!(snap.start_history, vec![0], "EOS must not respawn FFmpeg");
    assert!(dir.join("init.mp4").is_file());
    stop_session(&admin, &session_id).await;
    assert!(!dir.exists());
}
