//! Integration tests for Read metadata ingestion: ComicInfo fields, folder-majority series, filename order, CBR and external-metadata preservation.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod read_metadata_support;
mod read_test_support;

use common::TestApp;
use read_metadata_support::*;
use read_test_support::{build_rar4, scan_library, tool_available};
use serde_json::{Value, json};
use sqlx::Row;
use vundabar_types::events::ScanPhase;

#[tokio::test]
async fn comic_info_fields_folder_majority_and_filename_order() {
    let app = TestApp::new().await;
    let root = app.dir.path().join("manga-lib");
    let folder = root.join("mangas/mangas/Golden Kamuy (2014)");
    let pages = vec![png([200, 30, 30]), png([30, 200, 30]), png([30, 30, 200])];
    write_cbz(
        &folder.join("Golden Kamuy - Satoru Noda - Vol. 1.cbz"),
        Some(
            "<ComicInfo><Series>Golden Kamuy</Series><Volume>1</Volume><Number>1</Number><Writer>Satoru Noda</Writer><Summary>&lt;p&gt;Gold rush.&lt;/p&gt;</Summary><Genre>Action, Historical</Genre><Tags>Seinen</Tags><Language>ja</Language><Year>2014</Year><Publisher>Shueisha</Publisher><Manga>YesAndRightToLeft</Manga><Web>https://example.test/gk</Web><Notes>Scanned</Notes></ComicInfo>",
        ),
        &pages,
    );
    write_cbz(
        &folder.join("Golden Kamuy - Satoru Noda - Vol. 2.cbz"),
        Some(
            "<ComicInfo><Title>Vol. 2</Title><Series>Golden Kamuy</Series><Volume>2</Volume><Number>2</Number><Writer>Satoru Noda</Writer></ComicInfo>",
        ),
        &pages,
    );
    write_cbz(
        &folder.join("Golden Kamuy - Satoru Noda - Vol. 10.cbz"),
        Some(
            "<ComicInfo><Title>Vol. 10</Title><Series>Golden Kamuy</Series><Volume>10</Volume><Number>10</Number><Writer>Satoru Noda</Writer></ComicInfo>",
        ),
        &pages,
    );
    write_cbz(&root.join("Solo Comic.cbz"), None, &pages);
    let lib = app
        .insert_library("Manga", "read", "manga", &root.to_string_lossy())
        .await;
    let scan = scan_library(&app, lib).await;
    assert_eq!(scan.phase, ScanPhase::Completed, "{scan:?}");
    assert_eq!(scan.files_total, 4);
    assert_eq!(scan.items_created, 4, "{scan:?}");
    assert_eq!(scan.errors, 0);
    // Folder-derived series from the third component behind the `mangas/mangas`
    // container layers; declared majority ("Golden Kamuy") is canonical.
    let series: Vec<String> =
        sqlx::query_scalar("SELECT title FROM read_series WHERE library_id = ?1")
            .bind(lib)
            .fetch_all(app.state.db.library())
            .await
            .unwrap();
    assert_eq!(series, vec!["Golden Kamuy"]);
    // Volume 1: no Title → cleaned stem; author/tags/language/year/overview from
    // ComicInfo; numeric sort keeps Vol. 2 before Vol. 10.
    let (w1, series_id, author, year, language, page_count, sort1, raw1, _) =
        work_row(&app, lib, "Golden Kamuy - Satoru Noda - Vol. 1").await;
    assert!(series_id.is_some());
    assert_eq!(author.as_deref(), Some("Satoru Noda"));
    assert_eq!(year, Some(2014));
    assert_eq!(language.as_deref(), Some("ja"));
    assert_eq!(page_count, 3);
    let m1 = meta(&raw1);
    assert_eq!(m1["source"], "comicinfo");
    assert_eq!(m1["comicinfo_present"], true);
    let fields: Vec<&str> = m1["comicinfo_fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(fields.contains(&"Series") && fields.contains(&"Writer"));
    assert!(!fields.contains(&"Title"), "no Title element: {fields:?}");
    assert_eq!(m1["sources"]["title"], "filename");
    assert_eq!(m1["sources"]["author"], "comicinfo");
    assert_eq!(m1["sources"]["series"], "comicinfo");
    assert_eq!(m1["series_source"], "folder_metadata_majority");
    assert_eq!(m1["series_order"], 1.0);
    assert_eq!(m1["series_order_kind"], "volume");
    assert_eq!(m1["series_order_source"], "metadata");
    assert_eq!(m1["volume"], 1.0);
    assert_eq!(m1["number"], 1.0);
    assert_eq!(m1["publisher"], "Shueisha");
    assert_eq!(m1["manga"], "YesAndRightToLeft");
    assert_eq!(m1["web"], "https://example.test/gk");
    assert_eq!(m1["notes"], "Scanned");
    assert_eq!(m1["language"], "ja");
    assert_eq!(m1["language_normalized"], "ja");
    assert_eq!(m1["cover_source"], "first_page");
    assert_eq!(m1["has_cover"], true);
    assert_eq!(m1["sources"]["cover"], "first_page");
    assert_eq!(m1["declared_series"], "Golden Kamuy");
    assert_eq!(m1["sources"]["overview"], "comicinfo");
    assert_eq!(m1["sources"]["tags"], "comicinfo");
    let (_, _, _, _, _, _, sort2, _, _) = work_row(&app, lib, "Vol. 2").await;
    let (_, _, _, _, _, _, sort10, _, _) = work_row(&app, lib, "Vol. 10").await;
    assert!(sort1 < sort2 && sort2 < sort10, "{sort1} {sort2} {sort10}");
    // DB-level relations for the ComicInfo author/tags.
    let authors: Vec<String> = sqlx::query_scalar(
        "SELECT a.name FROM read_authors a JOIN read_work_authors wa ON wa.author_id = a.id WHERE wa.work_id = ?1",
    )
    .bind(w1)
    .fetch_all(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(authors, vec!["Satoru Noda"]);
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT t.name FROM read_tags t JOIN read_work_tags wt ON wt.tag_id = t.id WHERE wt.work_id = ?1 ORDER BY t.name",
    )
    .bind(w1)
    .fetch_all(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(tags, vec!["Action", "Historical", "Seinen"]);
    let ordered = works_in_series(&app, lib).await;
    assert_eq!(
        ordered,
        vec!["Golden Kamuy - Satoru Noda - Vol. 1", "Vol. 2", "Vol. 10"]
    );
    // Root-level CBZ with no ComicInfo stays standalone with cleaned title.
    let (solo, solo_series, solo_author, _, _, _, _, solo_raw, _) =
        work_row(&app, lib, "Solo Comic").await;
    assert!(solo > 0);
    assert_eq!(solo_series, None);
    assert_eq!(solo_author, None);
    let solo_meta = meta(&solo_raw);
    assert_eq!(solo_meta["source"], "filename");
    assert_eq!(solo_meta["series_source"], "none");
    assert_eq!(solo_meta["comicinfo_present"], Value::Null);
    // Cover artwork + palette for all four works (first page fallback).
    let covers: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND kind = 'cover'",
    )
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(covers, 4);
    let artwork_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM read_works WHERE library_id = ?1 AND palette_seed IS NOT NULL",
    )
    .bind(lib)
    .fetch_one(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(artwork_count, 4);
}

#[tokio::test]
async fn fallback_titles_and_filename_orders_sort_numerically() {
    let app = TestApp::new().await;
    let root = app.dir.path().join("boxer-lib");
    let folder = root.join("The Boxer");
    let pages = vec![png([80, 80, 80]), png([90, 90, 90])];
    for name in [
        "[Group] The Boxer 001 (2020) (Digital) (YameteOnii-sama).cbz",
        "The Boxer 010 (2020) (Digital) (YameteOnii-sama).cbz",
        "The Boxer 051_1 (2021) (Digital) (YameteOnii-sama).cbz",
        "The Boxer 122_1 (2022) (Digital) (YameteOnii-sama).cbz",
    ] {
        write_cbz(&folder.join(name), None, &pages);
    }
    let lib = app
        .insert_library("Boxer", "read", "manga", &root.to_string_lossy())
        .await;
    let scan = scan_library(&app, lib).await;
    assert_eq!(scan.phase, ScanPhase::Completed, "{scan:?}");
    assert_eq!(scan.items_created, 4, "{scan:?}");
    let cases: &[(&str, f64, f64)] = &[
        ("The Boxer 001", 1.0, 1.0),
        ("The Boxer 010", 10.0, 10.0),
        ("The Boxer 051 1", 51.1, 51.1),
        ("The Boxer 122 1", 122.1, 122.1),
    ];
    let mut sorts = Vec::new();
    for (title, order, chapter) in cases {
        let (_, series_id, author, _, _, _, sort, raw, _) = work_row(&app, lib, title).await;
        assert!(series_id.is_some(), "{title} belongs to the folder series");
        assert_eq!(
            author, None,
            "no author is invented for CBZ without ComicInfo"
        );
        sorts.push(sort);
        let m = meta(&raw);
        assert_eq!(m["source"], "filename");
        assert_eq!(m["sources"]["title"], "filename");
        assert_eq!(m["series_order"], *order, "{title}");
        assert_eq!(m["series_order_source"], "filename");
        assert_eq!(m["series_order_kind"], "chapter");
        assert_eq!(m["chapter_range"], Value::Null);
        // The filename number is mirrored into `number` (and not `volume`).
        assert_eq!(m["volume"], Value::Null, "{title} has no volume marker");
        assert_eq!(m["number"].as_f64(), Some(*chapter), "{title} number");
    }
    assert!(sorts[0] < sorts[1] && sorts[1] < sorts[2] && sorts[2] < sorts[3]);
    let ordered = works_in_series(&app, lib).await;
    assert_eq!(
        ordered,
        vec![
            "The Boxer 001",
            "The Boxer 010",
            "The Boxer 051 1",
            "The Boxer 122 1"
        ]
    );
    let series: Vec<String> =
        sqlx::query_scalar("SELECT title FROM read_series WHERE library_id = ?1")
            .bind(lib)
            .fetch_all(app.state.db.library())
            .await
            .unwrap();
    assert_eq!(series, vec!["The Boxer"]);
}

#[tokio::test]
async fn cbr_comicinfo_and_first_page_cover_are_ingested() {
    if !tool_available("unrar", &["lb", "/nonexistent-vundabar.rar"]) {
        return;
    }
    let app = TestApp::new().await;
    let root = app.dir.path().join("cbr-lib");
    let folder = root.join("Rar Series");
    std::fs::create_dir_all(&folder).unwrap();
    let p1 = png([220, 120, 20]);
    let p2 = png([20, 120, 220]);
    let info = b"<ComicInfo><Title>Vol. 3</Title><Series>Rar Series</Series><Volume>3</Volume><Writer>Rar Writer</Writer><Genre>Action</Genre><Language>pt-BR</Language></ComicInfo>";
    let rar = build_rar4(&[("001.png", &p1), ("002.png", &p2), ("ComicInfo.xml", info)]);
    std::fs::write(folder.join("Vol. 3.cbr"), rar).unwrap();
    let lib = app
        .insert_library("CBR", "read", "manga", &root.to_string_lossy())
        .await;
    let scan = scan_library(&app, lib).await;
    assert_eq!(scan.phase, ScanPhase::Completed, "{scan:?}");
    assert_eq!(scan.items_created, 1, "{scan:?}");
    assert_eq!(scan.errors, 0);
    let (work_id, series_id, author, _, language, page_count, _, raw, _) =
        work_row(&app, lib, "Vol. 3").await;
    assert!(series_id.is_some());
    assert_eq!(author.as_deref(), Some("Rar Writer"));
    assert_eq!(language.as_deref(), Some("pt-BR"));
    assert_eq!(page_count, 2);
    let m = meta(&raw);
    assert_eq!(m["source"], "comicinfo");
    assert_eq!(m["declared_series"], "Rar Series");
    assert_eq!(m["series_order"], 3.0);
    assert_eq!(m["series_order_kind"], "volume");
    assert_eq!(m["series_order_source"], "metadata");
    assert_eq!(m["language"], "pt-BR");
    assert_eq!(m["language_normalized"], "pt-br");
    assert_eq!(m["cover_source"], "first_page");
    let cover: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND entry_id = ?1 AND kind = 'cover'",
    )
    .bind(work_id)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(cover, 1, "CBR first page becomes the cover");
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT t.name FROM read_tags t JOIN read_work_tags wt ON wt.tag_id = t.id WHERE wt.work_id = ?1",
    )
    .bind(work_id)
    .fetch_all(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(tags, vec!["Action"]);
}

