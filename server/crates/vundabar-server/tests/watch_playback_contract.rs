//! Watch playback planner contract tests: preferred audio language precedence,
//! ISO 639-1/639-2 language matching, subtitle auto modes (`auto`, `always`,
//! `forced`, `off`), image-subtitle burn-in handling, client-supported audio
//! codecs and the software-transcode override.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

mod common;
mod watch_playback_support;

use common::TestApp;
use serde_json::json;
use watch_playback_support::{
    E01_ITEM, FILM_ITEM, app_with_hw, get_body_until_ok, plan_stopped, playback_json, run_sql,
    seed_declarative_watch, seed_watch, session_dir, stop_session,
};

#[tokio::test]
async fn preferred_audio_language_precedence_and_iso_code_matching() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;

    // E01: audio index 1 = eng (default), index 2 = jpn.
    let jpn = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "preferred_audio_language": "ja" }),
    )
    .await;
    assert_eq!(jpn["selected_audio_index"], 2, "ja matches jpn track");
    assert!(jpn["reason"].as_str().unwrap().contains("non-default"));

    let jpn_639_2 = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "preferred_audio_language": "jpn" }),
    )
    .await;
    assert_eq!(jpn_639_2["selected_audio_index"], 2);

    // Case-insensitive + primary-subtag matching: `EN-us` matches `eng`.
    let en = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "preferred_audio_language": "EN-us" }),
    )
    .await;
    assert_eq!(en["selected_audio_index"], 1);

    // Valid explicit index beats preferred language.
    let explicit = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "audio_stream_index": 2, "preferred_audio_language": "eng" }),
    )
    .await;
    assert_eq!(explicit["selected_audio_index"], 2);

    // Invalid explicit index falls through to preferred language.
    let invalid_explicit = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "audio_stream_index": 999, "preferred_audio_language": "ja" }),
    )
    .await;
    assert_eq!(invalid_explicit["selected_audio_index"], 2);

    // Unmatched preferred language falls back to the default-flagged stream.
    let unmatched = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "preferred_audio_language": "de" }),
    )
    .await;
    assert_eq!(unmatched["selected_audio_index"], 1);

    // Two matching tracks: the default-flagged match wins over the first match.
    run_sql(
        &app,
        "UPDATE watch_streams SET language = 'jpn', is_default = 0 WHERE media_file_id = 2 AND stream_index = 1;
         UPDATE watch_streams SET language = 'jpn', is_default = 1 WHERE media_file_id = 2 AND stream_index = 2;",
    )
    .await;
    let default_match = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "preferred_audio_language": "ja" }),
    )
    .await;
    assert_eq!(default_match["selected_audio_index"], 2);

    // With no default flag, the first matching stream wins.
    run_sql(
        &app,
        "UPDATE watch_streams SET is_default = 0 WHERE media_file_id = 2 AND kind = 'audio'",
    )
    .await;
    let first_match = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "preferred_audio_language": "ja" }),
    )
    .await;
    assert_eq!(first_match["selected_audio_index"], 1);
    let first_stream = plan_stopped(&admin, E01_ITEM, json!({})).await;
    assert_eq!(first_stream["selected_audio_index"], 1);
}

