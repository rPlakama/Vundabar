//! W5-C1 security & privacy regression suite — Read artwork.
//!
//! `GET /api/v1/read/artwork/...`: explicit work/series forms plus the ambiguous
//! work-then-series form. Granted artwork is served as a sniffed raster image with
//! an ETag (304 on `If-None-Match`), cache headers and `nosniff`; ungranted
//! artwork is a typed 403/404 with no image bytes; SVG/HTML/unknown bytes are
//! never served; admin sees both libraries; unknown kinds/ids and anonymous
//! callers get typed errors.
//!
//! Page/chapter/resource tests live in `security_read_content.rs`; catalog ACL in
//! `security_read.rs`.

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

struct ReadFixture {
    admin: TestClient,
    bob: TestClient,
    granted_lib: i64,
    denied_lib: i64,
    allowed_series: Vec<i64>,
    denied_series: Vec<i64>,
}

/// Two Read libraries (granted manga, denied novels), bob granted only the first.
async fn seed_read(app: &TestApp) -> ReadFixture {
    let admin = app.setup_admin("admin", "password123").await;
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;

    let granted_lib = app
        .insert_library("Read Allowed", "read", "manga", &read_manga_root())
        .await;
    let denied_root = copy_fixture_dir(app, "read-library/novels", "read-denied");
    let denied_lib = app
        .insert_library("Read Denied", "read", "novels", &denied_root)
        .await;
    app.grant_access(bob_id, granted_lib).await;
    scan_library(app, granted_lib).await;
    scan_library(app, denied_lib).await;

    ReadFixture {
        admin,
        bob,
        granted_lib,
        denied_lib,
        allowed_series: read_series_ids(app, granted_lib).await,
        denied_series: read_series_ids(app, denied_lib).await,
    }
}

