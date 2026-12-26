//! W5-C1 security & privacy regression suite — Watch artwork.
//!
//! `GET /api/v1/watch/artwork/{item_id}/{kind}` (item-first, series fallback) and
//! `GET /api/v1/watch/artwork/series/{series_id}/{kind}` (unambiguous series
//! form): granted artwork is a raster image with ETag/304, cache headers and
//! `nosniff`; ungranted artwork is a typed 403/404 with no image bytes; admin
//! gets 200; unknown kinds/absent artwork are 4xx; anonymous is 401. Artwork is
//! never SVG or HTML.
//!
//! Playback/stream/subtitle/font/trickplay media tests live in
//! `security_watch_media.rs`; catalog ACL in `security_watch.rs`.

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

struct WatchFixture {
    admin: TestClient,
    bob: TestClient,
    granted_lib: i64,
    denied_lib: i64,
    allowed_series: Vec<i64>,
    denied_series: Vec<i64>,
}

/// Seed two Watch libraries with identical fixture content, grant bob only the
/// first one, scan both, and return discovered series ids.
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
        matches!(
            response.status,
            StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        ),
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
async fn watch_artwork_routes_enforce_acl_etag_and_raster_only() {
    let app = TestApp::new().await;
    let fx = seed_watch(&app).await;
    let anon = app.client();

    let allowed_film = watch_item_for_media(&app, fx.granted_lib, "Test Film")
        .await
        .expect("allowed film item");
    let denied_film = watch_item_for_media(&app, fx.denied_lib, "Test Film")
        .await
        .expect("denied film item");
    let allowed_series = fx.allowed_series[0];
    let denied_series = fx.denied_series[0];

    // =====================================================================
    // Artwork (W2-S4): ACL, etag/304, never SVG, never HTML.
    // =====================================================================
    let artwork_cases = [
        (
            "film poster",
            format!("/api/v1/watch/artwork/{allowed_film}/poster"),
        ),
        (
            "series poster",
            format!("/api/v1/watch/artwork/series/{allowed_series}/poster"),
        ),
        (
            "film backdrop",
            format!("/api/v1/watch/artwork/{allowed_film}/backdrop"),
        ),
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
        // Unversioned artwork URLs revalidate via the strong ETag below
        // (`private, no-cache`); versioned `?v=` URLs are immutable
        // (`private, max-age=86400, immutable`). Both are valid validators.
        assert!(
            cache.contains("no-cache") || cache.contains("max-age") || cache.contains("immutable"),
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
        (
            "denied film poster",
            format!("/api/v1/watch/artwork/{denied_film}/poster"),
        ),
        (
            "denied series poster",
            format!("/api/v1/watch/artwork/series/{denied_series}/poster"),
        ),
        (
            "denied film backdrop",
            format!("/api/v1/watch/artwork/{denied_film}/backdrop"),
        ),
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
    let bad_kind = fx
        .bob
        .get(&format!("/api/v1/watch/artwork/{allowed_film}/bogus"))
        .await;
    assert!(
        bad_kind.status.is_client_error(),
        "unknown artwork kind must be a 4xx, got {}",
        bad_kind.status
    );
    assert_not_html(&bad_kind, "unknown artwork kind");
    let missing_logo = fx
        .bob
        .get(&format!("/api/v1/watch/artwork/{allowed_film}/logo"))
        .await;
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

    app.shutdown().await;
}
