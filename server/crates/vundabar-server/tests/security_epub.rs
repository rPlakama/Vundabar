//! W5-C1 security & privacy regression suite — EPUB SVG XSS sanitization.
//!
//! Route-level (real scanner + reader routes, committed fixture):
//! * `tests/fixtures/security/malicious-svg.epub` declares `evil.svg` with the
//!   parameterised MIME `image/svg+xml; charset=utf-8`; the chapter embeds it
//!   via a relative `<img src>`. The rewritten resource URL must serve a
//!   **sanitized** `image/svg+xml` document: no `<script>`, `onload`, `onclick`,
//!   `javascript:`, `xlink:href` or external `https://evil.example` references,
//!   while canonical camelCase attributes (`viewBox`, `preserveAspectRatio`)
//!   and the `<rect>`/`<circle>` shapes survive unchanged.
//! * `Brief HTML Tale.html` chapter HTML must strip `<script>`, `onclick` and
//!   `javascript:` while preserving prose.
//! * A crafted EPUB whose manifest declares `IMAGE/SVG+XML; Charset=UTF-8`
//!   (uppercase + parameters) with `<foreignObject>`, `<style>@import`,
//!   animation handlers and external hrefs must still be sanitized.
//!
//! Unit-level: `sanitize_svg_bytes` / `sanitize_svg` + `is_svg_mime` /
//! `base_mime` / `normalized_mime_or_guess` prove the MIME normalization cannot
//! route around the SVG sanitizer.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use std::io::Write as _;
use std::path::Path;

use axum::http::StatusCode;
use security_support::common::{TestApp, TestClient, TestResponse};
use security_support::*;
use serde_json::Value;
use vundabar_metadata::base_mime;
use vundabar_server::read::formats::sanitize::is_svg_mime;
use vundabar_server::read::formats::sanitize_svg::{sanitize_svg, sanitize_svg_bytes};
use vundabar_server::read::formats::urlpath::normalized_mime_or_guess;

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

/// Assert the served SVG body is sanitized and preserves the safe geometry.
fn assert_sanitized_svg(response: &TestResponse, label: &str) -> String {
    assert_eq!(
        response.status,
        StatusCode::OK,
        "{label}: {} {}",
        response.status,
        response.text().chars().take(160).collect::<String>()
    );
    assert_security_headers(response, label);
    assert_eq!(
        response.header("x-content-type-options").as_deref(),
        Some("nosniff"),
        "{label}: SVG resources must be nosniff"
    );
    let content_type = response.header("content-type").unwrap_or_default();
    assert!(
        content_type.starts_with("image/svg+xml"),
        "{label}: expected image/svg+xml, got `{content_type}`"
    );
    assert!(
        !content_type.contains("html"),
        "{label}: SVG must not be served as HTML"
    );
    let body = response.text();
    let lower = body.to_ascii_lowercase();
    for forbidden in [
        "<script",
        "onload",
        "onclick",
        "onbegin",
        "onerror",
        "javascript:",
        "evil.example",
        "xlink:href",
        "<foreignobject",
        "@import",
        "alert(",
        "<iframe",
        "<embed",
        "<object",
    ] {
        assert!(
            !lower.contains(forbidden),
            "{label}: sanitized SVG still contains `{forbidden}`: {body}"
        );
    }
    // No external http(s) reference outside the SVG/XLink namespace declarations.
    for line in body.lines() {
        let stripped = line
            .replace("http://www.w3.org/2000/svg", "")
            .replace("http://www.w3.org/1999/xlink", "");
        assert!(
            !stripped.contains("http://") && !stripped.contains("https://"),
            "{label}: sanitized SVG still has an external URL: {line}"
        );
    }
    body
}

/// Assert the canonical SVG geometry/attributes are preserved verbatim.
fn assert_svg_geometry_preserved(body: &str, view_box: &str, aspect: &str, label: &str) {
    assert!(body.contains("<svg"), "{label}: root <svg> missing: {body}");
    assert!(
        body.contains(&format!("viewBox=\"{view_box}\"")),
        "{label}: camelCase viewBox must be preserved: {body}"
    );
    assert!(
        body.contains(&format!("preserveAspectRatio=\"{aspect}\"")),
        "{label}: preserveAspectRatio must be preserved: {body}"
    );
    assert!(
        body.contains("<rect"),
        "{label}: <rect> must be preserved: {body}"
    );
    assert!(
        body.contains("<circle"),
        "{label}: <circle> must be preserved: {body}"
    );
}