/// A denied direct URL must yield a typed 403/404 JSON envelope — never 200,
/// never HTML, never content bytes.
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
async fn read_artwork_enforces_acl_and_raster_only() {
    let app = TestApp::new().await;
    let fx = seed_read(&app).await;
    let anon = app.client();
    let allowed_cbz = read_work_for(&app, fx.granted_lib, "Vol. 1 Ch. 1.cbz")
        .await
        .expect("granted CBZ work");
    let denied_epub = read_work_for(&app, fx.denied_lib, "Test Novel.epub")
        .await
        .expect("denied EPUB work");
    let allowed_series = fx.allowed_series[0];
    let denied_series = fx.denied_series[0];

    // =====================================================================
    // Artwork: explicit work/series forms + ambiguous form, ACL + raster only.
    // =====================================================================
    let series_cover = format!("/api/v1/read/artwork/series/{allowed_series}/cover");
    let cover = fx.bob.get(&series_cover).await;
    assert_eq!(
        cover.status,
        StatusCode::OK,
        "granted series cover: {} {}",
        cover.status,
        cover.text().chars().take(160).collect::<String>()
    );
    assert_security_headers(&cover, "read artwork series cover");
    let cover_ct = cover.header("content-type").unwrap_or_default();
    assert!(
        cover_ct.starts_with("image/"),
        "read artwork content-type must be an image, got `{cover_ct}`"
    );
    assert!(
        !cover_ct.contains("svg"),
        "read artwork must never serve SVG: `{cover_ct}`"
    );
    assert_eq!(
        cover.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert!(!cover.body.is_empty());
    let cover_cache = cover.header("cache-control").unwrap_or_default();
    // Unversioned artwork URLs are revalidated via the strong ETag below
    // (`private, no-cache`); versioned `?v=` URLs are immutable
    // (`private, max-age=86400, immutable`). Both are valid caching policies.
    assert!(
        cover_cache.contains("no-cache")
            || cover_cache.contains("max-age")
            || cover_cache.contains("immutable"),
        "read artwork cache headers: `{cover_cache}`"
    );
    if let Some(etag) = cover.header("etag") {
        let conditional = raw_request(
            &app,
            "GET",
            &series_cover,
            &[("cookie", &fx.bob.cookies), ("if-none-match", &etag)],
            None,
        )
        .await;
        assert_eq!(
            conditional.status,
            StatusCode::NOT_MODIFIED,
            "read artwork ETag must give 304"
        );
        assert_security_headers(&conditional, "read artwork 304");
        assert!(conditional.body.is_empty());
    }
    // Denied series cover: bob 403/404 with no image bytes; admin 200.
    let denied_series_cover = format!("/api/v1/read/artwork/series/{denied_series}/cover");
    let denied_cover = fx.bob.get(&denied_series_cover).await;
    assert_denied(&denied_cover, "denied series cover");
    assert!(
        !denied_cover
            .header("content-type")
            .unwrap_or_default()
            .starts_with("image/"),
        "denied artwork must not return image bytes"
    );
    let admin_denied_cover = fx.admin.get(&denied_series_cover).await;
    assert_eq!(
        admin_denied_cover.status,
        StatusCode::OK,
        "admin series cover: {} {}",
        admin_denied_cover.status,
        admin_denied_cover
            .text()
            .chars()
            .take(160)
            .collect::<String>()
    );
    assert_security_headers(&admin_denied_cover, "admin series cover");
    assert!(
        admin_denied_cover
            .header("content-type")
            .unwrap_or_default()
            .starts_with("image/")
    );

    // Work cover explicit route: ebook cover extracted from the EPUB, or 404.
    let denied_work_cover = format!("/api/v1/read/artwork/work/{denied_epub}/cover");
    assert_denied(&fx.bob.get(&denied_work_cover).await, "denied work cover");
    let admin_work_cover = fx.admin.get(&denied_work_cover).await;
    assert!(
        admin_work_cover.status == StatusCode::OK
            || admin_work_cover.status == StatusCode::NOT_FOUND,
        "admin work cover must be 200 or 404, got {}: {}",
        admin_work_cover.status,
        admin_work_cover
            .text()
            .chars()
            .take(120)
            .collect::<String>()
    );
    if admin_work_cover.status == StatusCode::OK {
        assert_security_headers(&admin_work_cover, "admin work cover");
        let ct = admin_work_cover.header("content-type").unwrap_or_default();
        assert!(
            ct.starts_with("image/") && !ct.contains("svg"),
            "work cover content-type: `{ct}`"
        );
    }
    // Ambiguous form resolves work first, then series; must never leak or SVG.
    let ambiguous_allowed = fx
        .bob
        .get(&format!("/api/v1/read/artwork/{allowed_cbz}/cover"))
        .await;
    assert!(
        ambiguous_allowed.status == StatusCode::OK
            || ambiguous_allowed.status == StatusCode::NOT_FOUND,
        "ambiguous artwork for granted work must be 200/404, got {}",
        ambiguous_allowed.status
    );
    if ambiguous_allowed.status == StatusCode::OK {
        assert_security_headers(&ambiguous_allowed, "ambiguous artwork");
        let ct = ambiguous_allowed.header("content-type").unwrap_or_default();
        assert!(
            ct.starts_with("image/") && !ct.contains("svg"),
            "ambiguous artwork content-type: `{ct}`"
        );
    }
    let ambiguous_denied = fx
        .bob
        .get(&format!("/api/v1/read/artwork/{denied_epub}/cover"))
        .await;
    assert_denied(&ambiguous_denied, "ambiguous denied work artwork");
    let admin_ambiguous_denied = fx
        .admin
        .get(&format!("/api/v1/read/artwork/{denied_epub}/cover"))
        .await;
    assert!(
        admin_ambiguous_denied.status == StatusCode::OK
            || admin_ambiguous_denied.status == StatusCode::NOT_FOUND,
        "admin ambiguous denied artwork must be 200/404, got {}",
        admin_ambiguous_denied.status
    );
    // Unknown kind / bad id / anonymous: typed errors, never bytes.
    assert_error_envelope(
        &fx.bob
            .get(&format!(
                "/api/v1/read/artwork/series/{allowed_series}/bogus"
            ))
            .await,
        StatusCode::NOT_FOUND,
        "not_found",
        "unknown read artwork kind",
    );
    assert_error_envelope(
        &fx.bob
            .get("/api/v1/read/artwork/series/not-a-number/cover")
            .await,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "malformed read artwork id",
    );
    assert_error_envelope(
        &anon
            .get(&format!(
                "/api/v1/read/artwork/series/{allowed_series}/cover"
            ))
            .await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous read artwork",
    );

    app.shutdown().await;
}
