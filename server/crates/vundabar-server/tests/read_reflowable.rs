//! Integration tests for the Read reflowable surface: EPUB/FB2/HTML/TXT/
//! DOCX/RTF chapter content, EPUB resources + SVG sanitization, malicious SVG
//! MIME-parameter regression, AO3-cached chapters and the translation toggle.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod read_test_support;

use axum::http::StatusCode;
use common::TestApp;
use read_test_support::*;
use serde_json::Value;

// ---------------------------------------------------------------------------
// Reflowable: manifest, chapters, resources
// ---------------------------------------------------------------------------

#[tokio::test]
async fn reflowable_chapters_resources_and_sanitization() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let manga_lib = app
        .insert_library("Manga", "read", "manga", &fixture_str("read-library/manga"))
        .await;
    let novels_lib = app
        .insert_library(
            "Novels",
            "read",
            "novels",
            &fixture_str("read-library/novels"),
        )
        .await;
    scan_library(&app, manga_lib).await;
    scan_library(&app, novels_lib).await;

    let epub = work_id(&app, novels_lib, "Test Novel").await;
    let html_work = work_id(&app, novels_lib, "Brief HTML Tale").await;
    let fb2 = work_id(&app, novels_lib, "Annotated Tale").await;
    let txt = work_id(&app, novels_lib, "Standalone Story").await;
    let docx = work_id(&app, novels_lib, "Sample Document").await;
    let rtf = work_id(&app, novels_lib, "Legacy Note").await;
    let solo = work_id(&app, manga_lib, "Solo Comic").await;

    // --- EPUB manifest: pages empty, chapters listed ---
    let manifest: Value = admin
        .get(&format!("/api/v1/read/works/{epub}/pages"))
        .await
        .json();
    assert_eq!(manifest["reader_kind"], "reflowable");
    assert_eq!(manifest["format"], "epub");
    assert_eq!(manifest["page_count"], 0);
    assert_eq!(manifest["pages"].as_array().unwrap().len(), 0);
    let chapters = manifest["chapters"].as_array().unwrap();
    assert_eq!(chapters.len(), 3);
    assert_eq!(chapters[0]["index"], 0);
    assert_eq!(chapters[0]["title"], "Chapter 1: The Beginning");
    assert_eq!(chapters[1]["title"], "Chapter 2: The Middle");
    assert_eq!(chapters[2]["title"], "Chapter 3: The End");
    assert_eq!(chapters[0]["has_translation"], false);

    // --- Chapter HTML: sanitized, resources rewritten, UTF-8 preserved ---
    let ch1 = admin
        .get(&format!("/api/v1/read/works/{epub}/chapters/0"))
        .await;
    assert_eq!(ch1.status, StatusCode::OK, "{}", ch1.text());
    let ch1: Value = ch1.json();
    assert_eq!(ch1["work_id"], epub);
    assert_eq!(ch1["index"], 0);
    assert_eq!(ch1["title"], "Chapter 1: The Beginning");
    assert_eq!(ch1["translated"], false);
    assert_eq!(ch1["translated_lang"], Value::Null);
    assert_eq!(ch1["original_html"], Value::Null);
    assert_eq!(ch1["total_chapters"], 3);
    assert_eq!(
        ch1["resources_base"],
        format!("/api/v1/read/works/{epub}/resources/")
    );
    assert!(ch1["word_count"].as_i64().unwrap() > 30);
    let ch1_html = ch1["html"].as_str().unwrap();
    assert!(
        ch1_html.contains("<p>The town of Marrow Bay woke slowly"),
        "{ch1_html}"
    );
    assert!(
        ch1_html.contains("<h1>Chapter 1: The Beginning</h1>"),
        "{ch1_html}"
    );
    assert!(!ch1_html.contains("<script"), "{ch1_html}");

    let ch2: Value = admin
        .get(&format!("/api/v1/read/works/{epub}/chapters/1"))
        .await
        .json();
    let ch2_html = ch2["html"].as_str().unwrap();
    assert!(
        ch2_html.contains(&format!(
            "<img src=\"/api/v1/read/works/{epub}/resources/images/scene.svg\""
        )),
        "image src must be rewritten: {ch2_html}"
    );
    assert!(ch2_html.contains("café"), "UTF-8 preserved: {ch2_html}");
    assert!(
        ch2_html.contains("<figure>"),
        "figure preserved: {ch2_html}"
    );
    assert!(ch2_html.contains("—"), "em dash preserved: {ch2_html}");
    assert!(
        !ch2_html.contains("../images"),
        "relative URL leaked: {ch2_html}"
    );

    // Unknown chapter and fixed-page chapter → 404; page image on reflowable → 422.
    assert_eq!(
        admin
            .get(&format!("/api/v1/read/works/{epub}/chapters/9"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        admin
            .get(&format!("/api/v1/read/works/{epub}/chapters/-1"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let reflowable_page = admin
        .get(&format!("/api/v1/read/works/{epub}/pages/0"))
        .await;
    assert_eq!(reflowable_page.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        reflowable_page.error_code().as_deref(),
        Some("unsupported_media")
    );

    // --- Resources: CSS, SVG, cover image; basename fallback; ETag/304 ---
    let css = admin
        .get(&format!(
            "/api/v1/read/works/{epub}/resources/styles/book.css"
        ))
        .await;
    assert_eq!(css.status, StatusCode::OK, "{}", css.text());
    assert_eq!(
        css.header("content-type").as_deref(),
        Some("text/css; charset=utf-8")
    );
    assert!(css.text().contains("font-family: Georgia"));
    assert_eq!(
        css.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert!(css.header("cache-control").is_some());

    let svg = admin
        .get(&format!(
            "/api/v1/read/works/{epub}/resources/images/scene.svg"
        ))
        .await;
    assert_eq!(svg.status, StatusCode::OK, "{}", svg.text());
    assert_eq!(
        svg.header("content-type").as_deref(),
        Some("image/svg+xml; charset=utf-8")
    );
    let svg_text = svg.text();
    assert!(svg_text.contains("viewBox=\"0 0 120 80\""), "{svg_text}");
    assert!(svg_text.contains("<rect"), "{svg_text}");
    assert!(svg_text.contains("<circle"), "{svg_text}");
    assert!(
        svg_text.contains("A pale sun above dark hills"),
        "{svg_text}"
    );
    assert!(!svg_text.contains("<script"), "{svg_text}");
    assert!(!svg_text.contains("onload"), "{svg_text}");

    // Embedded cover bytes equal the sibling fixture cover (byte-identical).
    let cover = admin
        .get(&format!(
            "/api/v1/read/works/{epub}/resources/images/cover.jpg"
        ))
        .await;
    assert_eq!(cover.status, StatusCode::OK);
    assert_eq!(cover.header("content-type").as_deref(), Some("image/jpeg"));
    let sibling_cover =
        std::fs::read(fixtures("read-library/novels/Test Novel/cover.jpg")).unwrap();
    assert_eq!(cover.body.as_ref(), sibling_cover.as_slice());

    // Basename fallback resolves `book.css` → `styles/book.css`.
    let by_basename = admin
        .get(&format!("/api/v1/read/works/{epub}/resources/book.css"))
        .await;
    assert_eq!(by_basename.status, StatusCode::OK);
    assert_eq!(
        by_basename.header("content-type").as_deref(),
        Some("text/css; charset=utf-8")
    );

    // ETag / 304 for resources.
    let etag = css.header("etag").unwrap();
    let cached = get_with_headers(
        &app,
        &format!("/api/v1/read/works/{epub}/resources/styles/book.css"),
        &admin.cookies,
        &[("if-none-match", &etag)],
    )
    .await;
    assert_eq!(cached.status, StatusCode::NOT_MODIFIED);
    assert!(cached.body.is_empty());

    // Missing resource and traversal → 404.
    assert_eq!(
        admin
            .get(&format!(
                "/api/v1/read/works/{epub}/resources/images/missing.png"
            ))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        admin
            .get(&format!(
                "/api/v1/read/works/{epub}/resources/..%2F..%2Fetc%2Fpasswd"
            ))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    // --- Other reflowable formats through the chapter endpoint ---
    let html_ch: Value = admin
        .get(&format!("/api/v1/read/works/{html_work}/chapters/0"))
        .await
        .json();
    let html_html = html_ch["html"].as_str().unwrap();
    assert!(
        html_html.contains("<h1>Brief HTML Tale</h1>"),
        "{html_html}"
    );
    assert!(html_html.contains("Unsafe link"), "{html_html}");
    assert!(!html_html.contains("<script"), "{html_html}");
    assert!(!html_html.contains("onclick"), "{html_html}");
    assert!(!html_html.contains("javascript:alert"), "{html_html}");
    assert!(
        html_html.contains("<a rel=\"noopener noreferrer\">Unsafe link</a>"),
        "{html_html}"
    );
    assert_eq!(html_ch["resources_base"], Value::Null);

    let fb2_ch: Value = admin
        .get(&format!("/api/v1/read/works/{fb2}/chapters/1"))
        .await
        .json();
    assert_eq!(fb2_ch["title"], "Chapter 2");
    assert!(fb2_ch["html"].as_str().unwrap().contains("café"));

    let txt_ch: Value = admin
        .get(&format!("/api/v1/read/works/{txt}/chapters/0"))
        .await
        .json();
    assert_eq!(txt_ch["title"], "The Standalone Story");
    assert_eq!(txt_ch["html"].as_str().unwrap().matches("<p>").count(), 3);

    let docx_ch: Value = admin
        .get(&format!("/api/v1/read/works/{docx}/chapters/0"))
        .await
        .json();
    assert!(
        docx_ch["html"]
            .as_str()
            .unwrap()
            .contains("<h1>Sample Document</h1>")
    );

    let rtf_ch: Value = admin
        .get(&format!("/api/v1/read/works/{rtf}/chapters/0"))
        .await
        .json();
    assert!(
        rtf_ch["html"]
            .as_str()
            .unwrap()
            .contains("<h1>Legacy Note</h1>")
    );
    assert_eq!(rtf_ch["html"].as_str().unwrap().matches("<p>").count(), 3);

    // Manifest for FB2 lists chapters from read_chapters.
    let fb2_manifest: Value = admin
        .get(&format!("/api/v1/read/works/{fb2}/pages"))
        .await
        .json();
    assert_eq!(fb2_manifest["chapters"].as_array().unwrap().len(), 2);
    assert_eq!(fb2_manifest["chapters"][0]["title"], "Chapter 1");

    // A fixed-page work's chapter endpoint is 404.
    assert_eq!(
        admin
            .get(&format!("/api/v1/read/works/{solo}/chapters/0"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    app.shutdown().await;
}

// ---------------------------------------------------------------------------
// Malicious SVG EPUB (MIME parameters must not bypass sanitization)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn malicious_svg_epub_is_sanitized_when_served() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let lib_root = app.dir.path().join("security-lib");
    std::fs::create_dir_all(&lib_root).unwrap();
    std::fs::copy(
        fixtures("security/malicious-svg.epub"),
        lib_root.join("malicious-svg.epub"),
    )
    .unwrap();
    let lib = app
        .insert_library("Security", "read", "novels", &lib_root.to_string_lossy())
        .await;
    scan_library(&app, lib).await;
    let work = work_id(&app, lib, "Malicious SVG Fixture").await;

    // Chapter rewrites the embedded SVG image to the same-origin resource URL.
    let chapter: Value = admin
        .get(&format!("/api/v1/read/works/{work}/chapters/0"))
        .await
        .json();
    let html = chapter["html"].as_str().unwrap();
    assert!(
        html.contains(&format!(
            "src=\"/api/v1/read/works/{work}/resources/images/evil.svg\""
        )),
        "chapter img not rewritten: {html}"
    );
    assert!(!html.contains("evil.example"), "{html}");
    assert!(!html.contains("<script"), "{html}");

    // The manifest declared `image/svg+xml; charset=utf-8`; the resource route
    // normalizes MIME via base_mime and sanitizes regardless of parameters.
    let response = admin
        .get(&format!(
            "/api/v1/read/works/{work}/resources/images/evil.svg"
        ))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("image/svg+xml; charset=utf-8")
    );
    let svg = response.text();
    for forbidden in [
        "<script",
        "onload",
        "onclick",
        "evil.example",
        "javascript:",
        "xlink:href",
        "foreignObject",
    ] {
        assert!(
            !svg.contains(forbidden),
            "forbidden {forbidden:?} leaked:\n{svg}"
        );
    }
    assert!(
        svg.contains("viewBox=\"0 0 120 80\""),
        "viewBox lost:\n{svg}"
    );
    assert!(
        svg.contains("preserveAspectRatio=\"xMidYMid meet\""),
        "preserveAspectRatio lost:\n{svg}"
    );
    assert!(svg.contains("<rect x=\"4\" y=\"4\""), "rect lost:\n{svg}");
    assert!(
        svg.contains("<circle cx=\"60\" cy=\"38\""),
        "circle lost:\n{svg}"
    );
    assert!(
        svg.contains("xmlns=\"http://www.w3.org/2000/svg\""),
        "{svg}"
    );

    // Raw fixture payload really does contain the attack strings (guard against
    // a vacuous test if the fixture changes).
    let raw = zip_entry(
        &fixtures("security/malicious-svg.epub"),
        "OEBPS/images/evil.svg",
    );
    let raw_text = String::from_utf8_lossy(&raw);
    assert!(raw_text.contains("<script") && raw_text.contains("evil.example"));
    app.shutdown().await;
}

// ---------------------------------------------------------------------------
// AO3-cached works + translation toggle (`?lang=xx` / `?original=1`)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ao3_visibility_and_translation_toggle() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let manga_lib = app
        .insert_library("Manga", "read", "manga", &fixture_str("read-library/manga"))
        .await;
    let novels_lib = app
        .insert_library(
            "Novels",
            "read",
            "novels",
            &fixture_str("read-library/novels"),
        )
        .await;
    scan_library(&app, manga_lib).await;
    scan_library(&app, novels_lib).await;
    let epub = work_id(&app, novels_lib, "Test Novel").await;

    // --- Translation toggle ---
    let now = vundabar_server::db::now_ms();
    sqlx::query(
        "INSERT INTO translation_cache (work_id, chapter_idx, target_language, provider, content_hash, content_html, created_at, updated_at)
         VALUES (?1, 1, 'pt-BR', 'openai', 'hash', ?2, ?3, ?3)",
    )
    .bind(epub)
    .bind("<p>Tradução do capítulo dois.</p>")
    .bind(now)
    .execute(app.state.db.library())
    .await
    .unwrap();

    // Manifest reports has_translation for chapter 1 only.
    let manifest: Value = admin
        .get(&format!("/api/v1/read/works/{epub}/pages"))
        .await
        .json();
    assert_eq!(manifest["chapters"][0]["has_translation"], false);
    assert_eq!(manifest["chapters"][1]["has_translation"], true);

    // Translation hit: translated HTML + flag; original_html omitted unless asked.
    let translated: Value = admin
        .get(&format!("/api/v1/read/works/{epub}/chapters/1?lang=pt-BR"))
        .await
        .json();
    assert_eq!(translated["translated"], true);
    // Cached translations are returned with their normalized lowercase BCP-47 tag.
    assert_eq!(translated["translated_lang"], "pt-br");
    assert_eq!(translated["html"], "<p>Tradução do capítulo dois.</p>");
    assert_eq!(translated["original_html"], Value::Null);
    assert_eq!(translated["title"], "Chapter 2: The Middle");
    assert_eq!(translated["word_count"], 4);

    // Translation hit + ?original=1 → original_html included alongside.
    let with_original: Value = admin
        .get(&format!(
            "/api/v1/read/works/{epub}/chapters/1?lang=pt-BR&original=1"
        ))
        .await
        .json();
    assert_eq!(with_original["translated"], true);
    assert_eq!(with_original["html"], "<p>Tradução do capítulo dois.</p>");
    assert!(
        with_original["original_html"]
            .as_str()
            .unwrap()
            .contains("compass did not point north"),
        "original_html: {:?}",
        with_original["original_html"]
    );

    // ?original=1 alone (no lang) → original content, not translated.
    let original_only: Value = admin
        .get(&format!("/api/v1/read/works/{epub}/chapters/1?original=1"))
        .await
        .json();
    assert_eq!(original_only["translated"], false);
    assert_eq!(original_only["original_html"], Value::Null);
    assert!(
        original_only["html"]
            .as_str()
            .unwrap()
            .contains("compass did not point north")
    );

    // Missing translation language → falls back to original, translated:false.
    let fallback: Value = admin
        .get(&format!("/api/v1/read/works/{epub}/chapters/1?lang=fr"))
        .await
        .json();
    assert_eq!(fallback["translated"], false);
    assert_eq!(fallback["translated_lang"], Value::Null);
    assert_eq!(fallback["original_html"], Value::Null);
    assert!(
        fallback["html"]
            .as_str()
            .unwrap()
            .contains("compass did not point north")
    );

    // --- AO3-cached work (library_id NULL): readable by any authenticated
    // reader with read:read; chapters derived from chapter_cache even when
    // read_chapters has not been populated yet.
    let ao3_html = "<p>An imported AO3 chapter.</p>";
    let ao3_id: i64 = sqlx::query(
        "INSERT INTO read_works (library_id, kind, format, title, sort_title, chapter_count, word_count, source, external_id, added_at, updated_at)
         VALUES (NULL, 'ao3', 'ao3', 'AO3 Tale', 'ao3 tale', 1, 5, 'ao3', '12345', ?1, ?1)",
    )
    .bind(now)
    .execute(app.state.db.library())
    .await
    .unwrap()
    .last_insert_rowid();
    sqlx::query(
        "INSERT INTO chapter_cache (work_id, chapter_idx, title, content_html, content_hash, word_count, created_at, updated_at)
         VALUES (?1, 0, 'Chapter 1', ?2, 'hash', 5, ?3, ?3)",
    )
    .bind(ao3_id)
    .bind(ao3_html)
    .bind(now)
    .execute(app.state.db.media())
    .await
    .unwrap();
    let _carol_id = app.insert_account("carol", "memberpass2", "member").await;
    let carol = app.login("carol", "memberpass2").await;
    let ao3_manifest: Value = carol
        .get(&format!("/api/v1/read/works/{ao3_id}/pages"))
        .await
        .json();
    assert_eq!(ao3_manifest["reader_kind"], "reflowable");
    assert_eq!(ao3_manifest["chapters"].as_array().unwrap().len(), 1);
    assert_eq!(ao3_manifest["chapters"][0]["title"], "Chapter 1");
    let ao3_chapter: Value = carol
        .get(&format!("/api/v1/read/works/{ao3_id}/chapters/0"))
        .await
        .json();
    assert_eq!(ao3_chapter["html"], ao3_html);
    assert_eq!(ao3_chapter["resources_base"], Value::Null);
    assert_eq!(ao3_chapter["total_chapters"], 1);
    assert_eq!(
        carol
            .get(&format!("/api/v1/read/works/{ao3_id}/pages/0"))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        carol
            .get(&format!("/api/v1/read/artwork/{ao3_id}/cover"))
            .await
            .status,
        StatusCode::NOT_FOUND,
        "AO3 works without artwork are 404, not 403"
    );
    app.shutdown().await;
}
