//! W5-C1 security & privacy regression suite — Read content routes.
//!
//! * Page manifests + page images (`/read/works/{id}/pages`, `/pages/{idx}`):
//!   ACL (ungranted → 403/404, admin → 200), raster bytes with sniffed image
//!   content types, `nosniff`, ETag/304, immutable caching, never HTML/SVG;
//!   reflowable works reject page images with `422 unsupported_media`.
//! * Chapters + resources (`/chapters/{idx}`, `/resources/{*path}`): ACL on
//!   forged/ungranted URLs, admin access, `nosniff`, immutable caching, SVG
//!   resources served sanitized as `image/svg+xml; charset=utf-8`, CSS served
//!   as text/css, unknown resource paths 404.
//! * Artwork (`/read/artwork/...`): explicit work/series forms + ambiguous form,
//!   ACL, raster-only (never SVG), ETag/304, cache headers.
//!
//! Catalog ACL in `security_read.rs`; EPUB XSS content in `security_epub.rs`;
//! traversal in `security_traversal.rs`.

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
use serde_json::Value;

struct ReadFixture {
    admin: TestClient,
    bob: TestClient,
    granted_lib: i64,
    denied_lib: i64,
    allowed_works: Vec<i64>,
    denied_works: Vec<i64>,
    allowed_series: Vec<i64>,
    denied_series: Vec<i64>,
}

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
        allowed_works: read_work_ids(app, granted_lib).await,
        denied_works: read_work_ids(app, denied_lib).await,
        allowed_series: read_series_ids(app, granted_lib).await,
        denied_series: read_series_ids(app, denied_lib).await,
    }
}

/// A denied direct URL must yield a typed 403/404 JSON envelope — never 200,
/// never HTML, never content bytes.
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

/// Extract same-origin `/resources/` URLs from sanitized chapter HTML.
fn resource_urls(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    for needle in ["src=\"", "href=\""] {
        let mut rest = html;
        while let Some(pos) = rest.find(needle) {
            rest = &rest[pos + needle.len()..];
            let Some(end) = rest.find('"') else { break };
            let value = &rest[..end];
            if value.contains("/resources/") && !out.iter().any(|existing| existing == value) {
                out.push(value.to_owned());
            }
            rest = &rest[end..];
        }
    }
    out
}