#[tokio::test]
async fn subtitle_auto_mode_respects_default_forced_and_preferred_language() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;
    // Track 3 = jpn, track 5 = en; both plain text, non-default, non-forced.
    run_sql(
        &app,
        "UPDATE watch_streams SET language = 'jpn' WHERE media_file_id = 2 AND stream_index = 3",
    )
    .await;

    // Auto only considers default/forced tracks: preferred-language plain
    // tracks are ignored.
    let auto_preferred = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "preferred_subtitle_language": "en" }),
    )
    .await;
    assert!(auto_preferred["selected_subtitle_index"].is_null());
    let auto_absent = plan_stopped(&admin, E01_ITEM, json!({})).await;
    assert!(auto_absent["selected_subtitle_index"].is_null());

    // Track 3 = default jpn, track 5 = forced en.
    run_sql(
        &app,
        "UPDATE watch_streams SET is_default = 1 WHERE media_file_id = 2 AND stream_index = 3;
         UPDATE watch_streams SET is_forced = 1 WHERE media_file_id = 2 AND stream_index = 5;",
    )
    .await;
    // Preferred-language forced beats the overall default.
    let preferred_forced = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "preferred_subtitle_language": "en" }),
    )
    .await;
    assert_eq!(preferred_forced["selected_subtitle_index"], 5);
    // Preferred-language default (ISO 639-2 code for a 639-1 track label).
    let preferred_default = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "preferred_subtitle_language": "jpn" }),
    )
    .await;
    assert_eq!(preferred_default["selected_subtitle_index"], 3);
    // No preferred match: overall default, then overall forced.
    let overall_default = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "preferred_subtitle_language": "fr" }),
    )
    .await;
    assert_eq!(overall_default["selected_subtitle_index"], 3);

    // Remove the default flag: overall forced is used.
    run_sql(
        &app,
        "UPDATE watch_streams SET is_default = 0 WHERE media_file_id = 2 AND stream_index = 3",
    )
    .await;
    let overall_forced = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "preferred_subtitle_language": "fr" }),
    )
    .await;
    assert_eq!(overall_forced["selected_subtitle_index"], 5);
}

#[tokio::test]
async fn subtitle_always_mode_prefers_language_then_defaults_then_first_text() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;
    run_sql(
        &app,
        "UPDATE watch_streams SET language = 'jpn' WHERE media_file_id = 2 AND stream_index = 3",
    )
    .await;

    for (preferred, expected) in [
        ("en", 5),
        ("eng", 5),
        ("en-US", 5),
        ("ja", 3),
        ("jpn", 3),
        ("English", 5),
    ] {
        let info = plan_stopped(
            &admin,
            E01_ITEM,
            json!({ "subtitle_mode": "always", "preferred_subtitle_language": preferred }),
        )
        .await;
        assert_eq!(
            info["selected_subtitle_index"], expected,
            "always preferred={preferred}"
        );
    }

    // No preferred language and no default/forced flags: first text track.
    let first_text = plan_stopped(&admin, E01_ITEM, json!({ "subtitle_mode": "always" })).await;
    assert_eq!(first_text["selected_subtitle_index"], 3);

    // Two matching preferred tracks: default-flagged wins; then first by index.
    run_sql(
        &app,
        "UPDATE watch_streams SET language = 'eng', is_default = 0 WHERE media_file_id = 2 AND stream_index IN (3, 5);
         UPDATE watch_streams SET is_default = 1 WHERE media_file_id = 2 AND stream_index = 5;",
    )
    .await;
    let default_first = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "subtitle_mode": "always", "preferred_subtitle_language": "en" }),
    )
    .await;
    assert_eq!(default_first["selected_subtitle_index"], 5);
    run_sql(
        &app,
        "UPDATE watch_streams SET is_default = 0 WHERE media_file_id = 2 AND stream_index = 5",
    )
    .await;
    let first_match = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "subtitle_mode": "always", "preferred_subtitle_language": "en" }),
    )
    .await;
    assert_eq!(first_match["selected_subtitle_index"], 3);
}

