//! Security regression tests for the HTML and SVG sanitizers.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

use std::collections::HashSet;
use std::io::Read;
use std::path::PathBuf;

use super::*;

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join("tests/fixtures")
        .join(rel)
}

use std::path::Path;

fn read_zip_entry(path: &Path, entry: &str) -> Vec<u8> {
    let file = std::fs::File::open(path).expect("open zip fixture");
    let mut archive = zip::ZipArchive::new(file).expect("parse zip fixture");
    let mut zf = archive.by_name(entry).expect("zip entry present");
    let mut bytes = Vec::new();
    zf.read_to_end(&mut bytes).expect("read zip entry");
    bytes
}

#[test]
fn html_strips_script_handlers_and_javascript_urls() {
    let html = r#"<h1>Title</h1><p onclick="alert(1)">Safe text</p><script>alert(2)</script>
<a href="javascript:alert(3)">bad link</a> <a href="https://example.com/x">good link</a>
<iframe src="https://evil.example"></iframe><object data="x"></object><embed src="y">
<form action="/x"><input name="a"></form><style>body{display:none}</style>
<p style="color:red">styled</p>
<img src="https://evil.example/pixel.png" alt="ext"><img src="data:image/svg+xml,<svg onload=alert(1)>" alt="data">
<p><em>emphasis</em> <strong>strong</strong> <code>code</code></p>
<blockquote>quote</blockquote><table><tr><th>h</th><td>d</td></tr></table>"#;
    let out = sanitize_html_fragment(html, &HtmlContext::default());
    assert!(!out.contains("<script"), "script tag leaked: {out}");
    assert!(!out.contains("alert(2)"), "script body leaked: {out}");
    assert!(!out.contains("onclick"), "event handler leaked: {out}");
    assert!(!out.contains("javascript:"), "javascript URL leaked: {out}");
    assert!(!out.contains("<iframe"), "iframe leaked: {out}");
    assert!(!out.contains("<object"), "object leaked: {out}");
    assert!(!out.contains("<embed"), "embed leaked: {out}");
    assert!(!out.contains("<form"), "form leaked: {out}");
    assert!(!out.contains("<input"), "input leaked: {out}");
    assert!(!out.contains("display:none"), "style leaked: {out}");
    assert!(!out.contains("style="), "inline style leaked: {out}");
    assert!(!out.contains("evil.example"), "external ref leaked: {out}");
    assert!(!out.contains("data:image"), "data URL leaked: {out}");
    assert!(out.contains("<h1>Title</h1>"), "heading lost: {out}");
    assert!(out.contains("Safe text"), "text lost: {out}");
    assert!(out.contains("bad link"), "link text lost: {out}");
    assert!(out.contains("good link"), "good link lost: {out}");
    assert!(
        out.contains("rel=\"noopener noreferrer\""),
        "link rel missing: {out}"
    );
    assert!(out.contains("<em>emphasis</em>"), "em lost: {out}");
    assert!(
        out.contains("<strong>strong</strong>"),
        "strong lost: {out}"
    );
    assert!(
        out.contains("<blockquote>quote</blockquote>"),
        "blockquote lost: {out}"
    );
    assert!(out.contains("<table>"), "table lost: {out}");
    assert!(out.contains("<th>h</th>"), "th lost: {out}");
    assert!(out.contains("<td>d</td>"), "td lost: {out}");
    assert!(
        out.contains("href=\"https://example.com/x\""),
        "http link lost: {out}"
    );
    assert!(
        out.contains("<img alt=\"ext\">"),
        "external img should remain alt-only: {out}"
    );
}