#[tokio::test]
async fn rescan_preserves_external_metadata_and_external_cover() {
    let app = TestApp::new().await;
    let root = app.dir.path().join("preserve-lib");
    let folder = root.join("Keep Series");
    let path = folder.join("Story.cbz");
    let red = png([200, 20, 20]);
    write_cbz(&path, None, &[red.clone(), red.clone()]);
    let lib = app
        .insert_library("Keep", "read", "manga", &root.to_string_lossy())
        .await;
    let first = scan_library(&app, lib).await;
    assert_eq!(first.items_created, 1, "{first:?}");
    let (work_id, _, _, _, _, page_count, _, _, _) = work_row(&app, lib, "Story").await;
    assert_eq!(page_count, 2);
    let seed_before: Option<i64> =
        sqlx::query_scalar("SELECT palette_seed FROM read_works WHERE id = ?1")
            .bind(work_id)
            .fetch_one(app.state.db.library())
            .await
            .unwrap();
    assert!(seed_before.is_some());
    // Simulate an admin-applied external metadata set + external cover.
    let raw: String = sqlx::query_scalar("SELECT metadata_json FROM read_works WHERE id = ?1")
        .bind(work_id)
        .fetch_one(app.state.db.library())
        .await
        .unwrap();
    let mut map: serde_json::Map<String, Value> = serde_json::from_str::<Value>(&raw)
        .unwrap()
        .as_object()
        .unwrap()
        .clone();
    map.insert("metadata_source".to_owned(), json!("openlibrary"));
    map.insert("provider_id".to_owned(), json!("OL9W"));
    map.insert("identified_at".to_owned(), json!(1234));
    map.insert("cover_source".to_owned(), json!("external"));
    sqlx::query("UPDATE read_works SET title = 'Applied Title', sort_title = 'applied title', metadata_json = ?1 WHERE id = ?2")
        .bind(serde_json::to_string(&Value::Object(map)).unwrap())
        .bind(work_id)
        .execute(app.state.db.library())
        .await
        .unwrap();
    // Rewrite the file with a new cover colour + an extra page, then rescan.
    std::thread::sleep(std::time::Duration::from_millis(5));
    let blue = png([20, 20, 220]);
    write_cbz(&path, None, &[blue.clone(), blue.clone(), blue.clone()]);
    let second = scan_library(&app, lib).await;
    assert_eq!(second.phase, ScanPhase::Completed, "{second:?}");
    assert_eq!(second.items_updated, 1, "{second:?}");
    assert_eq!(second.errors, 0);
    // File-derived facts refresh (page count), while the admin-applied title and
    // the cached external cover/palette are preserved.
    let row = sqlx::query(
        "SELECT title, page_count, palette_seed, metadata_json FROM read_works WHERE id = ?1",
    )
    .bind(work_id)
    .fetch_one(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(row.try_get::<String, _>("title").unwrap(), "Applied Title");
    assert_eq!(row.try_get::<i64, _>("page_count").unwrap(), 3);
    let seed_after: Option<i64> = row.try_get("palette_seed").unwrap();
    assert_eq!(seed_after, seed_before, "external cover palette preserved");
    let meta: Value =
        serde_json::from_str(&row.try_get::<String, _>("metadata_json").unwrap()).unwrap();
    assert_eq!(meta["metadata_source"], "openlibrary");
    assert_eq!(meta["provider_id"], "OL9W");
    assert_eq!(meta["identified_at"], 1234);
    assert_eq!(meta["cover_source"], "external");
    assert_eq!(meta["has_cover"], true);
    assert_eq!(meta["auto_matched"], Value::Null);
    assert_eq!(
        meta["source"], "filename",
        "file provenance still refreshed"
    );

    // A second scan without file changes is fully stat-gated again.
    let third = scan_library(&app, lib).await;
    assert_eq!(third.items_skipped, 1, "{third:?}");
}
