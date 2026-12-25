//! Integration tests for the Read incremental scanner (`read::scanner`):
//! fixture libraries, series grouping + natural ordering, reflowable metadata,
//! cover/palette caching, stat-gated rescans, media-cache recovery, pruning,
//! empty-root guard, corrupt-file accounting and the read-only fixture guard.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod read_test_support;

use std::path::Path;

use common::TestApp;
use read_test_support::*;
use sqlx::Row;
use vundabar_types::events::ScanPhase;

#[tokio::test]
async fn scan_manga_library_groups_series_and_naturally_orders_works() {
    let app = TestApp::new().await;
    let root = fixture_root("read-library/manga");
    let before = tree_fingerprint(Path::new(&root));
    let lib = app.insert_library("Manga", "read", "manga", &root).await;

    let snapshot = scan_library(&app, lib).await;
    assert_eq!(
        snapshot.phase,
        ScanPhase::Completed,
        "snapshot: {snapshot:?}"
    );
    assert!(snapshot.done);
    assert_eq!(snapshot.errors, 0);
    assert_eq!(snapshot.files_total, 4, "cover.jpg must be ignored");
    assert_eq!(snapshot.files_done, 4);
    assert_eq!(snapshot.items_created, 4);
    assert_eq!(snapshot.items_updated, 0);
    assert_eq!(snapshot.items_skipped, 0);

    // Series: only "Test Manga" (Solo Comic is standalone at the root).
    let series = load_series(&app, lib).await;
    assert_eq!(series.len(), 1);
    assert_eq!(series[0].1, "Test Manga");
    assert_eq!(
        series[0].2,
        vundabar_server::read::series_order::natural_key("Test Manga")
    );
    let series_id = series[0].0;

    let works = load_works(&app, lib).await;
    assert_eq!(works.len(), 4);
    let series_works: Vec<&Work> = works
        .iter()
        .filter(|work| work.series_id == Some(series_id))
        .collect();
    assert_eq!(series_works.len(), 3);
    let ordered_titles: Vec<&str> = series_works.iter().map(|w| w.title.as_str()).collect();
    assert_eq!(
        ordered_titles,
        vec!["Vol. 1 Ch. 1", "Vol. 1 Ch. 2", "Vol. 2 Ch. 10.5"],
        "natural ordering must place Vol. 2 Ch. 10.5 after Vol. 1 Ch. 2"
    );
    assert!(
        work_by_title(&works, "Vol. 2 Ch. 10.5").sort_title
            > work_by_title(&works, "Vol. 1 Ch. 2").sort_title
    );
    let solo = work_by_title(&works, "Solo Comic");
    assert_eq!(solo.series_id, None);
    for work in &works {
        assert_eq!(work.kind, "manga");
        assert_eq!(work.format, "cbz");
        assert_eq!(work.source, "local");
        assert_eq!(work.page_count, 3);
        assert_eq!(work.chapter_count, 0);
        assert_eq!(work.word_count, 0);
        let fs_path = work.fs_path.as_deref().expect("fs_path");
        assert!(
            Path::new(fs_path).is_file(),
            "fs_path must exist: {fs_path}"
        );
        assert_eq!(
            media_count(
                &app,
                "SELECT COUNT(*) FROM archive_entries WHERE work_id = ?1",
                work.id
            )
            .await,
            3,
            "archive manifest for {}",
            work.title
        );
        assert_eq!(
            count(
                &app,
                "SELECT COUNT(*) FROM read_chapters WHERE work_id = ?1",
                work.id
            )
            .await,
            0
        );
        assert!(
            work.palette_seed.is_some(),
            "cover palette for {}",
            work.title
        );
    }

    // Archive entries are in natural page order 001, 002, 003.
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT entry_name FROM archive_entries WHERE work_id = ?1 ORDER BY order_idx ASC",
    )
    .bind(series_works[0].id)
    .fetch_all(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(names, vec!["001.png", "002.jpg", "003.png"]);

    // Artwork: works with a sibling cover + Solo Comic's first page; series
    // cover from Test Manga/cover.jpg; palettes for every artwork row.
    let artwork = media_total(
        &app,
        "SELECT COUNT(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND kind = 'cover'",
    )
    .await;
    assert_eq!(artwork, 4);
    let series_art: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_series' AND entry_id = ?1 AND kind = 'cover'",
    )
    .bind(series_id)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(series_art, 1);
    let series_seed: Option<i64> =
        sqlx::query_scalar("SELECT palette_seed FROM read_series WHERE id = ?1")
            .bind(series_id)
            .fetch_one(app.state.db.library())
            .await
            .unwrap();
    assert!(series_seed.is_some());
    let palette_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM palette_cache WHERE space = 'read' AND scheme_json LIKE '%\"dark\"%' AND scheme_json LIKE '%\"light\"%'",
    )
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(palette_count, 5, "4 work palettes + 1 series palette");

    // Second scan: stat-gated, nothing re-created or re-extracted.
    let second = scan_library(&app, lib).await;
    assert_eq!(second.phase, ScanPhase::Completed);
    assert_eq!(second.items_created, 0);
    assert_eq!(second.items_updated, 0);
    assert_eq!(second.items_skipped, 4);
    assert_eq!(second.errors, 0);
    assert_eq!(load_works(&app, lib).await.len(), 4);

    // Read-only guard: scanning never writes/renames/touches fixture files.
    assert_eq!(
        tree_fingerprint(Path::new(&root)),
        before,
        "scanner must not modify the library root"
    );
}

