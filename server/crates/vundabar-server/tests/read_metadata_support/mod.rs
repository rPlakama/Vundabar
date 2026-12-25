//! Shared helpers for the Read metadata ingestion integration tests
//! (`read_metadata_ingest.rs`, `read_metadata_ingest_epub.rs`): PNG/ZIP/CBZ/EPUB
//! builders and DB row readers. A subdirectory so Cargo does not compile it as
//! a test target.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "shared test helpers use unwrap/expect for readable assertions"
)]

use std::io::{Cursor, Write as _};
use std::path::Path;

use serde_json::Value;
use sqlx::Row;

use crate::common::TestApp;

pub(crate) fn png(color: [u8; 3]) -> Vec<u8> {
    let image =
        image::RgbaImage::from_pixel(8, 8, image::Rgba([color[0], color[1], color[2], 255]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("encode png");
    bytes
}

pub(crate) fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let file = std::fs::File::create(path).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        let options = if *name == "mimetype" {
            stored
        } else {
            deflated
        };
        writer.start_file(*name, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
}

pub(crate) fn write_cbz(path: &Path, comic_info: Option<&str>, pages: &[Vec<u8>]) {
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    if let Some(info) = comic_info {
        entries.push(("ComicInfo.xml".to_owned(), info.as_bytes().to_vec()));
    }
    for (index, page) in pages.iter().enumerate() {
        entries.push((format!("{:03}.png", index + 1), page.clone()));
    }
    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    write_zip(path, &refs);
}

pub(crate) fn write_epub(
    path: &Path,
    metadata: &str,
    extra_manifest: &str,
    extra_entries: &[(&str, &[u8])],
) {
    let opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    {metadata}
  </metadata>
  <manifest>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    {extra_manifest}
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"#
    );
    let chapter = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter One</title></head><body><h1>Chapter One</h1><p>Some chapter text for the fixture.</p></body></html>"#;
    let container = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", container.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/text/ch1.xhtml", chapter.as_bytes()),
    ];
    entries.extend_from_slice(extra_entries);
    write_zip(path, &entries);
}

pub(crate) async fn work_row(
    app: &TestApp,
    library_id: i64,
    title: &str,
) -> (
    i64,
    Option<i64>,
    Option<String>,
    Option<i32>,
    Option<String>,
    i64,
    String,
    String,
    i64,
) {
    let row = sqlx::query(
        "SELECT id, series_id, author, year, language, page_count, sort_title, metadata_json, word_count FROM read_works WHERE library_id = ?1 AND title = ?2",
    )
    .bind(library_id)
    .bind(title)
    .fetch_one(app.state.db.library())
    .await
    .unwrap_or_else(|err| panic!("work {title:?} not found: {err}"));
    (
        row.try_get("id").unwrap(),
        row.try_get("series_id").unwrap(),
        row.try_get("author").unwrap(),
        row.try_get("year").unwrap(),
        row.try_get("language").unwrap(),
        row.try_get("page_count").unwrap(),
        row.try_get("sort_title").unwrap(),
        row.try_get("metadata_json").unwrap(),
        row.try_get("word_count").unwrap(),
    )
}

pub(crate) fn meta(json: &str) -> Value {
    serde_json::from_str(json).unwrap()
}

pub(crate) async fn works_in_series(app: &TestApp, library_id: i64) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT title FROM read_works WHERE library_id = ?1 AND series_id IS NOT NULL ORDER BY sort_title ASC, id ASC",
    )
    .bind(library_id)
    .fetch_all(app.state.db.library())
    .await
    .unwrap()
}