/// Write a minimal EPUB3 zip with one XHTML chapter embedding `../images/evil.svg`.
fn write_crafted_epub(path: &Path, svg_mime: &str, svg: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create crafted epub dir");
    }
    let file = std::fs::File::create(path).expect("create crafted epub");
    let mut writer = zip::ZipWriter::new(file);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    writer
        .start_file("mimetype", stored)
        .expect("mimetype entry");
    writer
        .write_all(b"application/epub+zip")
        .expect("mimetype bytes");

    let container = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;
    let opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id" xml:lang="en">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="book-id">urn:uuid:9f8e7d6c-5b4a-4321-8fed-cba987654321</dc:identifier>
    <dc:title>Crafted SVG XSS</dc:title>
    <dc:creator id="creator">Security Suite</dc:creator>
    <dc:language>en</dc:language>
    <meta property="dcterms:modified">2024-01-01T00:00:00Z</meta>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="chapter1" href="text/chapter1.xhtml" media-type="application/xhtml+xml"/>
    <item id="evil-svg" href="images/evil.svg" media-type="{svg_mime}"/>
  </manifest>
  <spine>
    <itemref idref="chapter1"/>
  </spine>
</package>
"#
    );
    let nav = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="en" lang="en">
<head><meta charset="utf-8"/><title>Contents</title></head>
<body><nav epub:type="toc" id="toc"><h1>Contents</h1><ol><li><a href="text/chapter1.xhtml">Crafted SVG XSS</a></li></ol></nav></body>
</html>
"#;
    let chapter = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="en" lang="en">
<head><meta charset="utf-8"/><title>Crafted SVG XSS</title></head>
<body>
  <h1>Crafted SVG XSS</h1>
  <p>This chapter embeds a crafted SVG with a parameterised, uppercased MIME type.</p>
  <p><img src="../images/evil.svg" alt="Crafted SVG diagram"/></p>
</body>
</html>
"#;

    for (name, content) in [
        ("META-INF/container.xml", container.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/nav.xhtml", nav.as_bytes()),
        ("OEBPS/text/chapter1.xhtml", chapter.as_bytes()),
        ("OEBPS/images/evil.svg", svg.as_bytes()),
    ] {
        writer.start_file(name, deflated).expect("zip entry");
        writer.write_all(content).expect("zip bytes");
    }
    writer.finish().expect("finish crafted epub");
}

/// Seed a temp Read library with the committed malicious EPUB + HTML fixture.
async fn seed_fixture_library(app: &TestApp) -> (TestClient, TestClient, i64, i64, i64) {
    let admin = app.setup_admin("admin", "password123").await;
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;

    let root = app.dir.path().join("epub-fixture-lib");
    std::fs::create_dir_all(&root).expect("create epub fixture lib");
    std::fs::copy(
        fixtures_root().join("security/malicious-svg.epub"),
        root.join("malicious-svg.epub"),
    )
    .expect("copy malicious epub");
    std::fs::copy(
        fixtures_root().join("read-library/novels/Brief HTML Tale.html"),
        root.join("Brief HTML Tale.html"),
    )
    .expect("copy html fixture");
    let lib = app
        .insert_library("EPUB Fixture", "read", "novels", &root.to_string_lossy())
        .await;
    app.grant_access(bob_id, lib).await;
    scan_library(app, lib).await;

    let evil = read_work_for(app, lib, "malicious-svg.epub")
        .await
        .expect("malicious-svg.epub must be indexed");
    let html = read_work_for(app, lib, "Brief HTML Tale.html")
        .await
        .expect("Brief HTML Tale.html must be indexed");
    (admin, bob, lib, evil, html)
}