#[tokio::test]
async fn scan_novels_library_extracts_reflowable_formats() {
    let app = TestApp::new().await;
    let root = fixture_root("read-library/novels");
    let before = tree_fingerprint(Path::new(&root));
    let lib = app.insert_library("Novels", "read", "novels", &root).await;

    let snapshot = scan_library(&app, lib).await;
    assert_eq!(
        snapshot.phase,
        ScanPhase::Completed,
        "snapshot: {snapshot:?}"
    );
    assert_eq!(snapshot.errors, 0, "snapshot: {snapshot:?}");
    assert_eq!(snapshot.files_total, 7, "cover.jpg must be ignored");
    assert_eq!(snapshot.items_created, 7);

    let works = load_works(&app, lib).await;
    assert_eq!(works.len(), 7);
    let series = load_series(&app, lib).await;
    assert_eq!(series.len(), 1);
    assert_eq!(series[0].1, "Test Novel");
    let series_id = series[0].0;

    // --- EPUB ---
    let epub = work_by_title(&works, "Test Novel");
    assert_eq!(epub.kind, "novel");
    assert_eq!(epub.format, "epub");
    assert_eq!(epub.series_id, Some(series_id));
    assert_eq!(epub.author.as_deref(), Some("Riley Writer"));
    assert_eq!(epub.year, Some(2024));
    assert_eq!(epub.language.as_deref(), Some("en"));
    assert_eq!(epub.chapter_count, 3);
    assert!(epub.word_count > 100, "word_count: {}", epub.word_count);
    assert!(epub.palette_seed.is_some(), "embedded cover palette");
    let chapter_titles: Vec<String> = sqlx::query_scalar(
        "SELECT title FROM read_chapters WHERE work_id = ?1 ORDER BY chapter_idx ASC",
    )
    .bind(epub.id)
    .fetch_all(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(
        chapter_titles,
        vec![
            "Chapter 1: The Beginning",
            "Chapter 2: The Middle",
            "Chapter 3: The End"
        ]
    );
    let chapter2: String = sqlx::query_scalar(
        "SELECT content_html FROM chapter_cache WHERE work_id = ?1 AND chapter_idx = 1",
    )
    .bind(epub.id)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert!(
        chapter2.contains(&format!(
            "src=\"/api/v1/read/works/{}/resources/images/scene.svg\"",
            epub.id
        )),
        "chapter 2 image must be rewritten: {chapter2}"
    );
    assert!(
        chapter2.contains("café"),
        "UTF-8 text preserved: {chapter2}"
    );
    assert!(
        chapter2.contains("<figure>"),
        "figure preserved: {chapter2}"
    );
    assert!(
        !chapter2.contains("../images"),
        "relative href leaked: {chapter2}"
    );
    let resource_hrefs: Vec<String> =
        sqlx::query_scalar("SELECT href FROM epub_resources WHERE work_id = ?1 ORDER BY href ASC")
            .bind(epub.id)
            .fetch_all(app.state.db.media())
            .await
            .unwrap();
    assert_eq!(
        resource_hrefs,
        vec!["images/cover.jpg", "images/scene.svg", "styles/book.css"]
    );

    // --- PDF (fixed-page inside a novels library → comic) ---
    let pdf = work_by_title(&works, "Mini Book");
    assert_eq!(pdf.kind, "comic");
    assert_eq!(pdf.format, "pdf");
    assert_eq!(pdf.page_count, 2);
    assert_eq!(pdf.chapter_count, 0);
    assert!(pdf.series_id.is_none());
    assert!(pdf.palette_seed.is_some(), "PDF page 0 cover palette");
    assert_eq!(
        media_count(
            &app,
            "SELECT COUNT(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND entry_id = ?1 AND kind = 'cover'",
            pdf.id
        )
        .await,
        1
    );

    // --- FB2 ---
    let fb2 = work_by_title(&works, "Annotated Tale");
    assert_eq!(fb2.format, "fb2");
    assert_eq!(fb2.author.as_deref(), Some("Nora Novelist"));
    assert_eq!(fb2.year, Some(2022));
    assert_eq!(fb2.language.as_deref(), Some("en"));
    assert_eq!(fb2.chapter_count, 2);
    assert!(fb2.word_count > 20);
    let fb2_titles: Vec<String> = sqlx::query_scalar(
        "SELECT title FROM read_chapters WHERE work_id = ?1 ORDER BY chapter_idx ASC",
    )
    .bind(fb2.id)
    .fetch_all(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(fb2_titles, vec!["Chapter 1", "Chapter 2"]);
    let fb2_ch2: String = sqlx::query_scalar(
        "SELECT content_html FROM chapter_cache WHERE work_id = ?1 AND chapter_idx = 1",
    )
    .bind(fb2.id)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert!(fb2_ch2.contains("<p>"), "fb2 paragraphs: {fb2_ch2}");
    assert!(fb2_ch2.contains("café"), "fb2 UTF-8: {fb2_ch2}");

    // --- TXT ---
    let txt = work_by_title(&works, "Standalone Story");
    assert_eq!(txt.format, "txt");
    assert_eq!(txt.chapter_count, 1);
    assert!(txt.word_count > 100, "txt word_count: {}", txt.word_count);
    let (txt_title, txt_html): (String, String) = {
        let row = sqlx::query(
            "SELECT title, content_html FROM chapter_cache WHERE work_id = ?1 AND chapter_idx = 0",
        )
        .bind(txt.id)
        .fetch_one(app.state.db.media())
        .await
        .unwrap();
        (
            row.try_get("title").unwrap(),
            row.try_get("content_html").unwrap(),
        )
    };
    assert_eq!(txt_title, "The Standalone Story");
    assert_eq!(txt_html.matches("<p>").count(), 3, "txt: {txt_html}");
    assert!(
        txt_html.contains("window—as"),
        "em dash preserved: {txt_html}"
    );
    assert!(
        !txt_html.contains("The Standalone Story<"),
        "title line must not duplicate as body: {txt_html}"
    );

    // --- HTML (unsanitized input fixture) ---
    let html = work_by_title(&works, "Brief HTML Tale");
    assert_eq!(html.format, "html");
    assert_eq!(html.chapter_count, 1);
    let html_body: String = sqlx::query_scalar(
        "SELECT content_html FROM chapter_cache WHERE work_id = ?1 AND chapter_idx = 0",
    )
    .bind(html.id)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert!(
        html_body.contains("<h1>Brief HTML Tale</h1>"),
        "{html_body}"
    );
    assert!(html_body.contains("Unsafe link"), "{html_body}");
    assert!(!html_body.contains("<script"), "script leaked: {html_body}");
    assert!(
        !html_body.contains("onclick"),
        "handler leaked: {html_body}"
    );
    assert!(
        !html_body.contains("javascript:alert"),
        "javascript URL leaked: {html_body}"
    );
    assert!(
        html_body.contains("<a rel=\"noopener noreferrer\">Unsafe link</a>"),
        "neutralized link lost: {html_body}"
    );

    // --- DOCX ---
    let docx = work_by_title(&works, "Sample Document");
    assert_eq!(docx.format, "docx");
    assert_eq!(docx.author.as_deref(), Some("Riley Writer"));
    assert_eq!(docx.year, Some(2024));
    assert_eq!(docx.chapter_count, 1);
    let docx_html: String = sqlx::query_scalar(
        "SELECT content_html FROM chapter_cache WHERE work_id = ?1 AND chapter_idx = 0",
    )
    .bind(docx.id)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert!(
        docx_html.contains("<h1>Sample Document</h1>"),
        "{docx_html}"
    );
    assert_eq!(docx_html.matches("<p>").count(), 3, "{docx_html}");

    // --- RTF ---
    let rtf = work_by_title(&works, "Legacy Note");
    assert_eq!(rtf.format, "rtf");
    assert_eq!(rtf.chapter_count, 1);
    let rtf_html: String = sqlx::query_scalar(
        "SELECT content_html FROM chapter_cache WHERE work_id = ?1 AND chapter_idx = 0",
    )
    .bind(rtf.id)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert!(rtf_html.contains("<h1>Legacy Note</h1>"), "{rtf_html}");
    assert_eq!(rtf_html.matches("<p>").count(), 3, "{rtf_html}");
    assert!(
        !rtf_html.contains("\\par") && !rtf_html.contains("fs22"),
        "{rtf_html}"
    );

    // Authors/tags normalized relations.
    let authors: Vec<String> =
        sqlx::query_scalar("SELECT name FROM read_authors ORDER BY name ASC")
            .fetch_all(app.state.db.library())
            .await
            .unwrap();
    assert_eq!(authors, vec!["Nora Novelist", "Riley Writer"]);
    let author_links: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM read_work_authors")
        .fetch_one(app.state.db.library())
        .await
        .unwrap();
    assert_eq!(
        author_links, 3,
        "epub + docx (Riley Writer) and fb2 (Nora Novelist)"
    );
    let tags: Vec<String> = sqlx::query_scalar("SELECT name FROM read_tags ORDER BY name ASC")
        .fetch_all(app.state.db.library())
        .await
        .unwrap();
    assert_eq!(tags, vec!["prose_classic"]);

    // Artwork: EPUB embedded cover + PDF page 0 + Test Novel series cover.
    let work_art: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND kind = 'cover'",
    )
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(
        work_art, 2,
        "epub + pdf works have covers; siblings absent for the rest"
    );
    let series_art: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_series' AND entry_id = ?1 AND kind = 'cover'",
    )
    .bind(series_id)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(series_art, 1);

    // Second scan: all stat-gated.
    let second = scan_library(&app, lib).await;
    assert_eq!(second.phase, ScanPhase::Completed);
    assert_eq!(second.items_skipped, 7);
    assert_eq!(second.items_created, 0);
    assert_eq!(second.items_updated, 0);

    // Read-only guard.
    assert_eq!(
        tree_fingerprint(Path::new(&root)),
        before,
        "scanner must not modify the library root"
    );
}

