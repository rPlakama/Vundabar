//! Integration tests for Read metadata ingestion: EPUB OPF series/publisher/first-image covers, doujinshi rules and a real GED smoke test..

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod read_metadata_support;
mod read_test_support;

use common::TestApp;
use read_metadata_support::*;
use read_test_support::scan_library;
use std::path::Path;

use serde_json::Value;
use vundabar_types::events::ScanPhase;

#[tokio::test]
async fn epub_opf_series_majority_first_image_cover_and_unknown_author() {
    let app = TestApp::new().await;
    let root = app.dir.path().join("novels-lib");
    let folder = root.join("Aportecaria");
    let cover_png = png([10, 120, 200]);
    let meta_series = |index: &str| {
        format!(
            r#"<meta name="calibre:series" content="The Apothecary Diaries"/><meta name="calibre:series_index" content="{index}"/>"#
        )
    };
    write_epub(
        &folder.join("Apotecaria Vol 1 Novel.epub"),
        &format!(
            r#"<dc:title>The Apothecary Diaries: Volume 1</dc:title><dc:creator>Natsu Hyuuga</dc:creator><dc:language>en</dc:language><dc:date>2020-01-01</dc:date><dc:publisher>J-Novel Club</dc:publisher><dc:description>A mystery in the palace.</dc:description><dc:subject>Mystery</dc:subject>{}"#,
            meta_series("1")
        ),
        r#"<item id="img" href="images/first.png" media-type="image/png"/>"#,
        &[("OEBPS/images/first.png", cover_png.as_slice())],
    );
    write_epub(
        &folder.join("Apotecaria Vol 2 Novel.epub"),
        &format!(
            r#"<dc:title>The Apothecary Diaries: Volume 2</dc:title><dc:creator>Natsu Hyuuga</dc:creator><dc:language>en</dc:language><dc:date>2020-02-01</dc:date>{}"#,
            meta_series("2")
        ),
        "",
        &[],
    );
    write_epub(
        &folder.join("Apotecaria Vol 3 Novel.epub"),
        r#"<dc:title>The Apothecary Diaries: Volume 3</dc:title><dc:creator>Natsu Hyuuga</dc:creator><dc:language>en</dc:language><meta name="calibre:series" content="The Apothecary Diaries"/>"#,
        "",
        &[],
    );
    // Divergent declared series inside the folder: the 3/4 majority keeps all
    // works grouped under "The Apothecary Diaries" but records the declared
    // value and uses the filename order (no series_index).
    write_epub(
        &folder.join("Apotecaria Vol 4 Novel.epub"),
        r#"<dc:title>Re:IF - Another World</dc:title><dc:creator>Natsu Hyuuga</dc:creator><dc:language>en</dc:language><meta name="calibre:series" content="Re:IF"/>"#,
        "",
        &[],
    );
    // Books library: folder series are never built; Unknown author filtered.
    let books_root = app.dir.path().join("books-lib");
    let books_folder = books_root.join("books/local");
    write_epub(
        &books_folder.join("Book One.epub"),
        r#"<dc:title>Book One</dc:title><dc:creator>Unknown</dc:creator><dc:language>en</dc:language>"#,
        "",
        &[],
    );
    write_epub(
        &books_folder.join("Book Two.epub"),
        r#"<dc:title>Book Two</dc:title><dc:creator>Riley Writer</dc:creator><dc:language>en</dc:language><dc:subject>prose</dc:subject>"#,
        "",
        &[],
    );
    let novels_lib = app
        .insert_library("Novels", "read", "novels", &root.to_string_lossy())
        .await;
    let scan = scan_library(&app, novels_lib).await;
    assert_eq!(scan.phase, ScanPhase::Completed, "{scan:?}");
    assert_eq!(scan.items_created, 4, "{scan:?}");
    assert_eq!(scan.errors, 0);
    let series: Vec<String> =
        sqlx::query_scalar("SELECT title FROM read_series WHERE library_id = ?1")
            .bind(novels_lib)
            .fetch_all(app.state.db.library())
            .await
            .unwrap();
    assert_eq!(
        series,
        vec!["The Apothecary Diaries"],
        "majority canonical title; the divergent Re:IF declaration stays in the folder series"
    );
    let (w1, series_id, author, year, language, _, sort1, raw1, _) =
        work_row(&app, novels_lib, "The Apothecary Diaries: Volume 1").await;
    assert!(series_id.is_some());
    assert_eq!(author.as_deref(), Some("Natsu Hyuuga"));
    assert_eq!(year, Some(2020));
    assert_eq!(language.as_deref(), Some("en"));
    let m1 = meta(&raw1);
    assert_eq!(m1["source"], "opf");
    assert_eq!(m1["series_source"], "folder_metadata_majority");
    assert_eq!(m1["sources"]["series"], "opf");
    assert_eq!(m1["declared_series"], "The Apothecary Diaries");
    assert_eq!(m1["declared_series_source"], "opf");
    assert_eq!(m1["opf_series"], "The Apothecary Diaries");
    assert_eq!(m1["opf_series_index"], 1.0);
    assert_eq!(m1["series_order"], 1.0);
    assert_eq!(m1["series_order_kind"], "volume");
    assert_eq!(m1["series_order_source"], "metadata");
    assert_eq!(m1["publisher"], "J-Novel Club");
    assert_eq!(m1["tags_source"], "opf");
    assert_eq!(m1["sources"]["title"], "opf");
    assert_eq!(m1["sources"]["author"], "opf");
    // First manifest image is used as the cover when no cover is declared.
    assert_eq!(m1["cover_source"], "embedded");
    assert_eq!(m1["has_cover"], true);
    assert_eq!(m1["sources"]["cover"], "embedded");
    let covers: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND entry_id = ?1 AND kind = 'cover'",
    )
    .bind(w1)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(covers, 1, "first-image fallback cover cached");
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT t.name FROM read_tags t JOIN read_work_tags wt ON wt.tag_id = t.id WHERE wt.work_id = ?1",
    )
    .bind(w1)
    .fetch_all(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(tags, vec!["Mystery"]);
    let (_, _, _, _, _, _, sort2, raw2, _) =
        work_row(&app, novels_lib, "The Apothecary Diaries: Volume 2").await;
    let (_, _, _, _, _, _, sort3, raw3, _) =
        work_row(&app, novels_lib, "The Apothecary Diaries: Volume 3").await;
    let (_, _, _, _, _, _, sort4, raw4, _) =
        work_row(&app, novels_lib, "Re:IF - Another World").await;
    assert!(sort1 < sort2 && sort2 < sort3 && sort3 < sort4);
    assert_eq!(meta(&raw2)["series_order_source"], "metadata");
    assert_eq!(meta(&raw3)["series_order"], 3.0);
    assert_eq!(
        meta(&raw3)["series_order_source"],
        "filename",
        "no calibre index: filename volume is the order fallback"
    );
    let m4 = meta(&raw4);
    assert_eq!(m4["declared_series"], "Re:IF");
    assert_eq!(m4["sources"]["series"], "opf");
    assert_eq!(m4["series_source"], "folder_metadata_majority");
    assert_eq!(m4["series_order"], 4.0);
    assert_eq!(m4["series_order_source"], "filename");
    // Books library: no folder series, Unknown author dropped.
    let books_lib = app
        .insert_library("Books", "read", "books", &books_root.to_string_lossy())
        .await;
    let scan = scan_library(&app, books_lib).await;
    assert_eq!(scan.phase, ScanPhase::Completed, "{scan:?}");
    assert_eq!(scan.items_created, 2, "{scan:?}");
    let (_, one_series, one_author, _, _, _, _, one_raw, _) =
        work_row(&app, books_lib, "Book One").await;
    assert_eq!(one_series, None, "books never build folder series");
    assert_eq!(one_author, None, "creator Unknown is treated as no author");
    let one = meta(&one_raw);
    assert_eq!(one["source"], "opf");
    assert_eq!(one["declared_series"], Value::Null);
    assert_eq!(one["sources"]["author"], "none");
    assert_eq!(one["series_source"], "none");
    let (_, two_series, two_author, _, _, _, _, two_raw, _) =
        work_row(&app, books_lib, "Book Two").await;
    assert_eq!(two_series, None);
    assert_eq!(two_author.as_deref(), Some("Riley Writer"));
    assert_eq!(meta(&two_raw)["tags_source"], "opf");
}