#[tokio::test]
async fn subtitle_forced_and_off_modes() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;
    run_sql(
        &app,
        "UPDATE watch_streams SET language = 'jpn', is_forced = 1 WHERE media_file_id = 2 AND stream_index = 3;
         UPDATE watch_streams SET is_forced = 1 WHERE media_file_id = 2 AND stream_index = 5;",
    )
    .await;

    // Forced: preferred-language forced first, then any forced.
    let forced_en = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "subtitle_mode": "forced", "preferred_subtitle_language": "en" }),
    )
    .await;
    assert_eq!(forced_en["selected_subtitle_index"], 5);
    let forced_ja = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "subtitle_mode": "forced", "preferred_subtitle_language": "ja" }),
    )
    .await;
    assert_eq!(forced_ja["selected_subtitle_index"], 3);
    let forced_fallback = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "subtitle_mode": "forced", "preferred_subtitle_language": "fr" }),
    )
    .await;
    assert_eq!(forced_fallback["selected_subtitle_index"], 3);

    // Preferred language exists but is not forced: any forced track wins.
    run_sql(
        &app,
        "UPDATE watch_streams SET is_forced = 0 WHERE media_file_id = 2 AND stream_index = 3",
    )
    .await;
    let forced_any = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "subtitle_mode": "forced", "preferred_subtitle_language": "jpn" }),
    )
    .await;
    assert_eq!(forced_any["selected_subtitle_index"], 5);

    // No forced tracks: none.
    run_sql(
        &app,
        "UPDATE watch_streams SET is_forced = 0 WHERE media_file_id = 2",
    )
    .await;
    let forced_none = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "subtitle_mode": "forced", "preferred_subtitle_language": "en" }),
    )
    .await;
    assert!(forced_none["selected_subtitle_index"].is_null());

    // Off: no auto selection even with default/forced flags; explicit index
    // still wins and explicit -1 means Off.
    run_sql(
        &app,
        "UPDATE watch_streams SET is_default = 1, is_forced = 1 WHERE media_file_id = 2 AND stream_index = 3",
    )
    .await;
    let off = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "subtitle_mode": "off", "preferred_subtitle_language": "ja" }),
    )
    .await;
    assert!(off["selected_subtitle_index"].is_null());
    let off_explicit = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "subtitle_mode": "off", "subtitle_stream_index": 3 }),
    )
    .await;
    assert_eq!(off_explicit["selected_subtitle_index"], 3);
    let explicit_off = plan_stopped(
        &admin,
        E01_ITEM,
        json!({
            "subtitle_mode": "always",
            "subtitle_stream_index": -1,
            "preferred_subtitle_language": "en"
        }),
    )
    .await;
    assert!(explicit_off["selected_subtitle_index"].is_null());
}