#[tokio::test]
async fn rescan_recovers_caches_after_media_rows_are_dropped() {
    let app = TestApp::new().await;
    let manga_root = fixture_root("read-library/manga");
    let novels_root = fixture_root("read-library/novels");
    let manga_lib = app
        .insert_library("Manga", "read", "manga", &manga_root)
        .await;
    let novels_lib = app
        .insert_library("Novels", "read", "novels", &novels_root)
        .await;
    assert_eq!(scan_library(&app, manga_lib).await.items_created, 4);
    assert_eq!(scan_library(&app, novels_lib).await.items_created, 7);

    let manga_works = load_works(&app, manga_lib).await;
    let solo = work_by_title(&manga_works, "Solo Comic");
    let novels_works = load_works(&app, novels_lib).await;
    let epub = work_by_title(&novels_works, "Test Novel");

    // Simulate a media.db reset for two works: drop artwork rows for Solo
    // Comic and chapter_cache rows for the EPUB.
    sqlx::query("DELETE FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND entry_id = ?1")
        .bind(solo.id)
        .execute(app.state.db.media())
        .await
        .unwrap();
    sqlx::query("DELETE FROM palette_cache WHERE space = 'read' AND entry_kind = 'read_work' AND entry_id = ?1")
        .bind(solo.id)
        .execute(app.state.db.media())
        .await
        .unwrap();
    sqlx::query("DELETE FROM chapter_cache WHERE work_id = ?1")
        .bind(epub.id)
        .execute(app.state.db.media())
        .await
        .unwrap();

    let rescan_manga = scan_library(&app, manga_lib).await;
    assert_eq!(rescan_manga.phase, ScanPhase::Completed);
    assert_eq!(rescan_manga.items_updated, 1, "Solo Comic cover restored");
    assert_eq!(rescan_manga.items_skipped, 3);
    let rescan_novels = scan_library(&app, novels_lib).await;
    assert_eq!(rescan_novels.phase, ScanPhase::Completed);
    assert_eq!(rescan_novels.items_updated, 1, "EPUB chapters restored");
    assert_eq!(rescan_novels.items_skipped, 6);

    assert_eq!(
        media_count(
            &app,
            "SELECT COUNT(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND entry_id = ?1 AND kind = 'cover'",
            solo.id
        )
        .await,
        1
    );
    assert_eq!(
        media_count(
            &app,
            "SELECT COUNT(*) FROM chapter_cache WHERE work_id = ?1",
            epub.id
        )
        .await,
        3
    );
    // Third scan is fully stat-gated again.
    let third = scan_library(&app, manga_lib).await;
    assert_eq!(third.items_skipped, 4);
    assert_eq!(third.items_updated, 0);
}