#[tokio::test]
async fn malicious_epub_svg_and_html_chapters_are_sanitized_end_to_end() {
    let app = TestApp::new().await;
    let (admin, bob, _lib, evil, html) = seed_fixture_library(&app).await;

    // =====================================================================
    // 1. Chapter HTML: script/onload/javascript stripped, image rewritten.
    // =====================================================================
    let chapter_resp = bob
        .get(&format!("/api/v1/read/works/{evil}/chapters/0"))
        .await;
    assert_eq!(
        chapter_resp.status,
        StatusCode::OK,
        "malicious EPUB chapter: {} {}",
        chapter_resp.status,
        chapter_resp.text().chars().take(200).collect::<String>()
    );
    assert_api_json_headers(&chapter_resp, "malicious EPUB chapter");
    let chapter: Value = chapter_resp.json();
    let chapter_html = chapter["html"].as_str().expect("chapter html");
    let lower = chapter_html.to_ascii_lowercase();
    for forbidden in [
        "<script",
        "onload",
        "onclick",
        "javascript:",
        "evil.example",
        "alert(",
    ] {
        assert!(
            !lower.contains(forbidden),
            "chapter HTML still contains `{forbidden}`: {chapter_html}"
        );
    }
    assert!(
        chapter_html.contains("Malicious SVG Fixture"),
        "chapter heading/text must be preserved: {chapter_html}"
    );
    assert_eq!(
        chapter["resources_base"],
        format!("/api/v1/read/works/{evil}/resources/")
    );

    let urls = resource_urls(chapter_html);
    assert!(
        urls.iter().any(|url| url.ends_with("evil.svg")),
        "chapter must rewrite the embedded SVG to a same-origin resource URL: {chapter_html}"
    );
    let resource_url = urls
        .iter()
        .find(|url| url.ends_with("evil.svg"))
        .expect("evil.svg resource URL")
        .clone();
    assert!(
        resource_url.starts_with(&format!("/api/v1/read/works/{evil}/resources/")),
        "resource URL must stay under the work's resource route: {resource_url}"
    );

    // =====================================================================
    // 2. Resource: `image/svg+xml; charset=utf-8` is sanitized, not raw.
    // =====================================================================
    let svg_resp = bob.get(&resource_url).await;
    let svg_body = assert_sanitized_svg(&svg_resp, "fixture evil.svg resource");
    assert_svg_geometry_preserved(&svg_body, "0 0 120 80", "xMidYMid meet", "fixture evil.svg");
    assert!(
        svg_body.contains(
            "<rect x=\"4\" y=\"4\" width=\"112\" height=\"72\" rx=\"8\" fill=\"#0f766e\"/>"
        ),
        "SVG rect geometry must survive unchanged: {svg_body}"
    );
    assert!(
        svg_body.contains("<circle cx=\"60\" cy=\"38\" r=\"16\" fill=\"#f97316\"/>"),
        "SVG circle geometry must survive unchanged: {svg_body}"
    );
    // The sanitized document must still be well-formed XML.
    let reparsed = sanitize_svg(&svg_body).expect("sanitized SVG must remain well-formed");
    assert!(reparsed.contains("viewBox=\"0 0 120 80\""));

    // Alternate URL spellings / query params / Accept headers must never serve
    // the raw fixture: any 200 response is sanitized; otherwise 4xx/404.
    let base = format!("/api/v1/read/works/{evil}/resources/");
    let variants = [
        format!("{base}images/evil.svg"),
        format!("{base}OEBPS/images/evil.svg"),
        format!("{base}evil.svg"),
        format!("{base}%69mages/evil.svg"),
        format!("{resource_url}?download=1"),
        format!("{resource_url}?raw=1"),
        format!("{resource_url}?original=1"),
    ];
    let mut served_sanitized = 0usize;
    for url in &variants {
        let response = bob.get(url).await;
        if response.status == StatusCode::OK {
            served_sanitized += 1;
            let body = assert_sanitized_svg(&response, &format!("resource variant {url}"));
            assert_svg_geometry_preserved(&body, "0 0 120 80", "xMidYMid meet", url);
        } else {
            assert!(
                response.status.is_client_error(),
                "resource variant {url}: unexpected status {}",
                response.status
            );
            assert_not_html(&response, &format!("resource variant {url}"));
            assert!(
                !response.text().contains("evil.example"),
                "resource variant {url} leaked raw SVG content"
            );
        }
    }
    assert!(
        served_sanitized >= 1,
        "at least the rewritten resource URL must be served"
    );
    // `Accept: application/octet-stream` must not opt out of sanitization.
    let raw_accept = raw_request(
        &app,
        "GET",
        &resource_url,
        &[
            ("cookie", &bob.cookies),
            ("accept", "application/octet-stream, image/svg+xml;q=0.1"),
        ],
        None,
    )
    .await;
    if raw_accept.status == StatusCode::OK {
        assert_sanitized_svg(&raw_accept, "resource with octet-stream Accept");
    } else {
        assert!(raw_accept.status.is_client_error());
    }
    // Admin sees the same sanitized bytes (no raw bypass for privileged callers).
    let admin_svg = admin.get(&resource_url).await;
    let admin_body = assert_sanitized_svg(&admin_svg, "admin evil.svg resource");
    assert_svg_geometry_preserved(&admin_body, "0 0 120 80", "xMidYMid meet", "admin evil.svg");
    // Anonymous resource access is 401.
    assert_error_envelope(
        &app.client().get(&resource_url).await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous EPUB resource",
    );

    // =====================================================================
    // 3. HTML fixture chapter: script, onclick and javascript: neutralized.
    // =====================================================================
    let html_resp = bob
        .get(&format!("/api/v1/read/works/{html}/chapters/0"))
        .await;
    assert_eq!(
        html_resp.status,
        StatusCode::OK,
        "HTML fixture chapter: {} {}",
        html_resp.status,
        html_resp.text().chars().take(200).collect::<String>()
    );
    let html_chapter: Value = html_resp.json();
    let safe_html = html_chapter["html"].as_str().expect("HTML chapter html");
    let safe_lower = safe_html.to_ascii_lowercase();
    // Note: the fixture prose itself says "points at a javascript: URL", so the
    // literal phrase may remain as text; what must be gone is any script,
    // handler or executable URL in markup.
    for forbidden in [
        "<script",
        "onclick",
        "onerror",
        "javascript:alert",
        "href=\"javascript",
        "href='javascript",
        "alert(",
    ] {
        assert!(
            !safe_lower.contains(forbidden),
            "HTML chapter still contains `{forbidden}`: {safe_html}"
        );
    }
    assert!(
        !safe_lower.contains("unsafe link</a>") || !safe_lower.contains("href="),
        "dangerous link markup must be neutralized: {safe_html}"
    );
    assert!(
        safe_html.contains("Brief HTML Tale"),
        "HTML chapter heading must be preserved: {safe_html}"
    );
    assert!(
        safe_html.contains("morning fog lifted slowly"),
        "HTML chapter prose must be preserved: {safe_html}"
    );
    assert!(
        safe_html.contains("This paragraph deliberately carries an inline event handler"),
        "handler-bearing paragraph text may remain, its handler must not: {safe_html}"
    );
    assert!(
        safe_lower.contains("unsafe link"),
        "link text may remain; its dangerous href must not: {safe_html}"
    );

    app.shutdown().await;
}