#[tokio::test]
async fn read_pages_acl_and_page_image_headers() {
    let app = TestApp::new().await;
    let fx = seed_read(&app).await;
    let anon = app.client();

    let allowed_cbz = read_work_for(&app, fx.granted_lib, "Vol. 1 Ch. 1.cbz")
        .await
        .expect("granted CBZ work");
    let denied_pdf = read_work_for(&app, fx.denied_lib, "Mini Book.pdf")
        .await
        .expect("denied PDF work");
    let denied_epub = read_work_for(&app, fx.denied_lib, "Test Novel.epub")
        .await
        .expect("denied EPUB work");
    let denied_html = read_work_for(&app, fx.denied_lib, "Brief HTML Tale.html")
        .await
        .expect("denied HTML work");

    // =====================================================================
    // CBZ (granted): page manifest + PNG/JPEG page bytes + 304.
    // =====================================================================
    let manifest_resp = fx
        .bob
        .get(&format!("/api/v1/read/works/{allowed_cbz}/pages"))
        .await;
    assert_eq!(
        manifest_resp.status,
        StatusCode::OK,
        "pages manifest: {} {}",
        manifest_resp.status,
        manifest_resp.text().chars().take(160).collect::<String>()
    );
    assert_api_json_headers(&manifest_resp, "pages manifest");
    let manifest: Value = manifest_resp.json();
    assert_eq!(manifest["work_id"], allowed_cbz);
    assert_eq!(manifest["reader_kind"], "fixed_page");
    assert_eq!(manifest["format"], "cbz");
    assert_eq!(manifest["page_count"], 3, "fixture CBZ has 3 pages: {manifest}");
    let pages = manifest["pages"].as_array().expect("pages array");
    assert_eq!(pages.len(), 3);
    for (idx, page) in pages.iter().enumerate() {
        assert_eq!(page["index"], idx as i64);
        assert_eq!(
            page["url"],
            format!("/api/v1/read/works/{allowed_cbz}/pages/{idx}"),
            "page URL must be a same-origin reader URL"
        );
    }

    // Page 0 = 001.png; page 1 = 002.jpg; page 2 = 003.png.
    let expected_magic: [(&str, &[u8]); 3] = [
        ("image/png", b"\x89PNG\r\n\x1a\n"),
        ("image/jpeg", &[0xFF, 0xD8, 0xFF]),
        ("image/png", b"\x89PNG\r\n\x1a\n"),
    ];
    for (idx, (expected_type, magic)) in expected_magic.iter().enumerate() {
        let path = format!("/api/v1/read/works/{allowed_cbz}/pages/{idx}");
        let response = fx.bob.get(&path).await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "page {idx}: {} {}",
            response.status,
            response.text().chars().take(160).collect::<String>()
        );
        assert_security_headers(&response, &format!("page image {idx}"));
        let content_type = response.header("content-type").unwrap_or_default();
        assert!(
            content_type.starts_with(expected_type),
            "page {idx}: expected `{expected_type}`, got `{content_type}`"
        );
        assert!(!content_type.contains("html") && !content_type.contains("svg"));
        assert_eq!(response.header("x-content-type-options").as_deref(), Some("nosniff"));
        let cache = response.header("cache-control").unwrap_or_default();
        assert!(
            cache.contains("max-age") || cache.contains("immutable"),
            "page {idx}: expected cache headers, got `{cache}`"
        );
        assert!(
            response.body.starts_with(magic),
            "page {idx}: bytes do not match {expected_type} magic"
        );
        assert!(!response.body.is_empty());
        if let Some(etag) = response.header("etag") {
            let conditional = raw_request(
                &app,
                "GET",
                &path,
                &[("cookie", &fx.bob.cookies), ("if-none-match", &etag)],
                None,
            )
            .await;
            assert_eq!(
                conditional.status,
                StatusCode::NOT_MODIFIED,
                "page {idx}: ETag conditional must be 304"
            );
            assert_security_headers(&conditional, &format!("page 304 {idx}"));
            assert!(conditional.body.is_empty());
        }
    }

    // Out-of-range / malformed page indices never read outside the archive.
    for bad in ["3", "999", "-1"] {
        let response = fx
            .bob
            .get(&format!("/api/v1/read/works/{allowed_cbz}/pages/{bad}"))
            .await;
        assert!(
            response.status == StatusCode::NOT_FOUND || response.status == StatusCode::BAD_REQUEST,
            "page index {bad} must be 404/400, got {}",
            response.status
        );
        assert_not_html(&response, &format!("bad page index {bad}"));
    }
    let non_numeric = fx
        .bob
        .get(&format!("/api/v1/read/works/{allowed_cbz}/pages/abc"))
        .await;
    assert!(
        non_numeric.status.is_client_error(),
        "non-numeric page index must be 4xx, got {}",
        non_numeric.status
    );
    assert_not_html(&non_numeric, "non-numeric page index");
    assert_error_envelope(
        &anon
            .get(&format!("/api/v1/read/works/{allowed_cbz}/pages/0"))
            .await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous page image",
    );
    assert_error_envelope(
        &anon
            .get(&format!("/api/v1/read/works/{allowed_cbz}/pages"))
            .await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous pages manifest",
    );

    // =====================================================================
    // Denied PDF: manifest + rendered page images are 403 for bob, 200 admin.
    // =====================================================================
    assert_denied(
        &fx.bob.get(&format!("/api/v1/read/works/{denied_pdf}/pages")).await,
        "denied PDF pages manifest",
    );
    assert_denied(
        &fx.bob.get(&format!("/api/v1/read/works/{denied_pdf}/pages/0")).await,
        "denied PDF page image",
    );
    let admin_pdf_manifest_resp = fx
        .admin
        .get(&format!("/api/v1/read/works/{denied_pdf}/pages"))
        .await;
    assert_eq!(
        admin_pdf_manifest_resp.status,
        StatusCode::OK,
        "admin PDF pages manifest: {} {}",
        admin_pdf_manifest_resp.status,
        admin_pdf_manifest_resp.text().chars().take(160).collect::<String>()
    );
    let admin_pdf_manifest: Value = admin_pdf_manifest_resp.json();
    assert_eq!(admin_pdf_manifest["reader_kind"], "fixed_page");
    assert_eq!(admin_pdf_manifest["format"], "pdf");
    assert_eq!(admin_pdf_manifest["page_count"], 2, "fixture PDF has 2 pages: {admin_pdf_manifest}");
    assert_eq!(admin_pdf_manifest["pages"].as_array().map(Vec::len), Some(2));
    for idx in 0..2 {
        let response = fx
            .admin
            .get(&format!("/api/v1/read/works/{denied_pdf}/pages/{idx}"))
            .await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "admin PDF page {idx}: {} {}",
            response.status,
            response.text().chars().take(160).collect::<String>()
        );
        assert_security_headers(&response, &format!("admin PDF page {idx}"));
        let content_type = response.header("content-type").unwrap_or_default();
        assert!(
            content_type.starts_with("image/"),
            "admin PDF page {idx}: expected image bytes, got `{content_type}`"
        );
        assert!(!content_type.contains("html") && !content_type.contains("svg"));
        assert_eq!(response.header("x-content-type-options").as_deref(), Some("nosniff"));
        assert!(!response.body.is_empty(), "admin PDF page {idx}: empty body");
    }
    let pdf_oob = fx
        .admin
        .get(&format!("/api/v1/read/works/{denied_pdf}/pages/2"))
        .await;
    assert!(
        pdf_oob.status == StatusCode::NOT_FOUND || pdf_oob.status == StatusCode::BAD_REQUEST,
        "out-of-range PDF page must be 404/400, got {}",
        pdf_oob.status
    );
    // Denied HTML work: pages manifest + page image both denied for bob.
    assert_denied(
        &fx.bob.get(&format!("/api/v1/read/works/{denied_html}/pages")).await,
        "denied HTML pages manifest",
    );
    assert_denied(
        &fx.bob.get(&format!("/api/v1/read/works/{denied_html}/pages/0")).await,
        "denied HTML page image",
    );

    // =====================================================================
    // Reflowable EPUB: admin manifest lists chapters; page image → 422.
    // =====================================================================
    assert_denied(
        &fx.bob.get(&format!("/api/v1/read/works/{denied_epub}/pages")).await,
        "denied EPUB pages manifest",
    );
    assert_denied(
        &fx.bob.get(&format!("/api/v1/read/works/{denied_epub}/pages/0")).await,
        "denied EPUB page image",
    );
    let epub_manifest_resp = fx
        .admin
        .get(&format!("/api/v1/read/works/{denied_epub}/pages"))
        .await;
    assert_eq!(epub_manifest_resp.status, StatusCode::OK, "admin EPUB manifest: {}", epub_manifest_resp.text());
    let epub_manifest: Value = epub_manifest_resp.json();
    assert_eq!(epub_manifest["reader_kind"], "reflowable");
    assert_eq!(epub_manifest["format"], "epub");
    assert!(
        epub_manifest["pages"].as_array().is_some_and(Vec::is_empty),
        "reflowable works must not expose page image URLs: {epub_manifest}"
    );
    assert_eq!(
        epub_manifest["chapters"].as_array().map(Vec::len),
        Some(3),
        "fixture EPUB exposes its 3 chapters: {epub_manifest}"
    );
    for chapter in epub_manifest["chapters"].as_array().expect("chapters") {
        assert!(chapter["index"].is_i64());
        assert!(chapter["title"].as_str().is_some_and(|t| !t.is_empty()));
        assert!(chapter["word_count"].as_i64().is_some_and(|w| w >= 0));
    }
    let reflowable_page = fx
        .admin
        .get(&format!("/api/v1/read/works/{denied_epub}/pages/0"))
        .await;
    assert_error_envelope(
        &reflowable_page,
        StatusCode::UNPROCESSABLE_ENTITY,
        "unsupported_media",
        "page image for reflowable EPUB",
    );
    // ACL is checked before the reflowable error: bob gets 403/404, not 422.
    let bob_reflowable_page = fx
        .bob
        .get(&format!("/api/v1/read/works/{denied_epub}/pages/0"))
        .await;
    assert_denied(&bob_reflowable_page, "denied reflowable page image");

    // Missing work ids are 404 for everyone.
    assert_error_envelope(
        &fx.bob.get("/api/v1/read/works/999999/pages").await,
        StatusCode::NOT_FOUND,
        "not_found",
        "missing work pages",
    );
    assert_error_envelope(
        &fx.bob.get("/api/v1/read/works/999999/pages/0").await,
        StatusCode::NOT_FOUND,
        "not_found",
        "missing work page image",
    );

    let _ = (&fx.allowed_works, &fx.denied_works);
    app.shutdown().await;
}