#[tokio::test]
async fn rescan_updates_changed_files_prunes_removed_and_guards_empty_root() {
    let app = TestApp::new().await;
    let temp_root = app.dir.path().join("read-temp-lib");
    std::fs::create_dir_all(temp_root.join("Test Novel")).unwrap();
    let novels = repo_root().join("tests/fixtures/read-library/novels");
    std::fs::copy(
        novels.join("Test Novel/Test Novel.epub"),
        temp_root.join("Test Novel/Test Novel.epub"),
    )
    .unwrap();
    std::fs::copy(
        novels.join("Test Novel/cover.jpg"),
        temp_root.join("Test Novel/cover.jpg"),
    )
    .unwrap();
    std::fs::copy(
        novels.join("Standalone Story.txt"),
        temp_root.join("Standalone Story.txt"),
    )
    .unwrap();
    std::fs::copy(
        novels.join("Annotated Tale.fb2"),
        temp_root.join("Annotated Tale.fb2"),
    )
    .unwrap();
    let lib = app
        .insert_library("Temp", "read", "novels", &temp_root.to_string_lossy())
        .await;

    let first = scan_library(&app, lib).await;
    assert_eq!(first.phase, ScanPhase::Completed, "{first:?}");
    assert_eq!(first.items_created, 3);
    let works = load_works(&app, lib).await;
    let epub = work_by_title(&works, "Test Novel").clone();
    let txt = work_by_title(&works, "Standalone Story").clone();
    let fb2 = work_by_title(&works, "Annotated Tale").clone();
    assert_eq!(load_series(&app, lib).await.len(), 1);
    let txt_words_before = txt.word_count;

    // 1) Modify a file: same path, new size+mtime → updated, content replaced.
    let mut story = std::fs::read_to_string(temp_root.join("Standalone Story.txt")).unwrap();
    story.push_str("\n\nA fourth paragraph arrives after the harbor wakes.\n");
    std::fs::write(temp_root.join("Standalone Story.txt"), story).unwrap();
    let second = scan_library(&app, lib).await;
    assert_eq!(second.phase, ScanPhase::Completed);
    assert_eq!(
        second.items_updated, 1,
        "changed txt re-extracted: {second:?}"
    );
    assert_eq!(second.items_skipped, 2);
    let works = load_works(&app, lib).await;
    let txt_after = work_by_title(&works, "Standalone Story");
    assert!(txt_after.word_count > txt_words_before, "word count grew");
    let txt_html: String = sqlx::query_scalar(
        "SELECT content_html FROM chapter_cache WHERE work_id = ?1 AND chapter_idx = 0",
    )
    .bind(txt.id)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert!(txt_html.contains("fourth paragraph"), "{txt_html}");
    assert_eq!(txt_html.matches("<p>").count(), 4);

    // 2) Add a new file → created; others skipped.
    std::fs::write(
        temp_root.join("New Note.txt"),
        "A New Note\n\nOnly one short paragraph lives here.\n",
    )
    .unwrap();
    let third = scan_library(&app, lib).await;
    assert_eq!(third.items_created, 1, "{third:?}");
    assert_eq!(third.items_skipped, 3);
    assert_eq!(load_works(&app, lib).await.len(), 4);

    // 3) Remove the EPUB (the only work of series "Test Novel") → pruned along
    //    with its caches and the now-empty series.
    std::fs::remove_file(temp_root.join("Test Novel/Test Novel.epub")).unwrap();
    let fourth = scan_library(&app, lib).await;
    assert_eq!(fourth.phase, ScanPhase::Completed);
    assert_eq!(fourth.errors, 0, "{fourth:?}");
    assert_eq!(fourth.files_total, 3);
    let works = load_works(&app, lib).await;
    assert_eq!(works.len(), 3, "removed epub pruned");
    assert!(works.iter().all(|work| work.id != epub.id));
    assert_eq!(load_series(&app, lib).await.len(), 0, "empty series pruned");
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM read_chapters WHERE work_id = ?1",
            epub.id
        )
        .await,
        0
    );
    assert_eq!(
        media_count(
            &app,
            "SELECT COUNT(*) FROM chapter_cache WHERE work_id = ?1",
            epub.id
        )
        .await,
        0
    );
    assert_eq!(
        media_count(
            &app,
            "SELECT COUNT(*) FROM epub_resources WHERE work_id = ?1",
            epub.id
        )
        .await,
        0
    );
    assert_eq!(
        media_count(
            &app,
            "SELECT COUNT(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND entry_id = ?1",
            epub.id
        )
        .await,
        0
    );
    assert_eq!(
        media_total(
            &app,
            "SELECT COUNT(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_series'"
        )
        .await,
        0
    );
    assert_eq!(
        media_total(
            &app,
            "SELECT COUNT(*) FROM palette_cache WHERE space = 'read' AND entry_kind = 'read_series'"
        )
        .await,
        0
    );
    // Other works untouched (still distinct ids).
    let remaining = load_works(&app, lib).await;
    assert!(remaining.iter().any(|work| work.id == txt.id));
    assert!(remaining.iter().any(|work| work.id == fb2.id));

    // 4) Empty-root guard: remove every remaining supported file; the scanner
    //    must not prune existing works.
    for name in ["Standalone Story.txt", "Annotated Tale.fb2", "New Note.txt"] {
        std::fs::remove_file(temp_root.join(name)).unwrap();
    }
    let empty = scan_library(&app, lib).await;
    assert_eq!(empty.phase, ScanPhase::Completed, "{empty:?}");
    assert!(empty.done);
    assert_eq!(empty.files_total, 0);
    assert_eq!(empty.items_created, 0);
    assert_eq!(empty.items_updated, 0);
    assert_eq!(
        load_works(&app, lib).await.len(),
        3,
        "empty root must not prune"
    );
}