#[tokio::test]
async fn crafted_epub_with_uppercase_parameterised_svg_mime_is_sanitized() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;

    let crafted_svg = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 200 100" preserveAspectRatio="xMinYMin slice" width="200" height="100" onload="alert('svg onload')">
  <script type="text/javascript">alert('crafted svg')</script>
  <foreignObject width="20" height="20"><body xmlns="http://www.w3.org/1999/xhtml"><script>alert('foreign')</script></body></foreignObject>
  <style>@import url(https://evil.example/x.css); .a { fill: url(https://evil.example/y.svg); }</style>
  <rect x="1" y="2" width="30" height="40" fill="#123456"/>
  <circle cx="100" cy="50" r="10" fill="#abcdef"/>
  <a xlink:href="javascript:alert('link')" href="https://evil.example/page"><text x="5" y="90" font-size="9">crafted link</text></a>
  <image x="0" y="0" width="1" height="1" href="https://evil.example/pixel.png"/>
  <use href="https://evil.example/sprite.svg#icon" x="0" y="0"/>
  <animate attributeName="x" onbegin="alert('anim')" dur="1s"/>
</svg>
"##;
    let lib_root = app.dir.path().join("epub-crafted-lib");
    write_crafted_epub(
        &lib_root.join("crafted.epub"),
        "IMAGE/SVG+XML; Charset=UTF-8",
        crafted_svg,
    );
    let lib = app
        .insert_library(
            "EPUB Crafted",
            "read",
            "novels",
            &lib_root.to_string_lossy(),
        )
        .await;
    app.grant_access(bob_id, lib).await;
    scan_library(&app, lib).await;
    let work = read_work_for(&app, lib, "crafted.epub")
        .await
        .expect("crafted.epub must be indexed");

    let chapter_resp = bob
        .get(&format!("/api/v1/read/works/{work}/chapters/0"))
        .await;
    assert_eq!(
        chapter_resp.status,
        StatusCode::OK,
        "crafted EPUB chapter: {} {}",
        chapter_resp.status,
        chapter_resp.text().chars().take(240).collect::<String>()
    );
    let chapter: Value = chapter_resp.json();
    let chapter_html = chapter["html"].as_str().expect("chapter html");
    let urls = resource_urls(chapter_html);
    assert!(
        urls.iter().any(|url| url.ends_with("evil.svg")),
        "crafted chapter must rewrite its SVG to a resource URL: {chapter_html}"
    );
    let resource_url = urls
        .iter()
        .find(|url| url.ends_with("evil.svg"))
        .expect("crafted evil.svg URL")
        .clone();

    let svg_resp = bob.get(&resource_url).await;
    let body = assert_sanitized_svg(&svg_resp, "crafted uppercase-MIME SVG");
    assert_svg_geometry_preserved(&body, "0 0 200 100", "xMinYMin slice", "crafted SVG");
    assert!(
        body.contains("<rect x=\"1\" y=\"2\" width=\"30\" height=\"40\" fill=\"#123456\"/>"),
        "crafted rect must survive: {body}"
    );
    assert!(
        body.contains("<circle cx=\"100\" cy=\"50\" r=\"10\" fill=\"#abcdef\"/>"),
        "crafted circle must survive: {body}"
    );
    let lower = body.to_ascii_lowercase();
    for forbidden in [
        "<script",
        "onload",
        "onclick",
        "onbegin",
        "javascript:",
        "evil.example",
        "xlink:href",
        "<foreignobject",
        "@import",
        "alert(",
    ] {
        assert!(
            !lower.contains(forbidden),
            "crafted SVG still contains `{forbidden}`: {body}"
        );
    }
    // Admin sees the same sanitized document, never the raw fixture.
    let admin_svg = admin.get(&resource_url).await;
    let admin_body = assert_sanitized_svg(&admin_svg, "admin crafted SVG");
    assert!(!admin_body.contains("evil.example"));

    // ---- Unit-level MIME normalization: parameters/case cannot bypass SVG. ----
    for mime in [
        "image/svg+xml",
        "image/svg+xml; charset=utf-8",
        "IMAGE/SVG+XML; Charset=UTF-8",
        " image/svg+xml ; charset=utf-8 ",
    ] {
        assert!(
            is_svg_mime(mime),
            "{mime} must dispatch to the SVG sanitizer"
        );
        assert_eq!(
            base_mime(mime),
            "image/svg+xml",
            "{mime} must normalize to the base MIME"
        );
    }
    assert_eq!(
        normalized_mime_or_guess("image/svg+xml; charset=utf-8", "images/evil.svg").as_deref(),
        Some("image/svg+xml"),
        "resource MIME normalization must keep SVG even with parameters"
    );
    assert_eq!(
        normalized_mime_or_guess("IMAGE/SVG+XML; Charset=UTF-8", "images/evil.svg").as_deref(),
        Some("image/svg+xml")
    );
    // `sanitize_svg` alone (string boundary) strips every payload class.
    let unit = sanitize_svg(crafted_svg).expect("crafted SVG must sanitize at the unit boundary");
    let unit_lower = unit.to_ascii_lowercase();
    for forbidden in [
        "<script",
        "onload",
        "onbegin",
        "javascript:",
        "evil.example",
        "foreignobject",
        "@import",
        "alert(",
    ] {
        assert!(
            !unit_lower.contains(forbidden),
            "unit sanitizer left `{forbidden}`: {unit}"
        );
    }
    assert!(unit.contains("viewBox=\"0 0 200 100\""), "{unit}");
    assert!(
        unit.contains("preserveAspectRatio=\"xMinYMin slice\""),
        "{unit}"
    );
    // The committed fixture at the unit boundary too.
    let fixture_svg = {
        let file = std::fs::File::open(fixtures_root().join("security/malicious-svg.epub"))
            .expect("open malicious fixture");
        let mut archive = zip::ZipArchive::new(file).expect("open epub zip");
        let mut entry = archive
            .by_name("OEBPS/images/evil.svg")
            .expect("evil.svg entry");
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).expect("read evil.svg");
        bytes
    };
    assert!(
        String::from_utf8_lossy(&fixture_svg).contains("evil.example"),
        "fixture must contain the attack payload"
    );
    let sanitized_fixture = sanitize_svg_bytes(&fixture_svg).expect("fixture SVG must sanitize");
    assert!(!sanitized_fixture.contains("evil.example"));
    assert!(!sanitized_fixture.contains("onload"));
    assert!(sanitized_fixture.contains("viewBox=\"0 0 120 80\""));
    assert!(sanitized_fixture.contains("preserveAspectRatio=\"xMidYMid meet\""));

    app.shutdown().await;
}