#[tokio::test]
async fn doujinshi_and_generic_series_are_not_library_series() {
    let app = TestApp::new().await;
    let root = app.dir.path().join("doujin-lib");
    let pages = vec![png([150, 50, 150]), png([50, 150, 150])];
    write_cbz(
        &root.join("some doujin.cbz"),
        Some(
            "<ComicInfo><Series>original</Series><Format>doujinshi</Format><Writer>aoin</Writer><Language>en</Language><Tags>full color, big breasts</Tags><AgeRating>Adults Only 18+</AgeRating></ComicInfo>",
        ),
        &pages,
    );
    let sex = root.join("Sex with Your Otaku Friend is Mindblowing");
    for index in 0..3 {
        write_cbz(
            &sex.join(format!("ame{index}.cbz")),
            Some(
                "<ComicInfo><Series>original</Series><Format>doujinshi</Format><Writer>alp</Writer><Language>en</Language></ComicInfo>",
            ),
            &pages,
        );
    }
    // A non-doujinshi folder declaring a generic `<Series>original</Series>`:
    // generic values are ignored as a series source → folder series remains.
    let generic = root.join("Generic Series");
    write_cbz(
        &generic.join("one.cbz"),
        Some(
            "<ComicInfo><Series>original</Series><Title>One</Title><Writer>Someone</Writer></ComicInfo>",
        ),
        &pages,
    );
    let lib = app
        .insert_library("Doujin", "read", "manga", &root.to_string_lossy())
        .await;
    let scan = scan_library(&app, lib).await;
    assert_eq!(scan.phase, ScanPhase::Completed, "{scan:?}");
    assert_eq!(scan.items_created, 5, "{scan:?}");
    assert_eq!(scan.errors, 0);
    // Root-level doujinshi stays standalone; `<Series>original</Series>` is
    // recorded as declared but not used as a library series.
    let (_, solo_series, solo_author, _, language, _, _, solo_raw, _) =
        work_row(&app, lib, "some doujin").await;
    assert_eq!(solo_series, None);
    assert_eq!(solo_author.as_deref(), Some("aoin"));
    assert_eq!(language.as_deref(), Some("en"));
    let solo = meta(&solo_raw);
    assert_eq!(solo["series_source"], "none");
    assert_eq!(solo["sources"]["series"], "none");
    assert_eq!(solo["declared_series"], Value::Null);
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT t.name FROM read_tags t JOIN read_work_tags wt ON wt.tag_id = t.id WHERE wt.work_id = (SELECT id FROM read_works WHERE title = 'some doujin') ORDER BY t.name",
    )
    .fetch_all(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(tags, vec!["big breasts", "full color"]);
    // The 3-work folder keeps its cleaned folder name instead of "original".
    let series: Vec<String> =
        sqlx::query_scalar("SELECT title FROM read_series WHERE library_id = ?1 ORDER BY title")
            .bind(lib)
            .fetch_all(app.state.db.library())
            .await
            .unwrap();
    assert_eq!(
        series,
        vec![
            "Generic Series",
            "Sex with Your Otaku Friend is Mindblowing"
        ]
    );
    let sex_id: i64 = sqlx::query_scalar("SELECT id FROM read_series WHERE library_id = ?1 AND title = 'Sex with Your Otaku Friend is Mindblowing'")
        .bind(lib)
        .fetch_one(app.state.db.library())
        .await
        .unwrap();
    let sex_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM read_works WHERE series_id = ?1")
        .bind(sex_id)
        .fetch_one(app.state.db.library())
        .await
        .unwrap();
    assert_eq!(sex_count, 3);
    let sex_raw: String =
        sqlx::query_scalar("SELECT metadata_json FROM read_works WHERE series_id = ?1 LIMIT 1")
            .bind(sex_id)
            .fetch_one(app.state.db.library())
            .await
            .unwrap();
    let sex_meta = meta(&sex_raw);
    assert_eq!(sex_meta["series_source"], "folder");
    assert_eq!(sex_meta["sources"]["series"], "folder");
    assert_eq!(sex_meta["declared_series"], Value::Null);
    // Generic non-doujinshi folder: folder name is the series; generic declared
    // value is not adopted.
    let (_, generic_series, _, _, _, _, _, gen_raw, _) = work_row(&app, lib, "One").await;
    let generic_id: i64 = sqlx::query_scalar(
        "SELECT id FROM read_series WHERE library_id = ?1 AND title = 'Generic Series'",
    )
    .bind(lib)
    .fetch_one(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(generic_series, Some(generic_id));
    let generic_meta = meta(&gen_raw);
    assert_eq!(generic_meta["declared_series"], Value::Null);
    assert_eq!(generic_meta["series_source"], "folder");
}

#[tokio::test]
async fn real_ged_epub_smoke_from_literature_library() {
    if std::env::var("VUNDABAR_LITERATURE_TESTS").ok().as_deref() != Some("1") {
        return;
    }
    let source = Path::new(
        "/home/rplakama/Projects/litelature-dir/mangas/mangas/The Greatest Estate Developer (PT-BR)",
    );
    if !source.join("1.epub").is_file() || !source.join("100.epub").is_file() {
        return;
    }
    let app = TestApp::new().await;
    let root = app.dir.path().join("lit-ged");
    let folder = root.join("The Greatest Estate Developer (PT-BR)");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::copy(source.join("1.epub"), folder.join("1.epub")).unwrap();
    std::fs::copy(source.join("100.epub"), folder.join("100.epub")).unwrap();
    let lib = app
        .insert_library("GED", "read", "manga", &root.to_string_lossy())
        .await;
    let scan = scan_library(&app, lib).await;
    assert_eq!(scan.phase, ScanPhase::Completed, "{scan:?}");
    assert_eq!(scan.items_created, 2, "{scan:?}");
    assert_eq!(scan.errors, 0);

    let (w1, series1, author1, _, language1, _, sort1, raw1, words1) =
        work_row(&app, lib, "Capítulo 1").await;
    let (w100, series100, author100, _, _, _, sort100, raw100, _) =
        work_row(&app, lib, "Capítulo 100").await;
    let series_title: String = sqlx::query_scalar("SELECT title FROM read_series WHERE id = ?1")
        .bind(series1.unwrap())
        .fetch_one(app.state.db.library())
        .await
        .unwrap();
    assert_eq!(series_title, "The Greatest Estate Developer");
    assert_eq!(series100, series1);
    assert_eq!(author1, None, "creator Unknown is filtered");
    assert_eq!(author100, None);
    assert_eq!(
        language1.as_deref(),
        Some("en"),
        "declared language is kept as-is"
    );
    assert_eq!(words1, 0, "image-only EPUB has zero words");
    assert!(
        sort1 < sort100,
        "numeric filename order: {sort1} < {sort100}"
    );
    let m1 = meta(&raw1);
    assert_eq!(m1["source"], "opf");
    assert_eq!(m1["sources"]["title"], "opf");
    assert_eq!(m1["series_source"], "folder");
    assert_eq!(m1["sources"]["series"], "folder");
    assert_eq!(m1["series_order"], 1.0);
    assert_eq!(m1["series_order_source"], "filename");
    assert_eq!(m1["series_order_kind"], "chapter");
    assert_eq!(
        m1["cover_source"], "embedded",
        "first manifest image fallback"
    );
    assert_eq!(m1["has_cover"], true);
    assert_eq!(meta(&raw100)["series_order"], 100.0);
    let covers: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND entry_id IN (?1, ?2) AND kind = 'cover'",
    )
    .bind(w1)
    .bind(w100)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(
        covers, 2,
        "image-only EPUB covers come from the first manifest image"
    );
}
