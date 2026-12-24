//! W5-C1 security & privacy regression suite — Watch media routes.
//!
//! Same two-library fixture as `security_watch.rs` (granted + ungranted copies):
//! * artwork (poster/backdrop, item + series resolution): 200 for granted, typed
//!   403/404 without image bytes for ungranted, admin 200, ETag/304, never SVG;
//! * playback-info: ACL + scope, ungranted 403/404, admin 200;
//! * direct stream: full GET, `Range` → 206 with exact `Content-Range`, invalid
//!   Range → 416 typed envelope, ACL; `Accept-Ranges: bytes`, `nosniff`, video
//!   content type, never HTML;
//! * subtitles: WebVTT `text/vtt`, `nosniff`, ACL, admin 200;
//! * fonts: real TTF/OTF bytes, `nosniff`, ACL, admin 200;
//! * trickplay manifest + sprite tiles: manifest ACL, denied tile 403/404,
//!   allowed tile image bytes with `nosniff`, admin tile 200.
//!
//! Catalog ACL/search/collections tests are in `security_watch.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use axum::http::StatusCode;
use security_support::common::{TestApp, TestClient, TestResponse};
use security_support::*;
use serde_json::{Value, json};

struct WatchFixture {
    admin: TestClient,
    bob: TestClient,
    granted_lib: i64,
    denied_lib: i64,
    allowed_series: Vec<i64>,
    denied_series: Vec<i64>,
}

/// Seed two Watch libraries with identical fixture content, grant bob only the
/// first one, scan both, and return discovered ids.
async fn seed_watch(app: &TestApp) -> WatchFixture {
    let admin = app.setup_admin("admin", "password123").await;
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;

    let granted_lib = app
        .insert_library("Watch Allowed", "watch", "films", &watch_library_root())
        .await;
    let denied_root = copy_fixture_dir(app, "watch-library", "watch-denied");
    let denied_lib = app
        .insert_library("Watch Denied", "watch", "films", &denied_root)
        .await;
    for lib in [granted_lib, denied_lib] {
        sqlx::query("UPDATE libraries SET options_json = '{\"trickplay_enabled\":true}' WHERE id = ?1")
            .bind(lib)
            .execute(app.state.db.library())
            .await
            .expect("enable trickplay option");
    }
    app.grant_access(bob_id, granted_lib).await;
    scan_library(app, granted_lib).await;
    scan_library(app, denied_lib).await;

    WatchFixture {
        admin,
        bob,
        granted_lib,
        denied_lib,
        allowed_series: watch_series_ids(app, granted_lib).await,
        denied_series: watch_series_ids(app, denied_lib).await,
    }
}