#[test]
fn html_rewrites_known_epub_resources_and_strips_unknown() {
    let resources: HashSet<String> = ["images/scene.svg", "images/my pic.png"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let ctx = HtmlContext {
        rewrite: Some(ResourceRewrite {
            work_id: 7,
            chapter_dir: "text".to_owned(),
            resources,
        }),
    };
    let html = r#"<p><img src="../images/scene.svg" alt="scene"></p>
<p><img src="../images/my%20pic.png" alt="space"></p>
<p><img src="../images/missing.png" alt="missing"></p>
<p><img src="https://evil.example/x.png" alt="ext"></p>
<p><img src="/api/v1/read/works/7/resources/images/scene.svg" alt="already"></p>"#;
    let out = sanitize_html_fragment(html, &ctx);
    assert!(
        out.contains("src=\"/api/v1/read/works/7/resources/images/scene.svg\""),
        "resource not rewritten: {out}"
    );
    assert!(
        out.contains("src=\"/api/v1/read/works/7/resources/images/my%20pic.png\""),
        "encoded resource not rewritten: {out}"
    );
    assert!(
        !out.contains("missing.png"),
        "unknown resource not stripped: {out}"
    );
    assert!(
        !out.contains("evil.example"),
        "external image not stripped: {out}"
    );
    assert!(
        out.contains("<img alt=\"missing\">"),
        "alt kept for stripped src: {out}"
    );
    // Already-rewritten /api/... images are preserved.
    assert!(out.contains("alt=\"already\""), "api img lost: {out}");
    assert_eq!(
        out.matches("/api/v1/read/works/7/resources/images/scene.svg")
            .count(),
        2
    );
}

#[test]
fn html_document_extracts_body_and_drops_head() {
    let html = r#"<!DOCTYPE html><html><head><title>T</title><script>bad()</script></head>
<body><h1>Brief HTML Tale</h1><p onclick="x()">Body text</p><a href="javascript:alert('link')">Unsafe link</a></body></html>"#;
    let out = sanitize_html_document(html);
    assert!(out.contains("<h1>Brief HTML Tale</h1>"), "{out}");
    assert!(out.contains("Body text"), "{out}");
    assert!(out.contains("Unsafe link"), "{out}");
    assert!(!out.contains("onclick"), "{out}");
    assert!(!out.contains("javascript:"), "{out}");
    assert!(!out.contains("bad()"), "{out}");
    assert!(!out.contains("<title>"), "{out}");
}

#[test]
fn html_text_helpers_count_words_and_escape() {
    assert_eq!(count_words("<p>one two&nbsp;three</p><p>four</p>"), 4);
    assert_eq!(count_words("<p>café — naïve</p>"), 2);
    assert_eq!(html_to_text("<p>a &amp; b</p>").trim(), "a & b");
    assert_eq!(html_escape("<a & \"b\">"), "&lt;a &amp; &quot;b&quot;&gt;");
}

#[test]
fn svg_preserves_canonical_camelcase_attributes() {
    let svg = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 120 80" preserveAspectRatio="xMidYMid meet" width="120" height="80" onload="alert(1)">
  <defs>
    <linearGradient id="lg" xlink:href="#base" gradientUnits="userSpaceOnUse" gradientTransform="rotate(45)">
      <stop offset="0" stop-color="#f00"/>
    </linearGradient>
    <radialGradient id="rg" gradientUnits="objectBoundingBox">
      <stop offset="1" stop-color="#00f"/>
    </radialGradient>
    <clipPath id="cp" clipPathUnits="userSpaceOnUse"><rect x="0" y="0" width="10" height="10"/></clipPath>
    <pattern id="pat" patternUnits="userSpaceOnUse" patternTransform="scale(2)"><rect width="4" height="4"/></pattern>
    <filter id="blur"><feGaussianBlur stdDeviation="2.5" in="SourceGraphic"/></filter>
  </defs>
  <rect x="4" y="4" width="112" height="72" fill="url(#lg)" clip-path="url(#cp)" filter="url(#blur)"/>
  <circle cx="60" cy="38" r="16" fill="url(#rg)"/>
  <polygon points="0,0 10,0 5,8" fill="url(#pat)"/>
</svg>"##;
    let out = sanitize_svg(svg).expect("valid svg");
    for needle in [
        "viewBox=\"0 0 120 80\"",
        "preserveAspectRatio=\"xMidYMid meet\"",
        "<clipPath id=\"cp\" clipPathUnits=\"userSpaceOnUse\">",
        "</clipPath>",
        "<linearGradient id=\"lg\" href=\"#base\" gradientUnits=\"userSpaceOnUse\" gradientTransform=\"rotate(45)\">",
        "</linearGradient>",
        "<radialGradient id=\"rg\" gradientUnits=\"objectBoundingBox\">",
        "</radialGradient>",
        "<pattern id=\"pat\" patternUnits=\"userSpaceOnUse\" patternTransform=\"scale(2)\">",
        "stdDeviation=\"2.5\"",
        "fill=\"url(#lg)\"",
        "clip-path=\"url(#cp)\"",
        "filter=\"url(#blur)\"",
        "fill=\"url(#rg)\"",
        "fill=\"url(#pat)\"",
    ] {
        assert!(
            out.contains(needle),
            "missing {needle:?} in sanitized svg:\n{out}"
        );
    }
    assert!(!out.contains("onload"), "onload leaked: {out}");
    assert!(
        !out.contains("xlink:href"),
        "xlink:href should become internal href: {out}"
    );
    assert!(
        out.contains("xmlns=\"http://www.w3.org/2000/svg\""),
        "xmlns lost: {out}"
    );
    // Round-trips cleanly through the sanitizer (idempotent).
    let twice = sanitize_svg(&out).expect("sanitized svg re-parses");
    assert_eq!(twice, out);
}

#[test]
fn svg_strips_scripts_handlers_foreign_objects_and_external_refs() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 10 10" onload="alert('x')" onclick="alert('y')">
  <script type="text/javascript">alert(1)</script>
  <style>rect{fill:url(https://evil.example/x)}</style>
  <foreignObject width="10" height="10"><body xmlns="http://www.w3.org/1999/xhtml"><script>alert(2)</script><p>html</p></body></foreignObject>
  <a xlink:href="https://evil.example/landing" href="https://evil.example/landing"><text x="1" y="5">link</text></a>
  <image x="0" y="0" width="1" height="1" href="https://evil.example/pixel.png"/>
  <use href="https://evil.example/sprite.svg#icon" x="0" y="0"/>
  <use xlink:href="#local-shape" x="1" y="1"/>
  <rect x="1" y="1" width="8" height="8" fill="url(https://evil.example/grad)" stroke="url(#ok)" onclick="alert(3)"/>
  <animate attributeName="href" to="javascript:alert(4)"/>
  <set attributeName="onmouseover" to="alert(5)"/>
  <circle cx="5" cy="5" r="2" fill="#f00"/>
</svg>"##;
    let out = sanitize_svg(svg).expect("valid svg");
    for forbidden in [
        "<script",
        "alert(",
        "onload",
        "onclick",
        "onmouseover",
        "evil.example",
        "javascript:",
        "foreignObject",
        "<style",
        "<animate",
        "<set",
        "url(https",
    ] {
        assert!(
            !out.contains(forbidden),
            "forbidden {forbidden:?} leaked:\n{out}"
        );
    }
    assert!(
        out.contains("href=\"#local-shape\""),
        "internal href lost: {out}"
    );
    assert!(
        out.contains("stroke=\"url(#ok)\""),
        "local url() lost: {out}"
    );
    assert!(
        out.contains("<circle cx=\"5\" cy=\"5\" r=\"2\" fill=\"#f00\"/>"),
        "shape lost: {out}"
    );
    assert!(out.contains(">link</text>"), "link text lost: {out}");
    assert!(
        !out.contains("fill=\"url(https"),
        "external paint url kept: {out}"
    );
}

#[test]
fn svg_fails_closed_on_malformed_or_foreign_root() {
    assert!(matches!(
        sanitize_svg("<svg><rect></svg>"),
        Err(SvgError::Malformed(_))
    ));
    assert!(matches!(
        sanitize_svg("<html><body>x</body></html>"),
        Err(SvgError::Malformed(_))
    ));
    assert!(matches!(
        sanitize_svg("not xml at all"),
        Err(SvgError::Malformed(_))
    ));
    assert!(sanitize_svg("<svg xmlns=\"http://www.w3.org/2000/svg\"/>").is_ok());
}

#[test]
fn mime_normalization_cannot_bypass_svg_sanitization() {
    for mime in [
        "image/svg+xml",
        "image/svg+xml; charset=utf-8",
        "IMAGE/SVG+XML; Charset=UTF-8",
        " image/svg+xml ; charset=utf-8 ",
    ] {
        assert!(is_svg_mime(mime), "{mime} must route to the SVG sanitizer");
    }
    assert!(!is_svg_mime("image/png"));
    assert!(!is_svg_mime("text/html"));
    assert!(is_html_mime("application/xhtml+xml; charset=utf-8"));
    assert!(is_html_mime("text/html"));
    assert!(is_raster_mime("image/jpeg; charset=binary"));
    assert!(!is_raster_mime("image/svg+xml"));
    assert_eq!(
        sniff_raster_mime(b"\x89PNG\r\n\x1a\n0000"),
        Some("image/png")
    );
    assert_eq!(
        sniff_raster_mime(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
        None
    );
    assert_eq!(
        sniff_raster_mime(b"<html><script>alert(1)</script></html>"),
        None
    );
}

#[test]
fn malicious_svg_fixture_is_sanitized() {
    let epub = fixture("security/malicious-svg.epub");
    let svg_bytes = read_zip_entry(&epub, "OEBPS/images/evil.svg");
    let raw = String::from_utf8_lossy(&svg_bytes);
    assert!(raw.contains("onload"), "fixture must contain the payload");
    assert!(
        raw.contains("evil.example"),
        "fixture must contain external refs"
    );
    let sanitized = sanitize_svg_bytes(&svg_bytes).expect("fixture svg must sanitize");
    assert!(!sanitized.contains("<script"), "{sanitized}");
    assert!(!sanitized.contains("onload"), "{sanitized}");
    assert!(!sanitized.contains("onclick"), "{sanitized}");
    assert!(!sanitized.contains("evil.example"), "{sanitized}");
    assert!(!sanitized.contains("javascript:"), "{sanitized}");
    assert!(!sanitized.contains("xlink:href"), "{sanitized}");
    assert!(sanitized.contains("viewBox=\"0 0 120 80\""), "{sanitized}");
    assert!(
        sanitized.contains("preserveAspectRatio=\"xMidYMid meet\""),
        "{sanitized}"
    );
    assert!(
        sanitized.contains(
            "<rect x=\"4\" y=\"4\" width=\"112\" height=\"72\" rx=\"8\" fill=\"#0f766e\"/>"
        ),
        "{sanitized}"
    );
    assert!(
        sanitized.contains("<circle cx=\"60\" cy=\"38\" r=\"16\" fill=\"#f97316\"/>"),
        "{sanitized}"
    );

    // Chapter 1 embeds the SVG through a relative <img src>; the rewrite maps
    // it to the same-origin resource endpoint and the payload is not executed
    // even though the manifest MIME carries `; charset=utf-8`.
    let chapter =
        String::from_utf8_lossy(&read_zip_entry(&epub, "OEBPS/text/chapter1.xhtml")).into_owned();
    let body = extract_html_body(&chapter);
    let ctx = HtmlContext {
        rewrite: Some(ResourceRewrite {
            work_id: 42,
            chapter_dir: "text".to_owned(),
            resources: ["images/evil.svg"].into_iter().map(str::to_owned).collect(),
        }),
    };
    let out = sanitize_html_fragment(body, &ctx);
    assert!(
        out.contains("src=\"/api/v1/read/works/42/resources/images/evil.svg\""),
        "chapter image not rewritten: {out}"
    );
    assert!(!out.contains("<script"), "{out}");
    assert!(!out.contains("onload"), "{out}");
    assert!(!out.contains("evil.example"), "{out}");
}