#[tokio::test]
async fn corrupt_and_unsupported_files_are_counted_not_fatal() {
    let app = TestApp::new().await;
    let root = app.dir.path().join("corrupt-lib");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("Good Story.txt"),
        "Good Story\n\nFirst paragraph.\n\nSecond paragraph.",
    )
    .unwrap();
    // Known extension, wrong magic → rejected during discovery.
    std::fs::write(root.join("bad-magic.cbz"), b"this is not a zip archive").unwrap();
    // Known extension + right magic, corrupt body → extraction error.
    std::fs::write(
        root.join("broken-zip.cbz"),
        b"PK\x03\x04garbage-not-a-real-central-directory",
    )
    .unwrap();
    // MOBI magic present but header garbage → clean scan error, no crash.
    let mut mobi = vec![0u8; 96];
    mobi[60..68].copy_from_slice(b"BOOKMOBI");
    std::fs::write(root.join("broken.mobi"), &mobi).unwrap();
    // PDF magic present but unreadable document → mutool failure counted.
    std::fs::write(
        root.join("broken.pdf"),
        b"%PDF-1.4\nnot a real pdf\n%%EOF\n",
    )
    .unwrap();
    // Unsupported extension → silently ignored.
    std::fs::write(root.join("cover.jpg"), b"\xff\xd8\xff\xe0jpeg").unwrap();
    std::fs::write(root.join("notes.nfo"), b"ignored").unwrap();

    let lib = app
        .insert_library("Corrupt", "read", "novels", &root.to_string_lossy())
        .await;
    let snapshot = scan_library(&app, lib).await;
    assert_eq!(
        snapshot.phase,
        ScanPhase::Completed,
        "corrupt files must not fail the scan: {snapshot:?}"
    );
    assert!(snapshot.done);
    assert_eq!(
        snapshot.files_total, 5,
        "4 bad read candidates + 1 good txt: {snapshot:?}"
    );
    assert_eq!(snapshot.files_done, 5);
    assert_eq!(
        snapshot.errors, 4,
        "bad magic, broken zip, broken mobi, broken pdf: {snapshot:?}"
    );
    assert_eq!(snapshot.items_created, 1);
    assert_eq!(load_works(&app, lib).await.len(), 1);
    assert_eq!(load_works(&app, lib).await[0].title, "Good Story");
    // No orphan placeholder rows or media rows remain for failed files.
    assert_eq!(
        media_total(&app, "SELECT COUNT(*) FROM archive_entries").await,
        0
    );
    assert_eq!(
        media_total(&app, "SELECT COUNT(*) FROM chapter_cache").await,
        1
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM read_works WHERE library_id = ?1",
            lib
        )
        .await,
        1
    );
}