#[tokio::test]
async fn read_chapters_resources_and_artwork_enforce_acl_and_headers() {
    let app = TestApp::new().await;
    let fx = seed_read(&app).await;
    let anon = app.client();

    let allowed_cbz = read_work_for(&app, fx.granted_lib, "Vol. 1 Ch. 1.cbz")
        .await
        .expect("granted CBZ work");
    let denied_epub = read_work_for(&app, fx.denied_lib, "Test Novel.epub")
        .await
        .expect("denied EPUB work");
    let denied_html = read_work_for(&app, fx.denied_lib, "Brief HTML Tale.html")
        .await
        .expect("denied HTML work");
    let allowed_series = fx.allowed_series[0];
    let denied_series = fx.denied_series[0];

    // =====================================================================
    // Chapters: ACL first, then content; admin reads denied library content.
    // =====================================================================
    assert_denied(
        &fx.bob
            .get(&format!("/api/v1/read/works/{denied_epub}/chapters/0"))
            .await,
        "denied EPUB chapter",
    );
    assert_error_envelope(
        &anon
            .get(&format!("/api/v1/read/works/{denied_epub}/chapters/0"))
            .await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous chapter",
    );
    let chapter_resp = fx
        .admin
        .get(&format!("/api/v1/read/works/{denied_epub}/chapters/0"))
        .await;
    assert_eq!(
        chapter_resp.status,
        StatusCode::OK,
        "admin EPUB chapter: {} {}",
        chapter_resp.status,
        chapter_resp.text().chars().take(160).collect::<String>()
    );
    assert_api_json_headers(&chapter_resp, "chapter content");
    let chapter: Value = chapter_resp.json();
    assert_eq!(chapter["work_id"], denied_epub);
    assert_eq!(chapter["index"], 0);
    assert_eq!(chapter["total_chapters"], 3);
    assert_eq!(chapter["translated"], false);
    assert_eq!(
        chapter["resources_base"],
        format!("/api/v1/read/works/{denied_epub}/resources/"),
        "EPUB chapter must advertise its same-origin resource base"
    );
    let chapter_html = chapter["html"].as_str().expect("chapter html");
    assert!(
        chapter_html.contains("Chapter 1") || chapter_html.contains("Beginning"),
        "chapter content missing expected text: {chapter_html}"
    );
    assert!(!chapter_html.contains("<script"), "chapter HTML must be sanitized: {chapter_html}");
    assert!(!chapter_html.contains("onclick"), "chapter HTML must have no event handlers");
    assert!(!chapter_html.contains("javascript:"), "chapter HTML must have no javascript: URLs");

    // Chapter 2 (index 1) embeds the EPUB SVG scene image → rewritten resource URL.
    let chapter2_resp = fx
        .admin
        .get(&format!("/api/v1/read/works/{denied_epub}/chapters/1"))
        .await;
    assert_eq!(chapter2_resp.status, StatusCode::OK, "admin EPUB chapter 2: {}", chapter2_resp.text());
    let chapter2: Value = chapter2_resp.json();
    let chapter2_html = chapter2["html"].as_str().expect("chapter 2 html");
    assert!(
        chapter2_html.contains("Chapter 2") || chapter2_html.contains("Middle"),
        "chapter 2 content missing expected text: {chapter2_html}"
    );
    let urls = resource_urls(chapter2_html);
    assert!(
        urls.iter().any(|url| url.ends_with("scene.svg")),
        "chapter 2 must rewrite the SVG image to a same-origin resource URL: {chapter2_html}"
    );
    let scene_url = urls
        .iter()
        .find(|url| url.ends_with("scene.svg"))
        .expect("scene.svg resource URL")
        .clone();
    assert!(
        scene_url.starts_with(&format!("/api/v1/read/works/{denied_epub}/resources/")),
        "resource URL must stay under the work's resource route: {scene_url}"
    );

    // Denied work resource: bob → 403/404 (ACL before lookup), admin → 200.
    let bob_scene = fx.bob.get(&scene_url).await;
    assert_denied(&bob_scene, "denied EPUB resource");
    assert!(
        !bob_scene.text().contains("<svg"),
        "denied resource must not leak SVG bytes"
    );
    let scene_resp = fx.admin.get(&scene_url).await;
    assert_eq!(
        scene_resp.status,
        StatusCode::OK,
        "admin EPUB resource {scene_url}: {} {}",
        scene_resp.status,
        scene_resp.text().chars().take(160).collect::<String>()
    );
    assert_security_headers(&scene_resp, "EPUB SVG resource");
    assert_eq!(
        scene_resp.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    let scene_ct = scene_resp.header("content-type").unwrap_or_default();
    assert!(
        scene_ct.starts_with("image/svg+xml"),
        "SVG resource must be served as image/svg+xml, got `{scene_ct}`"
    );
    assert!(!scene_ct.contains("html"));
    let scene_text = scene_resp.text();
    assert!(scene_text.contains("<svg"), "resource must be an SVG document: {scene_text}");
    assert!(scene_text.contains("viewBox=\"0 0 120 80\""), "camelCase viewBox must survive: {scene_text}");
    assert!(
        scene_text.contains("preserveAspectRatio=\"xMidYMid meet\""),
        "preserveAspectRatio must survive: {scene_text}"
    );
    assert!(
        scene_text.contains("<rect") && scene_text.contains("<circle"),
        "SVG shapes must be preserved: {scene_text}"
    );
    assert!(!scene_text.contains("<script"), "SVG resource must be sanitized: {scene_text}");
    assert!(!scene_text.contains("onload"), "SVG resource must have no event handlers: {scene_text}");
    assert!(!scene_text.contains("javascript:"), "SVG resource must have no javascript: URLs");
    let without_namespaces = scene_text
        .replace("http://www.w3.org/2000/svg", "")
        .replace("http://www.w3.org/1999/xlink", "");
    assert!(
        !without_namespaces.contains("http://") && !without_namespaces.contains("https://"),
        "SVG resource must have no external references outside the XML namespaces: {scene_text}"
    );
    assert!(!scene_text.contains("evil.example"), "SVG resource leaked an external reference: {scene_text}");
    let resource_cache = scene_resp.header("cache-control").unwrap_or_default();
    assert!(
        resource_cache.contains("max-age") || resource_cache.contains("immutable"),
        "resource cache headers: `{resource_cache}`"
    );
    if let Some(etag) = scene_resp.header("etag") {
        let conditional = raw_request(
            &app,
            "GET",
            &scene_url,
            &[("cookie", &fx.admin.cookies), ("if-none-match", &etag)],
            None,
        )
        .await;
        assert_eq!(conditional.status, StatusCode::NOT_MODIFIED, "resource ETag must give 304");
        assert_security_headers(&conditional, "resource 304");
    }
    // CSS resource in the same EPUB: text/css, ACL enforced.
    let css_url = format!("/api/v1/read/works/{denied_epub}/resources/styles/book.css");
    assert_denied(&fx.bob.get(&css_url).await, "denied EPUB CSS resource");
    let css = fx.admin.get(&css_url).await;
    assert_eq!(css.status, StatusCode::OK, "admin EPUB CSS: {} {}", css.status, css.text());
    assert_security_headers(&css, "EPUB CSS resource");
    let css_ct = css.header("content-type").unwrap_or_default();
    assert!(css_ct.starts_with("text/css"), "CSS resource content-type: `{css_ct}`");
    assert!(!css_ct.contains("html"));
    // Unknown resource path → 404 (never a filesystem lookup).
    let missing_resource = fx
        .admin
        .get(&format!("/api/v1/read/works/{denied_epub}/resources/does/not/exist.png"))
        .await;
    assert_error_envelope(
        &missing_resource,
        StatusCode::NOT_FOUND,
        "not_found",
        "missing EPUB resource",
    );
    // An ungranted member guessing a resource path is denied before lookup too.
    assert_denied(
        &fx.bob
            .get(&format!("/api/v1/read/works/{denied_epub}/resources/does/not/exist.png"))
            .await,
        "denied missing resource",
    );

    // HTML work: chapter content sanitized (script/onclick/javascript stripped).
    assert_denied(
        &fx.bob
            .get(&format!("/api/v1/read/works/{denied_html}/chapters/0"))
            .await,
        "denied HTML chapter",
    );
    let html_chapter_resp = fx
        .admin
        .get(&format!("/api/v1/read/works/{denied_html}/chapters/0"))
        .await;
    assert_eq!(
        html_chapter_resp.status,
        StatusCode::OK,
        "admin HTML chapter: {} {}",
        html_chapter_resp.status,
        html_chapter_resp.text().chars().take(160).collect::<String>()
    );
    let html_chapter: Value = html_chapter_resp.json();
    let sanitized_html = html_chapter["html"].as_str().expect("html chapter body");
    assert!(
        sanitized_html.contains("Brief HTML Tale"),
        "sanitized chapter must keep its heading/body: {sanitized_html}"
    );
    assert!(
        sanitized_html.contains("morning fog lifted slowly"),
        "sanitized chapter must keep its paragraphs: {sanitized_html}"
    );
    let sanitized_lower = sanitized_html.to_ascii_lowercase();
    assert!(!sanitized_html.contains("<script"), "HTML chapter must strip <script>: {sanitized_html}");
    assert!(!sanitized_html.contains("alert("), "HTML chapter must strip script/handler payloads: {sanitized_html}");
    assert!(!sanitized_html.contains("onclick"), "HTML chapter must strip onclick: {sanitized_html}");
    // The fixture prose mentions "javascript: URL" as text; the executable URL
    // in the link href must be gone.
    assert!(
        !sanitized_lower.contains("javascript:alert")
            && !sanitized_lower.contains("href=\"javascript")
            && !sanitized_lower.contains("href='javascript"),
        "HTML chapter must strip javascript: URLs: {sanitized_html}"
    );
    assert_eq!(html_chapter["translated"], false);

    // Non-existent chapter indexes → 404; legacy CBZ chapter read → 404.
    assert_error_envelope(
        &fx.admin
            .get(&format!("/api/v1/read/works/{denied_epub}/chapters/99"))
            .await,
        StatusCode::NOT_FOUND,
        "not_found",
        "missing chapter index",
    );
    assert_error_envelope(
        &fx.admin
            .get(&format!("/api/v1/read/works/{denied_epub}/chapters/-1"))
            .await,
        StatusCode::NOT_FOUND,
        "not_found",
        "negative chapter index",
    );
    let cbz_chapter = fx
        .bob
        .get(&format!("/api/v1/read/works/{allowed_cbz}/chapters/0"))
        .await;
    assert_error_envelope(
        &cbz_chapter,
        StatusCode::NOT_FOUND,
        "not_found",
        "chapter read on fixed-page CBZ",
    );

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
    assert!(!cover_ct.contains("svg"), "read artwork must never serve SVG: `{cover_ct}`");
    assert_eq!(cover.header("x-content-type-options").as_deref(), Some("nosniff"));
    assert!(!cover.body.is_empty());
    let cover_cache = cover.header("cache-control").unwrap_or_default();
    assert!(
        cover_cache.contains("max-age") || cover_cache.contains("immutable"),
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
        assert_eq!(conditional.status, StatusCode::NOT_MODIFIED, "read artwork ETag must give 304");
        assert_security_headers(&conditional, "read artwork 304");
        assert!(conditional.body.is_empty());
    }
    // Denied series cover: bob 403/404 with no image bytes; admin 200.
    let denied_series_cover = format!("/api/v1/read/artwork/series/{denied_series}/cover");
    let denied_cover = fx.bob.get(&denied_series_cover).await;
    assert_denied(&denied_cover, "denied series cover");
    assert!(
        !denied_cover.header("content-type").unwrap_or_default().starts_with("image/"),
        "denied artwork must not return image bytes"
    );
    let admin_denied_cover = fx.admin.get(&denied_series_cover).await;
    assert_eq!(
        admin_denied_cover.status,
        StatusCode::OK,
        "admin series cover: {} {}",
        admin_denied_cover.status,
        admin_denied_cover.text().chars().take(160).collect::<String>()
    );
    assert_security_headers(&admin_denied_cover, "admin series cover");
    assert!(admin_denied_cover.header("content-type").unwrap_or_default().starts_with("image/"));

    // Work cover explicit route: ebook cover extracted from the EPUB, or 404.
    let denied_work_cover = format!("/api/v1/read/artwork/work/{denied_epub}/cover");
    assert_denied(&fx.bob.get(&denied_work_cover).await, "denied work cover");
    let admin_work_cover = fx.admin.get(&denied_work_cover).await;
    assert!(
        admin_work_cover.status == StatusCode::OK || admin_work_cover.status == StatusCode::NOT_FOUND,
        "admin work cover must be 200 or 404, got {}: {}",
        admin_work_cover.status,
        admin_work_cover.text().chars().take(120).collect::<String>()
    );
    if admin_work_cover.status == StatusCode::OK {
        assert_security_headers(&admin_work_cover, "admin work cover");
        let ct = admin_work_cover.header("content-type").unwrap_or_default();
        assert!(ct.starts_with("image/") && !ct.contains("svg"), "work cover content-type: `{ct}`");
    }
    // Ambiguous form resolves work first, then series; must never leak or SVG.
    let ambiguous_allowed = fx.bob.get(&format!("/api/v1/read/artwork/{allowed_cbz}/cover")).await;
    assert!(
        ambiguous_allowed.status == StatusCode::OK || ambiguous_allowed.status == StatusCode::NOT_FOUND,
        "ambiguous artwork for granted work must be 200/404, got {}",
        ambiguous_allowed.status
    );
    if ambiguous_allowed.status == StatusCode::OK {
        assert_security_headers(&ambiguous_allowed, "ambiguous artwork");
        let ct = ambiguous_allowed.header("content-type").unwrap_or_default();
        assert!(ct.starts_with("image/") && !ct.contains("svg"), "ambiguous artwork content-type: `{ct}`");
    }
    let ambiguous_denied = fx.bob.get(&format!("/api/v1/read/artwork/{denied_epub}/cover")).await;
    assert_denied(&ambiguous_denied, "ambiguous denied work artwork");
    let admin_ambiguous_denied = fx.admin.get(&format!("/api/v1/read/artwork/{denied_epub}/cover")).await;
    assert!(
        admin_ambiguous_denied.status == StatusCode::OK || admin_ambiguous_denied.status == StatusCode::NOT_FOUND,
        "admin ambiguous denied artwork must be 200/404, got {}",
        admin_ambiguous_denied.status
    );
    // Unknown kind / bad id / anonymous: typed errors, never bytes.
    assert_error_envelope(
        &fx.bob
            .get(&format!("/api/v1/read/artwork/series/{allowed_series}/bogus"))
            .await,
        StatusCode::NOT_FOUND,
        "not_found",
        "unknown read artwork kind",
    );
    assert_error_envelope(
        &fx.bob.get("/api/v1/read/artwork/series/not-a-number/cover").await,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "malformed read artwork id",
    );
    assert_error_envelope(
        &anon
            .get(&format!("/api/v1/read/artwork/series/{allowed_series}/cover"))
            .await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous read artwork",
    );

    let _ = (&fx.allowed_works, &fx.denied_works);
    app.shutdown().await;
}