#[tokio::test]
async fn image_subtitles_skip_auto_modes_and_explicit_selection_forces_burn_in_transcode() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;

    // Image-based default/forced track 3; plain text track 5 (external).
    run_sql(
        &app,
        "UPDATE watch_streams SET codec = 'hdmv_pgs_subtitle', is_default = 1, is_forced = 1
         WHERE media_file_id = 2 AND stream_index = 3",
    )
    .await;
    let info = plan_stopped(&admin, E01_ITEM, json!({})).await;
    let tracks = info["subtitle_tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0]["requires_burn_in"], true);
    assert_eq!(tracks[1]["requires_burn_in"], false);
    // Auto never selects the burn-in default/forced track.
    assert!(info["selected_subtitle_index"].is_null());
    // Forced mode skips the burn-in forced track -> none.
    let forced = plan_stopped(&admin, E01_ITEM, json!({ "subtitle_mode": "forced" })).await;
    assert!(forced["selected_subtitle_index"].is_null());
    // Always skips burn-in and falls back to the non-burn-in text track.
    let always = plan_stopped(&admin, E01_ITEM, json!({ "subtitle_mode": "always" })).await;
    assert_eq!(always["selected_subtitle_index"], 5);
    assert_eq!(always["tier"], "remux");

    // Explicit request for the image track is accepted (not a 422): it forces
    // an H.264/AAC video transcode with the subtitle burned in; the VOD
    // playlist still starts at 0 (`hls_start_ms = 0`).
    let burn_in = playback_json(
        &admin,
        E01_ITEM,
        Some(json!({ "subtitle_mode": "off", "subtitle_stream_index": 3 })),
    )
    .await;
    assert_eq!(burn_in["selected_subtitle_index"], 3);
    assert_eq!(
        burn_in["tier"], "sw_transcode",
        "burn-in must force a video transcode: {}",
        burn_in["reason"]
    );
    assert_eq!(burn_in["hls_start_ms"], 0);
    assert_eq!(burn_in["hls"]["codecs"], "avc1.640028,mp4a.40.2");
    let reason = burn_in["reason"].as_str().unwrap();
    assert!(
        reason.contains("subtitle stream 3")
            && reason.contains("burn-in")
            && reason.contains("libx264")
            && reason.contains("burn-in overlay"),
        "reason: {reason}"
    );
    assert_eq!(burn_in["subtitle_tracks"][0]["requires_burn_in"], true);

    // Real FFmpeg smoke test of the overlay graph
    // `[0:V:0][0:s:0]overlay=eof_action=pass[v]`: the fixture's embedded
    // subtitle is text (the synthetic library has no PGS encoder), which
    // FFmpeg's sub2video path converts into the same overlay input, so this
    // exercises the exact burn-in argument pipeline end to end.
    let session_id = burn_in["session_id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/watch/stream/hls/{session_id}");
    let init = get_body_until_ok(&admin, &format!("{base}/init.mp4"), 20_000).await;
    assert_eq!(&init.body[4..8], b"ftyp");
    assert_eq!(
        init.header("cache-control").as_deref(),
        Some("private, max-age=3600")
    );
    let seg = get_body_until_ok(&admin, &format!("{base}/seg_00000.m4s"), 20_000).await;
    assert_eq!(&seg.body[4..8], b"styp");
    assert!(seg.body.len() > 1_000, "burn-in segment too small");
    let dir = session_dir(&app, &session_id);
    let log = std::fs::read_to_string(dir.join("ffmpeg.log")).unwrap_or_default();
    assert!(
        log.trim().is_empty() || !log.to_ascii_lowercase().contains("error"),
        "burn-in ffmpeg log reported errors: {log}"
    );
    stop_session(&admin, &session_id).await;
    assert!(!dir.exists());

    // Other image codecs are classified and accepted the same way.
    for codec in ["dvd_subtitle", "dvbsub", "vobsub", "xsub"] {
        run_sql(
            &app,
            &format!(
                "UPDATE watch_streams SET codec = '{codec}' WHERE media_file_id = 2 AND stream_index = 3"
            ),
        )
        .await;
        let off = plan_stopped(&admin, E01_ITEM, json!({ "subtitle_mode": "off" })).await;
        assert_eq!(
            off["subtitle_tracks"][0]["requires_burn_in"], true,
            "codec {codec}"
        );
        let selected = plan_stopped(&admin, E01_ITEM, json!({ "subtitle_stream_index": 3 })).await;
        assert_eq!(selected["tier"], "sw_transcode", "codec {codec}");
        assert_eq!(selected["selected_subtitle_index"], 3, "codec {codec}");
        let reason = selected["reason"].as_str().unwrap();
        assert!(reason.contains("burn-in"), "codec {codec} reason: {reason}");
    }
}