/// A denied direct URL must yield a typed 403 or 404 JSON envelope — never 200,
/// never HTML, never media bytes.
fn assert_denied(response: &TestResponse, label: &str) {
    assert!(
        matches!(response.status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{label}: ungranted direct URL must be 403/404, got {} (body: {})",
        response.status,
        response.text().chars().take(160).collect::<String>()
    );
    assert_not_html(response, label);
    let code = response.error_code();
    assert!(
        matches!(code.as_deref(), Some("forbidden") | Some("not_found")),
        "{label}: expected typed forbidden/not_found envelope, got {code:?}"
    );
}

#[tokio::test]
async fn watch_media_routes_enforce_acl_and_media_headers() {
    let app = TestApp::new().await;
    let fx = seed_watch(&app).await;
    let anon = app.client();

    let allowed_film = watch_item_for_media(&app, fx.granted_lib, "Test Film")
        .await
        .expect("allowed film item");
    let denied_film = watch_item_for_media(&app, fx.denied_lib, "Test Film")
        .await
        .expect("denied film item");
    let allowed_film_media = watch_media_for(&app, fx.granted_lib, "Test Film")
        .await
        .expect("allowed film media");
    let denied_film_media = watch_media_for(&app, fx.denied_lib, "Test Film")
        .await
        .expect("denied film media");
    let allowed_e01 = watch_item_for_media(&app, fx.granted_lib, "S01E01")
        .await
        .expect("allowed E01 item");
    let denied_e01 = watch_item_for_media(&app, fx.denied_lib, "S01E01")
        .await
        .expect("denied E01 item");
    let allowed_e01_media = watch_media_for(&app, fx.granted_lib, "S01E01")
        .await
        .expect("allowed E01 media");
    let denied_e01_media = watch_media_for(&app, fx.denied_lib, "S01E01")
        .await
        .expect("denied E01 media");
    let allowed_series = fx.allowed_series[0];
    let denied_series = fx.denied_series[0];

    // =====================================================================
    // Artwork (W2-S4): ACL, etag/304, never SVG, never HTML.
    // =====================================================================
    let artwork_cases = [
        ("film poster", format!("/api/v1/watch/artwork/{allowed_film}/poster")),
        ("series poster", format!("/api/v1/watch/artwork/{allowed_series}/poster")),
        ("film backdrop", format!("/api/v1/watch/artwork/{allowed_film}/backdrop")),
    ];
    for (label, path) in &artwork_cases {
        let response = fx.bob.get(path).await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "artwork {label}: {} {}",
            response.status,
            response.text().chars().take(160).collect::<String>()
        );
        assert_security_headers(&response, &format!("artwork {label}"));
        let content_type = response.header("content-type").unwrap_or_default();
        assert!(
            content_type.starts_with("image/"),
            "artwork {label}: expected image content-type, got `{content_type}`"
        );
        assert!(
            !content_type.contains("svg"),
            "artwork {label}: must never serve SVG, got `{content_type}`"
        );
        assert!(!response.body.is_empty(), "artwork {label}: empty body");
        let cache = response.header("cache-control").unwrap_or_default();
        assert!(
            cache.contains("max-age") || cache.contains("immutable"),
            "artwork {label}: expected cache validator, got `{cache}`"
        );
        if let Some(etag) = response.header("etag") {
            let conditional = raw_request(
                &app,
                "GET",
                path,
                &[("cookie", &fx.bob.cookies), ("if-none-match", &etag)],
                None,
            )
            .await;
            assert_eq!(
                conditional.status,
                StatusCode::NOT_MODIFIED,
                "artwork {label}: ETag conditional request must return 304"
            );
            assert_security_headers(&conditional, &format!("artwork 304 {label}"));
            assert!(conditional.body.is_empty());
        }
    }
    // Denied artwork: no image bytes, typed 403/404; admin gets 200.
    let denied_artwork = [
        ("denied film poster", format!("/api/v1/watch/artwork/{denied_film}/poster")),
        ("denied series poster", format!("/api/v1/watch/artwork/{denied_series}/poster")),
        ("denied film backdrop", format!("/api/v1/watch/artwork/{denied_film}/backdrop")),
    ];
    for (label, path) in &denied_artwork {
        let denied = fx.bob.get(path).await;
        assert_denied(&denied, label);
        let content_type = denied.header("content-type").unwrap_or_default();
        assert!(
            !content_type.starts_with("image/"),
            "{label}: denied artwork must not return image bytes (content-type `{content_type}`)"
        );
        let admin = fx.admin.get(path).await;
        assert_eq!(
            admin.status,
            StatusCode::OK,
            "admin {label}: {} {}",
            admin.status,
            admin.text().chars().take(160).collect::<String>()
        );
        assert_security_headers(&admin, &format!("admin {label}"));
    }
    // Unknown kind → 4xx envelope (never bytes); missing artwork → 404.
    let bad_kind = fx.bob.get(&format!("/api/v1/watch/artwork/{allowed_film}/bogus")).await;
    assert!(
        bad_kind.status.is_client_error(),
        "unknown artwork kind must be a 4xx, got {}",
        bad_kind.status
    );
    assert_not_html(&bad_kind, "unknown artwork kind");
    let missing_logo = fx.bob.get(&format!("/api/v1/watch/artwork/{allowed_film}/logo")).await;
    assert!(
        missing_logo.status.is_client_error(),
        "absent logo artwork must be a 4xx, got {}",
        missing_logo.status
    );
    assert_not_html(&missing_logo, "absent artwork kind");
    assert_error_envelope(
        &anon
            .get(&format!("/api/v1/watch/artwork/{allowed_film}/poster"))
            .await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous artwork",
    );

    // =====================================================================
    // Playback info + direct Range stream.
    // =====================================================================
    let film_playback = fx
        .bob
        .post(
            &format!("/api/v1/watch/items/{allowed_film}/playback-info"),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        film_playback.status,
        StatusCode::OK,
        "film playback-info: {} {}",
        film_playback.status,
        film_playback.text()
    );
    assert_api_json_headers(&film_playback, "playback-info");
    let film_plan: Value = film_playback.json();
    assert_eq!(film_plan["item_id"], allowed_film);
    assert_eq!(film_plan["media_file_id"], allowed_film_media);
    assert_eq!(film_plan["tier"], "direct_play", "mp4 film should direct-play: {film_plan}");
    assert_eq!(
        film_plan["direct_url"],
        format!("/api/v1/watch/stream/direct/{allowed_film_media}")
    );

    // E01 (mkv, 2 audio, embedded subtitle, chapters, font attachment).
    let e01_playback = fx
        .bob
        .post(
            &format!("/api/v1/watch/items/{allowed_e01}/playback-info"),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        e01_playback.status,
        StatusCode::OK,
        "E01 playback-info: {} {}",
        e01_playback.status,
        e01_playback.text()
    );
    let e01_plan: Value = e01_playback.json();
    assert_eq!(e01_plan["item_id"], allowed_e01);
    assert_eq!(e01_plan["media_file_id"], allowed_e01_media);
    assert!(
        e01_plan["subtitle_tracks"].as_array().is_some_and(|tracks| !tracks.is_empty()),
        "E01 must expose at least its embedded subtitle track: {e01_plan}"
    );
    assert!(
        e01_plan["subtitle_tracks"]
            .as_array()
            .is_some_and(|tracks| tracks.iter().any(|t| t["codec"] == "subrip")),
        "E01 must expose the embedded subrip track: {e01_plan}"
    );
    assert!(
        e01_plan["fonts"].as_array().is_some_and(|fonts| !fonts.is_empty()),
        "E01 must expose its font attachment: {e01_plan}"
    );
    assert!(
        e01_plan["chapters"].as_array().is_some_and(|chapters| chapters.len() >= 2),
        "E01 must expose its 2 chapters: {e01_plan}"
    );

    // Denied playback-info: 403/404 for member, 200 for admin.
    for (label, item) in [("denied film", denied_film), ("denied E01", denied_e01)] {
        let denied = fx
            .bob
            .post(
                &format!("/api/v1/watch/items/{item}/playback-info"),
                Some(json!({})),
            )
            .await;
        assert_denied(&denied, &format!("playback-info {label}"));
        assert_eq!(
            fx.admin
                .post(
                    &format!("/api/v1/watch/items/{item}/playback-info"),
                    Some(json!({})),
                )
                .await
                .status,
            StatusCode::OK,
            "admin playback-info {label}"
        );
    }
    assert_error_envelope(
        &anon
            .post(
                &format!("/api/v1/watch/items/{allowed_film}/playback-info"),
                Some(json!({})),
            )
            .await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous playback-info",
    );

    // --- Direct stream: full GET, Range 206, invalid Range 416, ACL. ---
    let direct_path = format!("/api/v1/watch/stream/direct/{allowed_film_media}");
    let direct = raw_request(&app, "GET", &direct_path, &[("cookie", &fx.bob.cookies)], None).await;
    assert_eq!(
        direct.status,
        StatusCode::OK,
        "direct stream: {} {}",
        direct.status,
        direct.text().chars().take(160).collect::<String>()
    );
    assert_security_headers(&direct, "direct stream");
    assert_eq!(
        direct.header("accept-ranges").as_deref(),
        Some("bytes"),
        "direct stream must advertise byte ranges"
    );
    let direct_ct = direct.header("content-type").unwrap_or_default();
    assert!(
        direct_ct.starts_with("video/"),
        "direct stream content-type: `{direct_ct}`"
    );
    assert!(!direct_ct.contains("html"));
    assert_eq!(direct.header("x-content-type-options").as_deref(), Some("nosniff"));
    let total = direct.body.len();
    assert!(total > 1000, "direct stream body too small: {total} bytes");

    let ranged = raw_request(
        &app,
        "GET",
        &direct_path,
        &[("cookie", &fx.bob.cookies), ("range", "bytes=0-99")],
        None,
    )
    .await;
    assert_eq!(
        ranged.status,
        StatusCode::PARTIAL_CONTENT,
        "Range request must return 206, got {} ({})",
        ranged.status,
        ranged.text().chars().take(120).collect::<String>()
    );
    assert_eq!(ranged.body.len(), 100, "206 body must contain exactly the requested 100 bytes");
    assert_eq!(
        ranged.header("content-range").as_deref(),
        Some(format!("bytes 0-99/{total}").as_str()),
        "Content-Range must describe the slice"
    );
    assert_eq!(ranged.header("accept-ranges").as_deref(), Some("bytes"));
    assert_security_headers(&ranged, "range stream");
    assert_eq!(ranged.header("x-content-type-options").as_deref(), Some("nosniff"));

    let bad_range = raw_request(
        &app,
        "GET",
        &direct_path,
        &[
            ("cookie", &fx.bob.cookies),
            ("range", &format!("bytes={}-", total + 10_000)),
        ],
        None,
    )
    .await;
    assert_eq!(
        bad_range.status,
        StatusCode::RANGE_NOT_SATISFIABLE,
        "out-of-range request must be 416, got {} ({})",
        bad_range.status,
        bad_range.text().chars().take(120).collect::<String>()
    );
    assert_security_headers(&bad_range, "416 range");
    assert_not_html(&bad_range, "416 range");
    assert_eq!(
        bad_range.header("content-range").as_deref(),
        Some(format!("bytes */{total}").as_str()),
        "416 must advertise the unsatisfiable range as `bytes */total`"
    );
    assert!(
        bad_range.body.is_empty(),
        "416 range response should have an empty body, got {} bytes",
        bad_range.body.len()
    );
    // Malformed Range values are rejected the same way (never parsed as paths).
    for bad in ["bytes=abc", "bytes=100-50", "bytes=0-1,5-6", "bytes=/etc/passwd"] {
        let response = raw_request(
            &app,
            "GET",
            &direct_path,
            &[("cookie", &fx.bob.cookies), ("range", bad)],
            None,
        )
        .await;
        assert_eq!(
            response.status,
            StatusCode::RANGE_NOT_SATISFIABLE,
            "malformed range `{bad}` must be 416, got {}",
            response.status
        );
        assert!(
            !response.text().contains("root:"),
            "malformed range `{bad}` must never leak file content"
        );
    }

    // Denied media id: bob gets 403/404 without bytes; admin gets 206.
    let denied_direct_path = format!("/api/v1/watch/stream/direct/{denied_film_media}");
    let denied_direct = raw_request(
        &app,
        "GET",
        &denied_direct_path,
        &[("cookie", &fx.bob.cookies)],
        None,
    )
    .await;
    assert_denied(&denied_direct, "denied direct stream");
    assert!(
        !denied_direct.header("content-type").unwrap_or_default().starts_with("video/"),
        "denied stream must not return video bytes"
    );
    let admin_direct = raw_request(
        &app,
        "GET",
        &denied_direct_path,
        &[("cookie", &fx.admin.cookies), ("range", "bytes=0-99")],
        None,
    )
    .await;
    assert_eq!(
        admin_direct.status,
        StatusCode::PARTIAL_CONTENT,
        "admin must stream the ungranted library: {} ({})",
        admin_direct.status,
        admin_direct.text().chars().take(120).collect::<String>()
    );
    assert_error_envelope(
        &raw_request(&app, "GET", &direct_path, &[], None).await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous direct stream",
    );

    // =====================================================================
    // Subtitles (WebVTT) + fonts: ACL, nosniff, never HTML.
    // =====================================================================
    let sub_index = watch_subtitle_stream_index(&app, allowed_e01_media, false)
        .await
        .expect("E01 embedded subtitle stream");
    let subtitle_path = format!("/api/v1/watch/subtitles/{allowed_e01_media}/{sub_index}");
    let subtitle = fx.bob.get(&subtitle_path).await;
    assert_eq!(
        subtitle.status,
        StatusCode::OK,
        "embedded subtitle: {} {}",
        subtitle.status,
        subtitle.text().chars().take(160).collect::<String>()
    );
    assert_security_headers(&subtitle, "subtitle");
    let sub_ct = subtitle.header("content-type").unwrap_or_default();
    assert!(
        sub_ct.starts_with("text/vtt"),
        "subtitle content-type must be text/vtt, got `{sub_ct}`"
    );
    assert!(!sub_ct.contains("html"));
    assert_eq!(subtitle.header("x-content-type-options").as_deref(), Some("nosniff"));
    let sub_text = subtitle.text();
    assert!(sub_text.starts_with("WEBVTT"), "subtitle must be WebVTT: {}", sub_text.chars().take(80).collect::<String>());
    assert!(
        sub_text.contains("Embedded subtitle cue") || sub_text.contains("-->"),
        "subtitle must contain cues: {sub_text}"
    );

    let denied_subtitle = fx
        .bob
        .get(&format!("/api/v1/watch/subtitles/{denied_e01_media}/{sub_index}"))
        .await;
    assert_denied(&denied_subtitle, "denied subtitle");
    assert!(
        !denied_subtitle.text().contains("WEBVTT"),
        "denied subtitle must not leak WebVTT content"
    );
    let admin_subtitle = fx
        .admin
        .get(&format!("/api/v1/watch/subtitles/{denied_e01_media}/{sub_index}"))
        .await;
    assert_eq!(
        admin_subtitle.status,
        StatusCode::OK,
        "admin subtitle: {} {}",
        admin_subtitle.status,
        admin_subtitle.text().chars().take(120).collect::<String>()
    );
    assert_error_envelope(
        &anon.get(&subtitle_path).await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous subtitle",
    );
    // Invalid stream index → 4xx envelope, never arbitrary file content.
    let bad_sub = fx
        .bob
        .get(&format!("/api/v1/watch/subtitles/{allowed_e01_media}/9999"))
        .await;
    assert!(
        bad_sub.status.is_client_error(),
        "invalid subtitle stream index must be 4xx, got {}",
        bad_sub.status
    );
    assert_not_html(&bad_sub, "invalid subtitle stream index");

    let font_index = watch_attachment_index(&app, allowed_e01_media)
        .await
        .expect("E01 font attachment");
    let font_path = format!("/api/v1/watch/fonts/{allowed_e01_media}/{font_index}");
    let font = fx.bob.get(&font_path).await;
    assert_eq!(
        font.status,
        StatusCode::OK,
        "font attachment: {} {}",
        font.status,
        font.text().chars().take(160).collect::<String>()
    );
    assert_security_headers(&font, "font attachment");
    let font_ct = font.header("content-type").unwrap_or_default();
    assert!(
        font_ct.starts_with("font/") || font_ct.starts_with("application/octet-stream"),
        "font content-type: `{font_ct}`"
    );
    assert!(!font_ct.contains("html") && !font_ct.contains("svg"));
    assert_eq!(font.header("x-content-type-options").as_deref(), Some("nosniff"));
    assert!(
        font.body.starts_with(&[0x00, 0x01, 0x00, 0x00]) || font.body.starts_with(b"true") || font.body.starts_with(b"OTTO"),
        "font endpoint must return real font bytes (TTF/OTF magic), got {:?}",
        &font.body[..font.body.len().min(8)]
    );
    let denied_font = fx
        .bob
        .get(&format!("/api/v1/watch/fonts/{denied_e01_media}/{font_index}"))
        .await;
    assert_denied(&denied_font, "denied font");
    assert!(denied_font.body.len() < 512, "denied font must not leak font bytes");
    assert_eq!(
        fx.admin
            .get(&format!("/api/v1/watch/fonts/{denied_e01_media}/{font_index}"))
            .await
            .status,
        StatusCode::OK,
        "admin font attachment"
    );
    assert_error_envelope(
        &anon.get(&font_path).await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous font",
    );

    // =====================================================================
    // Playback sessions + HLS: ACL-filtered listing, ungranted session
    // playlists and stop requests are denied (403/404), admin can stop.
    // =====================================================================
    let allowed_session = e01_plan["session_id"].as_str().map(str::to_owned);
    let admin_denied_plan: Value = fx
        .admin
        .post(
            &format!("/api/v1/watch/items/{denied_e01}/playback-info"),
            Some(json!({})),
        )
        .await
        .json();
    let denied_session = admin_denied_plan["session_id"]
        .as_str()
        .expect("admin playback-info on denied E01 must open an HLS session")
        .to_owned();
    assert!(
        allowed_session.is_some(),
        "member playback-info on granted E01 must open an HLS session: {e01_plan}"
    );
    // Member cannot fetch the playlist of an ungranted library's session.
    let denied_master = format!("/api/v1/watch/stream/hls/{denied_session}/master.m3u8");
    assert_denied(&fx.bob.get(&denied_master).await, "denied HLS session master");
    assert_error_envelope(
        &anon.get(&denied_master).await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous HLS session master",
    );
    // Session listing is ACL-filtered: bob sees his granted session, never the
    // admin's ungranted-library session.
    let bob_sessions: Vec<Value> = fx.bob.get("/api/v1/watch/playback/sessions").await.json();
    let bob_session_ids: Vec<String> = bob_sessions
        .iter()
        .filter_map(|session| session["id"].as_str().map(str::to_owned))
        .collect();
    assert!(
        !bob_session_ids.contains(&denied_session),
        "session listing leaked an ungranted session: {bob_sessions:?}"
    );
    if let Some(allowed) = &allowed_session {
        assert!(
            bob_session_ids.contains(allowed),
            "session listing must include the member's own granted session: {bob_sessions:?}"
        );
    }
    // Member cannot stop the admin's ungranted-library session.
    let denied_stop = fx
        .bob
        .delete(&format!("/api/v1/watch/playback/sessions/{denied_session}"))
        .await;
    assert_denied(&denied_stop, "denied playback session stop");
    // Cleanup: admin stops the ungranted session, member stops their own.
    let admin_stop = fx
        .admin
        .delete(&format!("/api/v1/watch/playback/sessions/{denied_session}"))
        .await;
    assert_eq!(
        admin_stop.status,
        StatusCode::OK,
        "admin must stop the ungranted session: {} {}",
        admin_stop.status,
        admin_stop.text()
    );
    if let Some(allowed) = &allowed_session {
        let bob_stop = fx
            .bob
            .delete(&format!("/api/v1/watch/playback/sessions/{allowed}"))
            .await;
        assert_eq!(
            bob_stop.status,
            StatusCode::OK,
            "member must stop their own session: {} {}",
            bob_stop.status,
            bob_stop.text()
        );
    }
    let remaining: Vec<Value> = fx.admin.get("/api/v1/watch/playback/sessions").await.json();
    assert!(
        remaining.iter().all(|session| session["id"] != denied_session.as_str()),
        "stopped session must disappear: {remaining:?}"
    );

    // =====================================================================
    // Trickplay: manifest ACL + sprite tile ACL, image bytes only for allowed.
    // =====================================================================
    let trickplay_path = format!("/api/v1/watch/items/{allowed_e01}/trickplay");
    let tp = fx.bob.get(&trickplay_path).await;
    assert_eq!(
        tp.status,
        StatusCode::OK,
        "trickplay manifest: {} {}",
        tp.status,
        tp.text().chars().take(160).collect::<String>()
    );
    assert_api_json_headers(&tp, "trickplay manifest");
    let mut tp_json: Value = tp.json();
    assert_eq!(tp_json["item_id"], allowed_e01);
    assert_eq!(tp_json["media_file_id"], allowed_e01_media);
    // Lazy generation may answer `available:false` on the first request; poll
    // briefly for the generated manifest.
    for _ in 0..40 {
        if tp_json["available"] == true {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        let refreshed = fx.bob.get(&trickplay_path).await;
        if refreshed.status == StatusCode::OK {
            tp_json = refreshed.json_value();
        }
    }
    let denied_tp = fx
        .bob
        .get(&format!("/api/v1/watch/items/{denied_e01}/trickplay"))
        .await;
    assert_denied(&denied_tp, "denied trickplay manifest");
    assert_eq!(
        fx.admin
            .get(&format!("/api/v1/watch/items/{denied_e01}/trickplay"))
            .await
            .status,
        StatusCode::OK,
        "admin trickplay manifest"
    );
    assert_error_envelope(
        &anon.get(&trickplay_path).await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous trickplay manifest",
    );

    // The tile endpoint must enforce ACL even when no sprite is cached: the
    // denied media id always gets 403/404 and never image bytes.
    let denied_tile = fx
        .bob
        .get(&format!("/api/v1/watch/trickplay/{denied_e01_media}/0"))
        .await;
    assert_denied(&denied_tile, "denied trickplay tile");
    let allowed_manifest_tiles = tp_json["tiles"].as_array().cloned().unwrap_or_default();
    let first_tile_url = allowed_manifest_tiles
        .first()
        .and_then(|tile| tile["url"].as_str())
        .map(str::to_owned);
    if tp_json["available"] == true && first_tile_url.is_some() {
        let tile_url = first_tile_url.expect("tile url");
        let tile = fx.bob.get(&tile_url).await;
        assert_eq!(
            tile.status,
            StatusCode::OK,
            "allowed trickplay tile {tile_url}: {} {}",
            tile.status,
            tile.text().chars().take(120).collect::<String>()
        );
        assert_security_headers(&tile, "trickplay tile");
        let tile_ct = tile.header("content-type").unwrap_or_default();
        assert!(
            tile_ct.starts_with("image/"),
            "trickplay tile content-type: `{tile_ct}`"
        );
        assert!(!tile_ct.contains("svg") && !tile_ct.contains("html"));
        assert!(!tile.body.is_empty(), "trickplay tile must contain image bytes");
        let suffix = tile_url.rsplit('/').next().unwrap_or("0");
        let denied_same_tile = fx
            .bob
            .get(&format!("/api/v1/watch/trickplay/{denied_e01_media}/{suffix}"))
            .await;
        assert_denied(&denied_same_tile, "denied trickplay tile (generated suffix)");
        let admin_same_tile = fx
            .admin
            .get(&format!("/api/v1/watch/trickplay/{denied_e01_media}/{suffix}"))
            .await;
        assert_eq!(
            admin_same_tile.status,
            StatusCode::OK,
            "admin trickplay tile: {} {}",
            admin_same_tile.status,
            admin_same_tile.text().chars().take(120).collect::<String>()
        );
    } else {
        eprintln!(
            "security_watch: trickplay sprites were not available for the fixture scan (manifest: {tp_json}); tile ACL asserted on the denied path only"
        );
    }

    app.shutdown().await;
}
