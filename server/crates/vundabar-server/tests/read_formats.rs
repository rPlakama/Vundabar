//! Integration tests for the Read fixed-page/artwork/ACL surface:
//! CBZ/PDF/CBR/CB7/DjVu page manifests + page bytes, artwork (work/series
//! resolution, ETag/304) and ACL enforcement on pages/chapters/resources/
//! artwork.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod read_test_support;

use axum::http::StatusCode;
use common::TestApp;
use read_test_support::*;
use serde_json::Value;

// ---------------------------------------------------------------------------
// Fixed-page: CBZ manifest + page bytes
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cbz_pages_manifest_and_page_bytes() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let lib = app
        .insert_library("Manga", "read", "manga", &fixture_str("read-library/manga"))
        .await;
    scan_library(&app, lib).await;
    let solo = work_id(&app, lib, "Solo Comic").await;
    let ch1 = work_id(&app, lib, "Vol. 1 Ch. 1").await;

    // Manifest.
    let response = admin.get(&format!("/api/v1/read/works/{solo}/pages")).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let manifest: Value = response.json();
    assert_eq!(manifest["work_id"], solo);
    assert_eq!(manifest["reader_kind"], "fixed_page");
    assert_eq!(manifest["format"], "cbz");
    assert_eq!(manifest["page_count"], 3);
    let pages = manifest["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 3);
    for (index, page) in pages.iter().enumerate() {
        assert_eq!(page["index"], index as i64);
        assert_eq!(
            page["url"],
            format!("/api/v1/read/works/{solo}/pages/{index}")
        );
    }
    assert_eq!(manifest["chapters"].as_array().unwrap().len(), 0);

    // Page images: 001.png, 002.jpg, 003.png — sniffed content types.
    let cbz = fixtures("read-library/manga/Solo Comic.cbz");
    let expected_p0 = zip_entry(&cbz, "001.png");
    let expected_p1 = zip_entry(&cbz, "002.jpg");
    let expected_p2 = zip_entry(&cbz, "003.png");
    let p0 = admin
        .get(&format!("/api/v1/read/works/{solo}/pages/0"))
        .await;
    assert_eq!(p0.status, StatusCode::OK, "{}", p0.text());
    assert_eq!(p0.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(p0.body.as_ref(), expected_p0.as_slice());
    assert!(
        p0.header("cache-control")
            .is_some_and(|value| value.contains("immutable")),
        "cache-control: {:?}",
        p0.header("cache-control")
    );
    assert!(p0.header("etag").is_some());
    assert_eq!(
        p0.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    let etag = p0.header("etag").unwrap();
    assert_eq!(png_dimensions(&p0.body), (400, 600));

    let p1 = admin
        .get(&format!("/api/v1/read/works/{solo}/pages/1"))
        .await;
    assert_eq!(p1.status, StatusCode::OK);
    assert_eq!(p1.header("content-type").as_deref(), Some("image/jpeg"));
    assert_eq!(p1.body.as_ref(), expected_p1.as_slice());
    let p2 = admin
        .get(&format!("/api/v1/read/works/{solo}/pages/2"))
        .await;
    assert_eq!(p2.status, StatusCode::OK);
    assert_eq!(p2.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(p2.body.as_ref(), expected_p2.as_slice());

    // ETag / If-None-Match → 304.
    let not_modified = get_with_headers(
        &app,
        &format!("/api/v1/read/works/{solo}/pages/0"),
        &admin.cookies,
        &[("if-none-match", &etag)],
    )
    .await;
    assert_eq!(not_modified.status, StatusCode::NOT_MODIFIED);
    assert!(not_modified.body.is_empty());
    assert_eq!(not_modified.header("etag").as_deref(), Some(etag.as_str()));

    // Out-of-range and negative indexes → 404 typed envelope.
    for bad in ["3", "99", "-1"] {
        let response = admin
            .get(&format!("/api/v1/read/works/{solo}/pages/{bad}"))
            .await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "index {bad}");
        assert_eq!(response.error_code().as_deref(), Some("not_found"));
    }

    // Reflowable-free: chapters endpoint on a fixed-page work → 404.
    let fixed_chapter = admin
        .get(&format!("/api/v1/read/works/{ch1}/chapters/0"))
        .await;
    assert_eq!(fixed_chapter.status, StatusCode::NOT_FOUND);

    // Unknown work → 404.
    let missing = admin.get("/api/v1/read/works/99999/pages").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    app.shutdown().await;
}

// ---------------------------------------------------------------------------
// Fixed-page: PDF render + cache
// ---------------------------------------------------------------------------

#[tokio::test]
async fn pdf_manifest_renders_png_pages_and_caches_them() {
    if !tool_available("mutool", &["-v"]) {
        eprintln!("skipping PDF render test: mutool not on PATH");
        return;
    }
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let lib = app
        .insert_library(
            "Novels",
            "read",
            "novels",
            &fixture_str("read-library/novels"),
        )
        .await;
    scan_library(&app, lib).await;
    let pdf = work_id(&app, lib, "Mini Book").await;

    let manifest: Value = admin
        .get(&format!("/api/v1/read/works/{pdf}/pages"))
        .await
        .json();
    assert_eq!(manifest["reader_kind"], "fixed_page");
    assert_eq!(manifest["format"], "pdf");
    assert_eq!(manifest["page_count"], 2);
    assert_eq!(manifest["pages"].as_array().unwrap().len(), 2);
    assert_eq!(
        manifest["pages"][1]["url"],
        format!("/api/v1/read/works/{pdf}/pages/1")
    );

    let page0 = admin
        .get(&format!("/api/v1/read/works/{pdf}/pages/0"))
        .await;
    assert_eq!(page0.status, StatusCode::OK, "{}", page0.text());
    assert_eq!(page0.header("content-type").as_deref(), Some("image/png"));
    // Mini Book.pdf media box is 320x480; mutool renders at 72 dpi by default.
    assert_eq!(png_dimensions(&page0.body), (320, 480));
    assert_eq!(
        page0.header("cache-control").as_deref(),
        Some("public, max-age=86400, immutable")
    );

    let page1 = admin
        .get(&format!("/api/v1/read/works/{pdf}/pages/1"))
        .await;
    assert_eq!(page1.status, StatusCode::OK, "{}", page1.text());
    assert_eq!(page1.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(png_dimensions(&page1.body), (320, 480));
    assert_ne!(
        page0.body, page1.body,
        "distinct pages render distinct images"
    );

    // Rendered pages were cached under cache_dir/pages/<work_id>/ and recorded
    // in media.db:page_cache.
    let cache_root = app
        .state
        .config
        .cache_dir
        .join("pages")
        .join(pdf.to_string());
    assert!(cache_root.join("0.png").is_file(), "cached page 0 missing");
    assert!(cache_root.join("1.png").is_file(), "cached page 1 missing");
    let cached: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM page_cache WHERE work_id = ?1")
        .bind(pdf)
        .fetch_one(app.state.db.media())
        .await
        .unwrap();
    assert_eq!(cached, 2);

    // Second request is served from the page cache (same bytes/etag); out of
    // range → 404.
    let again = admin
        .get(&format!("/api/v1/read/works/{pdf}/pages/0"))
        .await;
    assert_eq!(again.body, page0.body);
    assert_eq!(again.header("etag"), page0.header("etag"));
    let out_of_range = admin
        .get(&format!("/api/v1/read/works/{pdf}/pages/2"))
        .await;
    assert_eq!(out_of_range.status, StatusCode::NOT_FOUND);
    app.shutdown().await;
}

// ---------------------------------------------------------------------------
// Artwork endpoint
// ---------------------------------------------------------------------------

#[tokio::test]
async fn artwork_endpoint_serves_covers_with_etag_and_disambiguates_series() {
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

    let vol1 = work_id(&app, manga_lib, "Vol. 1 Ch. 1").await;
    let solo = work_id(&app, manga_lib, "Solo Comic").await;
    let tiny = work_id(&app, novels_lib, "Mini Book").await;
    let txt = work_id(&app, novels_lib, "Standalone Story").await;
    let epub = work_id(&app, novels_lib, "Test Novel").await;
    let manga_series = series_id(&app, manga_lib, "Test Manga").await;
    let novel_series = series_id(&app, novels_lib, "Test Novel").await;

    let manga_cover = std::fs::read(fixtures("read-library/manga/Test Manga/cover.jpg")).unwrap();
    let novel_cover = std::fs::read(fixtures("read-library/novels/Test Novel/cover.jpg")).unwrap();
    let solo_p0 = zip_entry(&fixtures("read-library/manga/Solo Comic.cbz"), "001.png");

    // Work cover with sibling cover.jpg (JPEG).
    let response = admin
        .get(&format!("/api/v1/read/artwork/{vol1}/cover"))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("image/jpeg")
    );
    assert_eq!(response.body.as_ref(), manga_cover.as_slice());
    assert_eq!(
        response.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    let etag = response.header("etag").unwrap();
    assert_eq!(
        response.header("cache-control").as_deref(),
        Some("private, no-cache")
    );
    let versioned = admin
        .get(&format!("/api/v1/read/artwork/{vol1}/cover?v=abc123def456"))
        .await;
    assert_eq!(versioned.status, StatusCode::OK);
    assert_eq!(
        versioned.header("cache-control").as_deref(),
        Some("private, max-age=86400, immutable")
    );
    // ETag / 304.
    let cached = get_with_headers(
        &app,
        &format!("/api/v1/read/artwork/{vol1}/cover"),
        &admin.cookies,
        &[("if-none-match", &etag)],
    )
    .await;
    assert_eq!(cached.status, StatusCode::NOT_MODIFIED);
    assert!(cached.body.is_empty());

    // Solo Comic has no sibling cover → first page fallback (PNG).
    let response = admin
        .get(&format!("/api/v1/read/artwork/{solo}/cover"))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("image/png")
    );
    assert_eq!(response.body.as_ref(), solo_p0.as_slice());
    assert_eq!(png_dimensions(&response.body), (400, 600));

    // PDF cover → rendered page 0 PNG.
    let response = admin
        .get(&format!("/api/v1/read/artwork/{tiny}/cover"))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("image/png")
    );
    assert_eq!(png_dimensions(&response.body), (320, 480));

    // EPUB embedded cover matches the fixture cover bytes.
    let response = admin
        .get(&format!("/api/v1/read/artwork/work/{epub}/cover"))
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("image/jpeg")
    );
    assert_eq!(response.body.as_ref(), novel_cover.as_slice());

    // Explicit series artwork returns the series directory cover.
    let series_cover = admin
        .get(&format!("/api/v1/read/artwork/series/{manga_series}/cover"))
        .await;
    assert_eq!(
        series_cover.status,
        StatusCode::OK,
        "{}",
        series_cover.text()
    );
    assert_eq!(
        series_cover.header("content-type").as_deref(),
        Some("image/jpeg")
    );
    assert_eq!(series_cover.body.as_ref(), manga_cover.as_slice());
    let novel_series_cover = admin
        .get(&format!("/api/v1/read/artwork/series/{novel_series}/cover"))
        .await;
    assert_eq!(novel_series_cover.status, StatusCode::OK);
    assert_eq!(novel_series_cover.body.as_ref(), novel_cover.as_slice());

    // Ambiguous `{id}` form resolves work first: work id 1 is Solo Comic while
    // series id 1 is Test Manga; work id 2 is "Vol. 1 Ch. 1" while series id 2
    // is Test Novel. The explicit series URLs above disambiguate covers.
    let ambiguous_one = admin.get("/api/v1/read/artwork/1/cover").await;
    assert_eq!(
        ambiguous_one.status,
        StatusCode::OK,
        "{}",
        ambiguous_one.text()
    );
    assert_eq!(
        ambiguous_one.body.as_ref(),
        solo_p0.as_slice(),
        "work id 1 wins over series id 1"
    );
    let ambiguous_two = admin.get("/api/v1/read/artwork/2/cover").await;
    assert_eq!(ambiguous_two.status, StatusCode::OK);
    assert_eq!(
        ambiguous_two.body.as_ref(),
        manga_cover.as_slice(),
        "work id 2 (Vol. 1 Ch. 1) wins over series id 2 (Test Novel)"
    );
    assert_ne!(ambiguous_two.body.as_ref(), novel_cover.as_slice());

    // Work without artwork → 404; unknown kind/id → 404/400; backdrop absent → 404.
    assert_eq!(
        admin
            .get(&format!("/api/v1/read/artwork/{txt}/cover"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        admin
            .get(&format!("/api/v1/read/artwork/{vol1}/poster"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        admin
            .get(&format!("/api/v1/read/artwork/{vol1}/backdrop"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        admin.get("/api/v1/read/artwork/abc/cover").await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        admin.get("/api/v1/read/artwork/99999/cover").await.status,
        StatusCode::NOT_FOUND
    );
    app.shutdown().await;
}

// ---------------------------------------------------------------------------
// ACL enforcement + AO3-cached works + translation toggle
// ---------------------------------------------------------------------------

#[tokio::test]
async fn acl_enforcement_on_pages_chapters_resources_artwork() {
    let app = TestApp::new().await;
    let _admin = app.setup_admin("admin", "password123").await;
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

    let solo = work_id(&app, manga_lib, "Solo Comic").await;
    let vol1 = work_id(&app, manga_lib, "Vol. 1 Ch. 1").await;
    let manga_series = series_id(&app, manga_lib, "Test Manga").await;
    let novel_series = series_id(&app, novels_lib, "Test Novel").await;
    let epub = work_id(&app, novels_lib, "Test Novel").await;

    let bob_id = app.insert_account("bob", "memberpass1", "member").await;
    let bob = app.login("bob", "memberpass1").await;
    let anon = app.client();

    // Anonymous → 401 on every protected Read route.
    assert_eq!(
        anon.get(&format!("/api/v1/read/works/{solo}/pages"))
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        anon.get(&format!("/api/v1/read/artwork/{solo}/cover"))
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );

    // Member without any grants → 403 on pages, chapters, resources, artwork.
    for path in [
        format!("/api/v1/read/works/{solo}/pages"),
        format!("/api/v1/read/works/{solo}/pages/0"),
        format!("/api/v1/read/works/{epub}/chapters/0"),
        format!("/api/v1/read/works/{epub}/resources/styles/book.css"),
        format!("/api/v1/read/artwork/{solo}/cover"),
        format!("/api/v1/read/artwork/{vol1}/cover"),
        format!("/api/v1/read/artwork/series/{manga_series}/cover"),
        format!("/api/v1/read/artwork/series/{novel_series}/cover"),
    ] {
        let response = bob.get(&path).await;
        assert_eq!(
            response.status,
            StatusCode::FORBIDDEN,
            "{path}: {}",
            response.text()
        );
        assert_eq!(
            response.error_code().as_deref(),
            Some("forbidden"),
            "{path}"
        );
    }

    // Grant only the manga library: manga endpoints succeed; novels stay 403.
    app.grant_access(bob_id, manga_lib).await;
    assert_eq!(
        bob.get(&format!("/api/v1/read/works/{solo}/pages"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        bob.get(&format!("/api/v1/read/works/{solo}/pages/0"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        bob.get(&format!("/api/v1/read/artwork/{solo}/cover"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        bob.get(&format!("/api/v1/read/artwork/series/{manga_series}/cover"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        bob.get(&format!("/api/v1/read/works/{epub}/chapters/0"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        bob.get(&format!(
            "/api/v1/read/works/{epub}/resources/styles/book.css"
        ))
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        bob.get(&format!("/api/v1/read/artwork/work/{epub}/cover"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        bob.get(&format!("/api/v1/read/artwork/series/{novel_series}/cover"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    // Ambiguous artwork id 2: work 2 (manga, granted) wins over series 2 (novels).
    assert_eq!(
        bob.get("/api/v1/read/artwork/2/cover").await.status,
        StatusCode::OK
    );

    // Grant novels too → everything succeeds.
    app.grant_access(bob_id, novels_lib).await;
    assert_eq!(
        bob.get(&format!("/api/v1/read/works/{epub}/chapters/0"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        bob.get(&format!(
            "/api/v1/read/works/{epub}/resources/styles/book.css"
        ))
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        bob.get(&format!("/api/v1/read/artwork/work/{epub}/cover"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        bob.get(&format!("/api/v1/read/artwork/series/{novel_series}/cover"))
            .await
            .status,
        StatusCode::OK
    );
    app.shutdown().await;
}

// ---------------------------------------------------------------------------
// Synthesized CBR / CB7 / DjVu archives
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cbr_cb7_and_djvu_pages_are_served() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let lib_root = app.dir.path().join("archive-lib");
    std::fs::create_dir_all(&lib_root).unwrap();

    let cbz = fixtures("read-library/manga/Test Manga/Vol. 1 Ch. 1.cbz");
    let p1 = zip_entry(&cbz, "001.png");
    let p2 = zip_entry(&cbz, "002.jpg");
    let p3 = zip_entry(&cbz, "003.png");

    // --- CB7 (pure Rust sevenz-rust2; synthesize via its compressor) ---
    let cb7_src = app.dir.path().join("cb7-src");
    std::fs::create_dir_all(cb7_src.join(".hidden")).unwrap();
    std::fs::write(cb7_src.join("001.png"), &p1).unwrap();
    std::fs::write(cb7_src.join("002.jpg"), &p2).unwrap();
    std::fs::write(cb7_src.join("010.png"), &p3).unwrap();
    std::fs::write(
        cb7_src.join("ComicInfo.xml"),
        // ComicInfo is now parsed: keep the work title equal to the filename
        // stem so this archive-filtering test stays focused on page entries.
        b"<ComicInfo><Title>Seven Archive</Title></ComicInfo>",
    )
    .unwrap();
    std::fs::write(cb7_src.join("notes.txt"), b"not a page").unwrap();
    std::fs::write(cb7_src.join(".hidden/099.png"), &p1).unwrap();
    let cb7_path = lib_root.join("Seven Archive.cb7");
    sevenz_rust2::compress_to_path(&cb7_src, &cb7_path).expect("compress CB7");

    // --- CBR (synthesized RAR4; needs unrar on PATH) ---
    let has_unrar = tool_available("unrar", &["lb", "/nonexistent-vundabar.rar"]);
    let has_djvu = tool_available("cjb2", &["--help"]) && tool_available("djvm", &["--help"]);
    if has_unrar {
        let rar = build_rar4(&[
            ("002.jpg", &p2),
            ("010.png", &p3),
            ("001.png", &p1),
            ("ComicInfo.xml", b"<ComicInfo/>"),
            ("__MACOSX/._001.png", &p1),
            ("notes.txt", b"ignored"),
        ]);
        std::fs::write(lib_root.join("Rar Archive.cbr"), rar).unwrap();
    }

    // --- DjVu (2 pages via cjb2 + djvm; skipped when tools are absent) ---
    if has_djvu {
        let djvu_src = app.dir.path().join("djvu-src");
        std::fs::create_dir_all(&djvu_src).unwrap();
        let make_pbm = |fill: u8| -> Vec<u8> {
            let (width, height) = (16usize, 24usize);
            let mut out = format!("P4\n{width} {height}\n").into_bytes();
            for _ in 0..height {
                out.extend(std::iter::repeat_n(fill, width / 8));
            }
            out
        };
        std::fs::write(djvu_src.join("p1.pbm"), make_pbm(0xFF)).unwrap();
        std::fs::write(djvu_src.join("p2.pbm"), make_pbm(0x00)).unwrap();
        let run = |args: &[&str]| {
            let status = std::process::Command::new(args[0])
                .args(&args[1..])
                .status();
            assert!(status.is_ok_and(|s| s.success()), "tool failed: {args:?}");
        };
        let p1_pbm = djvu_src.join("p1.pbm");
        let p2_pbm = djvu_src.join("p2.pbm");
        let p1_djvu = djvu_src.join("p1.djvu");
        let p2_djvu = djvu_src.join("p2.djvu");
        let multi = djvu_src.join("multi.djvu");
        run(&["cjb2", p1_pbm.to_str().unwrap(), p1_djvu.to_str().unwrap()]);
        run(&["cjb2", p2_pbm.to_str().unwrap(), p2_djvu.to_str().unwrap()]);
        run(&[
            "djvm",
            "-c",
            multi.to_str().unwrap(),
            p1_djvu.to_str().unwrap(),
            p2_djvu.to_str().unwrap(),
        ]);
        std::fs::copy(&multi, lib_root.join("Scanned Pages.djvu")).unwrap();
    }

    let expected: u64 = if has_unrar && has_djvu {
        3
    } else {
        1 + u64::from(has_unrar) + u64::from(has_djvu)
    };
    let lib = app
        .insert_library("Archives", "read", "manga", &lib_root.to_string_lossy())
        .await;
    let snapshot = scan_library(&app, lib).await;
    assert_eq!(snapshot.errors, 0, "snapshot: {snapshot:?}");
    assert_eq!(snapshot.files_total, expected);
    assert_eq!(snapshot.items_created, expected);

    // --- CB7 manifest/pages ---
    let cb7 = work_id(&app, lib, "Seven Archive").await;
    let manifest: Value = admin
        .get(&format!("/api/v1/read/works/{cb7}/pages"))
        .await
        .json();
    assert_eq!(manifest["format"], "cb7");
    assert_eq!(
        manifest["page_count"], 3,
        "non-image/hidden entries filtered: {manifest}"
    );
    for (index, expected_bytes) in [&p1, &p2, &p3].iter().enumerate() {
        let page = admin
            .get(&format!("/api/v1/read/works/{cb7}/pages/{index}"))
            .await;
        assert_eq!(
            page.status,
            StatusCode::OK,
            "cb7 page {index}: {}",
            page.text()
        );
        assert_eq!(
            page.body.as_ref(),
            expected_bytes.as_slice(),
            "cb7 page {index}"
        );
    }
    assert_eq!(
        admin
            .get(&format!("/api/v1/read/works/{cb7}/pages/3"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    // --- CBR manifest/pages (natural order across 002, 010, 001) ---
    if has_unrar {
        let cbr = work_id(&app, lib, "Rar Archive").await;
        let manifest: Value = admin
            .get(&format!("/api/v1/read/works/{cbr}/pages"))
            .await
            .json();
        assert_eq!(manifest["format"], "cbr");
        assert_eq!(
            manifest["page_count"], 3,
            "ComicInfo/__MACOSX/notes filtered: {manifest}"
        );
        for (index, expected_bytes) in [&p1, &p2, &p3].iter().enumerate() {
            let page = admin
                .get(&format!("/api/v1/read/works/{cbr}/pages/{index}"))
                .await;
            assert_eq!(
                page.status,
                StatusCode::OK,
                "cbr page {index}: {}",
                page.text()
            );
            assert_eq!(
                page.body.as_ref(),
                expected_bytes.as_slice(),
                "cbr page {index}"
            );
        }
        let cbr_cover = admin
            .get(&format!("/api/v1/read/artwork/{cbr}/cover"))
            .await;
        assert_eq!(cbr_cover.status, StatusCode::OK);
        assert_eq!(
            cbr_cover.header("content-type").as_deref(),
            Some("image/png")
        );
        assert_eq!(cbr_cover.body.as_ref(), p1.as_slice());
    }

    // --- DjVu manifest/pages ---
    if has_djvu {
        let djvu = work_id(&app, lib, "Scanned Pages").await;
        let manifest: Value = admin
            .get(&format!("/api/v1/read/works/{djvu}/pages"))
            .await
            .json();
        assert_eq!(manifest["format"], "djvu");
        assert_eq!(manifest["page_count"], 2);
        let page0 = admin
            .get(&format!("/api/v1/read/works/{djvu}/pages/0"))
            .await;
        assert_eq!(
            page0.status,
            StatusCode::OK,
            "djvu page 0: {}",
            page0.text()
        );
        assert_eq!(page0.header("content-type").as_deref(), Some("image/png"));
        assert_eq!(png_dimensions(&page0.body), (16, 24));
        let page1 = admin
            .get(&format!("/api/v1/read/works/{djvu}/pages/1"))
            .await;
        assert_eq!(
            page1.status,
            StatusCode::OK,
            "djvu page 1: {}",
            page1.text()
        );
        assert_eq!(page1.header("content-type").as_deref(), Some("image/png"));
        assert_ne!(page0.body, page1.body);
        assert_eq!(
            admin
                .get(&format!("/api/v1/read/works/{djvu}/pages/2"))
                .await
                .status,
            StatusCode::NOT_FOUND
        );
        // Page 0 was rendered during scan for the cover; the artwork endpoint serves it.
        let djvu_cover = admin
            .get(&format!("/api/v1/read/artwork/{djvu}/cover"))
            .await;
        assert_eq!(djvu_cover.status, StatusCode::OK);
        assert_eq!(
            djvu_cover.header("content-type").as_deref(),
            Some("image/png")
        );
    }
    app.shutdown().await;
}