#[tokio::test]
async fn ass_and_ssa_tracks_expose_raw_url_while_other_subtitles_do_not() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;

    // Embedded track 3 as ASS: `raw_url` points at `?format=raw`; external
    // subrip track 5 stays without a raw URL (omitted from JSON).
    run_sql(
        &app,
        "UPDATE watch_streams SET codec = 'ass' WHERE media_file_id = 2 AND stream_index = 3",
    )
    .await;
    let info = playback_json(&admin, E01_ITEM, Some(json!({}))).await;
    let tracks = info["subtitle_tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0]["index"], 3);
    assert_eq!(tracks[0]["codec"], "ass");
    assert_eq!(tracks[0]["requires_burn_in"], false);
    assert_eq!(tracks[0]["url"], "/api/v1/watch/subtitles/2/3");
    assert_eq!(
        tracks[0]["raw_url"],
        "/api/v1/watch/subtitles/2/3?format=raw"
    );
    assert_eq!(tracks[1]["index"], 5);
    assert!(
        tracks[1].get("raw_url").is_none(),
        "raw_url must be omitted for srt"
    );

    // SSA also exposes raw_url; subrip clears it again.
    for (codec, has_raw) in [
        ("ssa", true),
        ("subrip", false),
        ("hdmv_pgs_subtitle", false),
    ] {
        run_sql(
            &app,
            &format!(
                "UPDATE watch_streams SET codec = '{codec}' WHERE media_file_id = 2 AND stream_index = 3"
            ),
        )
        .await;
        let planned = plan_stopped(&admin, E01_ITEM, json!({ "subtitle_mode": "off" })).await;
        let track = &planned["subtitle_tracks"][0];
        assert_eq!(track["codec"], codec);
        if has_raw {
            assert_eq!(
                track["raw_url"], "/api/v1/watch/subtitles/2/3?format=raw",
                "codec {codec}"
            );
        } else {
            assert!(track.get("raw_url").is_none(), "codec {codec}");
        }
    }

    // Explicit ASS selection is a normal text track: the response stays a
    // remux (no burn-in transcode) and the track URL family is consistent.
    run_sql(
        &app,
        "UPDATE watch_streams SET codec = 'ass' WHERE media_file_id = 2 AND stream_index = 3",
    )
    .await;
    let ass_plan = plan_stopped(&admin, E01_ITEM, json!({ "subtitle_stream_index": 3 })).await;
    assert_eq!(ass_plan["selected_subtitle_index"], 3);
    assert_eq!(ass_plan["tier"], "remux");
    assert_eq!(
        ass_plan["subtitle_tracks"][0]["raw_url"],
        "/api/v1/watch/subtitles/2/3?format=raw"
    );
}

#[tokio::test]
async fn supported_audio_codecs_gate_direct_play_and_keep_fmp4_copy_rules_separate() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;

    // Film MP4 (H.264 + AAC) direct-plays by default.
    let base = plan_stopped(&admin, FILM_ITEM, json!({})).await;
    assert_eq!(base["tier"], "direct_play");
    let listed = plan_stopped(
        &admin,
        FILM_ITEM,
        json!({ "supported_audio_codecs": ["aac", "opus"] }),
    )
    .await;
    assert_eq!(listed["tier"], "direct_play");
    let listed_case = plan_stopped(
        &admin,
        FILM_ITEM,
        json!({ "supported_audio_codecs": ["AAC"] }),
    )
    .await;
    assert_eq!(listed_case["tier"], "direct_play");

    // Supplied list excludes the selected audio codec -> audio transcode.
    let excluded = plan_stopped(
        &admin,
        FILM_ITEM,
        json!({ "supported_audio_codecs": ["opus"] }),
    )
    .await;
    assert_eq!(excluded["tier"], "audio_transcode");
    let reason = excluded["reason"].as_str().unwrap();
    assert!(
        reason.contains("aac") && reason.contains("not supported by the client"),
        "reason: {reason}"
    );
    let empty = plan_stopped(&admin, FILM_ITEM, json!({ "supported_audio_codecs": [] })).await;
    assert_eq!(empty["tier"], "audio_transcode");

    // E01 MKV: listed AAC stays remux; unlisted AAC -> audio transcode.
    let remux = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "supported_audio_codecs": ["aac"] }),
    )
    .await;
    assert_eq!(remux["tier"], "remux");
    let audio_tx = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "supported_audio_codecs": ["opus"] }),
    )
    .await;
    assert_eq!(audio_tx["tier"], "audio_transcode");

    // fMP4 copy rules stay separate: Vorbis is browser-playable when listed,
    // but cannot be stream-copied into fMP4, so it is still audio-transcoded.
    run_sql(
        &app,
        "UPDATE watch_streams SET codec = 'vorbis' WHERE media_file_id = 2 AND kind = 'audio'",
    )
    .await;
    let vorbis = plan_stopped(
        &admin,
        E01_ITEM,
        json!({ "supported_audio_codecs": ["vorbis"] }),
    )
    .await;
    assert_eq!(vorbis["tier"], "audio_transcode");
    let vorbis_reason = vorbis["reason"].as_str().unwrap();
    assert!(
        vorbis_reason.contains("cannot be stream-copied into fMP4"),
        "reason: {vorbis_reason}"
    );
    let vorbis_default = plan_stopped(&admin, E01_ITEM, json!({})).await;
    assert_eq!(vorbis_default["tier"], "audio_transcode");
}

#[tokio::test]
async fn software_transcode_override_bypasses_hardware_and_force_transcode_still_forces() {
    // Software-only config for a deterministic `force_transcode` check.
    let sw_app = app_with_hw("none").await;
    let sw_admin = sw_app.setup_admin("admin", "password123").await;
    seed_declarative_watch(&sw_app).await;

    // Film would direct-play, but force_transcode forces software H.264/AAC HLS.
    let forced = plan_stopped(&sw_admin, FILM_ITEM, json!({ "force_transcode": true })).await;
    assert_eq!(forced["tier"], "sw_transcode");
    let reason = forced["reason"].as_str().unwrap();
    assert!(
        reason.contains("force_transcode") && reason.contains("libx264"),
        "reason: {reason}"
    );
    assert_eq!(forced["hls"]["codecs"], "avc1.640028,mp4a.40.2");

    // Control: without the flag the film stays direct-play.
    let direct = plan_stopped(
        &sw_admin,
        FILM_ITEM,
        json!({ "force_transcode": false, "force_software_transcode": false }),
    )
    .await;
    assert_eq!(direct["tier"], "direct_play");

    // force_software_transcode alone forces software H.264 transcode too.
    let soft = plan_stopped(
        &sw_admin,
        FILM_ITEM,
        json!({ "force_software_transcode": true }),
    )
    .await;
    assert_eq!(soft["tier"], "sw_transcode");
    let soft_reason = soft["reason"].as_str().unwrap();
    assert!(
        soft_reason.contains("force_software_transcode") && soft_reason.contains("libx264"),
        "reason: {soft_reason}"
    );
    assert_eq!(soft["hls"]["codecs"], "avc1.640028,mp4a.40.2");

    // Both flags remain visible in the reason.
    let both = plan_stopped(
        &sw_admin,
        FILM_ITEM,
        json!({ "force_transcode": true, "force_software_transcode": true }),
    )
    .await;
    assert_eq!(both["tier"], "sw_transcode");
    let both_reason = both["reason"].as_str().unwrap();
    assert!(
        both_reason.contains("force_transcode") && both_reason.contains("force_software_transcode"),
        "reason: {both_reason}"
    );

    // Configured + available VAAPI encoder: control plan uses hw_transcode,
    // force_software_transcode selects sw_transcode and reports the bypass.
    let hw_app = app_with_hw("vaapi").await;
    let hw_admin = hw_app.setup_admin("admin", "password123").await;
    seed_declarative_watch(&hw_app).await;
    let hw = plan_stopped(&hw_admin, E01_ITEM, json!({ "max_height": 120 })).await;
    assert_eq!(hw["tier"], "hw_transcode");
    let forced_sw = plan_stopped(
        &hw_admin,
        E01_ITEM,
        json!({ "max_height": 120, "force_software_transcode": true }),
    )
    .await;
    assert_eq!(forced_sw["tier"], "sw_transcode");
    let hw_reason = forced_sw["reason"].as_str().unwrap();
    assert!(
        hw_reason.contains("force_software_transcode")
            && hw_reason.contains("vaapi")
            && hw_reason.contains("bypassed"),
        "reason: {hw_reason}"
    );
    assert_eq!(forced_sw["hls"]["codecs"], "avc1.640028,mp4a.40.2");
}
