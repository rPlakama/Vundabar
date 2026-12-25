//! Unit tests for Read work metadata resolution (`work_meta`).

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

use super::*;
use crate::read::formats::comic_info::parse_comic_info;
use crate::read::formats::reflowable::ExtractedBook;

fn empty_extract() -> ScanExtract {
    ScanExtract::default()
}

fn resolve_meta<'a>(
    format: ReadFormat,
    stem: &'a str,
    extract: &'a ScanExtract,
    series: Option<&'a str>,
) -> ResolvedMeta {
    resolve(&ResolveInput {
        format,
        stem,
        extract,
        series,
        series_origin: if series.is_some() {
            SeriesOrigin::Folder
        } else {
            SeriesOrigin::None
        },
        series_origin_source: None,
        folder_series: series,
    })
}

#[test]
fn fallback_title_cleaned_and_series_sort_key_uses_filename_order() {
    let extract = empty_extract();
    let meta = resolve_meta(
        ReadFormat::Cbz,
        "Blood on the Tracks v01 (2020) (Digital) (LuCaZ)",
        &extract,
        Some("Blood on the Tracks"),
    );
    assert_eq!(meta.title, "Blood on the Tracks v01");
    assert_eq!(meta.author, None);
    assert_eq!(
        meta.metadata["source"], "filename",
        "no ComicInfo means filename source"
    );
    assert_eq!(meta.metadata["series_order"], 1.0);
    assert_eq!(meta.metadata["series_order_kind"], "volume");
    assert_eq!(meta.metadata["series_order_source"], "filename");
    assert_eq!(meta.metadata["sources"]["series"], "folder");
    assert!(meta.sort_title.starts_with("blood on the tracks|!"));
    let later = resolve_meta(
        ReadFormat::Cbz,
        "Blood on the Tracks v10 (2020) (Digital) (LuCaZ)",
        &extract,
        Some("Blood on the Tracks"),
    );
    assert!(meta.sort_title < later.sort_title, "v1 sorts before v10");
}

#[test]
fn comic_info_fields_win_and_are_recorded() {
    let info = parse_comic_info(
            "<ComicInfo><Title>Capítulo 10</Title><Series>Tokyo Ghoul</Series><Number>10</Number><Writer>Sui Ishida</Writer><Genre>Horror, Drama</Genre><Language>es</Language><Year>2014</Year><Publisher>Shueisha</Publisher><Manga>YesAndRightToLeft</Manga><Summary>&lt;p&gt;Dark.&lt;/p&gt;</Summary></ComicInfo>",
        )
        .unwrap();
    let mut extract = empty_extract();
    extract.comic_info = Some(info);
    let meta = resolve(&ResolveInput {
        format: ReadFormat::Cbz,
        stem: "Tokyo Ghoul - Capítulo 10 [ShadowCam]",
        extract: &extract,
        series: Some("Tokyo Ghoul"),
        series_origin: SeriesOrigin::FolderMajority,
        series_origin_source: Some("comicinfo".to_owned()),
        folder_series: Some("Tokyo Ghoul"),
    });
    assert_eq!(meta.title, "Capítulo 10");
    assert_eq!(meta.authors, vec!["Sui Ishida"]);
    assert_eq!(meta.author.as_deref(), Some("Sui Ishida"));
    assert_eq!(meta.year, Some(2014));
    assert_eq!(meta.language.as_deref(), Some("es"));
    assert_eq!(meta.overview.as_deref(), Some("Dark."));
    assert_eq!(meta.tags, vec!["Horror", "Drama"]);
    assert_eq!(meta.metadata["source"], "comicinfo");
    assert_eq!(meta.metadata["comicinfo_present"], true);
    assert_eq!(meta.metadata["publisher"], "Shueisha");
    assert_eq!(meta.metadata["manga"], "YesAndRightToLeft");
    assert_eq!(meta.metadata["series_order"], 10.0);
    assert_eq!(meta.metadata["series_order_kind"], "chapter");
    assert_eq!(meta.metadata["series_order_source"], "metadata");
    assert_eq!(meta.metadata["series_source"], "folder_metadata_majority");
    assert_eq!(meta.metadata["sources"]["series"], "comicinfo");
    assert_eq!(meta.metadata["sources"]["title"], "comicinfo");
    assert_eq!(meta.metadata["sources"]["order"], "comicinfo");
    assert_eq!(meta.metadata["language"], "es");
    assert_eq!(meta.metadata["language_normalized"], "es");
    assert_eq!(meta.metadata["tags_source"], "comicinfo");
    assert_eq!(meta.metadata["volume"], Value::Null);
    assert_eq!(meta.metadata["number"], 10.0);
}

#[test]
fn comic_info_without_title_uses_clean_stem_but_keeps_comicinfo_source() {
    let info = parse_comic_info(
            "<ComicInfo><Series>Golden Kamuy</Series><Volume>1</Volume><Number>1</Number><Writer>Satoru Noda</Writer><Year>2014</Year></ComicInfo>",
        )
        .unwrap();
    let mut extract = empty_extract();
    extract.comic_info = Some(info);
    let meta = resolve(&ResolveInput {
        format: ReadFormat::Cbz,
        stem: "Golden Kamuy - Satoru Noda - Vol. 1",
        extract: &extract,
        series: Some("Golden Kamuy"),
        series_origin: SeriesOrigin::FolderMajority,
        series_origin_source: Some("comicinfo".to_owned()),
        folder_series: Some("Golden Kamuy (2014)"),
    });
    assert_eq!(meta.title, "Golden Kamuy - Satoru Noda - Vol. 1");
    assert_eq!(meta.metadata["source"], "comicinfo");
    assert_eq!(meta.metadata["sources"]["title"], "filename");
    assert_eq!(meta.metadata["sources"]["author"], "comicinfo");
    assert_eq!(meta.metadata["series_order"], 1.0);
    assert_eq!(meta.metadata["series_order_kind"], "volume");
    assert_eq!(meta.metadata["volume"], 1.0);
    assert_eq!(meta.metadata["number"], 1.0);
}

#[test]
fn epub_declared_fields_and_first_page_cover_provenance() {
    let mut extract = empty_extract();
    extract.book = Some(ExtractedBook {
        title: Some("The Apothecary Diaries: Volume 1".to_owned()),
        authors: vec!["Natsu Hyuuga".to_owned()],
        language: Some("en".to_owned()),
        year: Some(2020),
        overview: Some("A mystery.".to_owned()),
        tags: vec!["Mystery".to_owned()],
        publisher: Some("J-Novel Club".to_owned()),
        series: Some("The Apothecary Diaries".to_owned()),
        series_index: Some(1.0),
        ..ExtractedBook::default()
    });
    extract.cover_source = Some("embedded");
    let meta = resolve(&ResolveInput {
        format: ReadFormat::Epub,
        stem: "Apotecaria Vol 1 Novel",
        extract: &extract,
        series: Some("The Apothecary Diaries"),
        series_origin: SeriesOrigin::FolderMajority,
        series_origin_source: Some("opf".to_owned()),
        folder_series: Some("Apotecaria"),
    });
    assert_eq!(meta.title, "The Apothecary Diaries: Volume 1");
    assert_eq!(meta.metadata["source"], "opf");
    assert_eq!(meta.metadata["declared_series"], "The Apothecary Diaries");
    assert_eq!(meta.metadata["opf_series"], "The Apothecary Diaries");
    assert_eq!(meta.metadata["opf_series_index"], 1.0);
    assert_eq!(meta.metadata["series_order_source"], "metadata");
    assert_eq!(meta.metadata["series_order_kind"], "volume");
    assert_eq!(meta.metadata["sources"]["series"], "opf");
    assert_eq!(meta.metadata["series_source"], "folder_metadata_majority");
    assert_eq!(meta.metadata["publisher"], "J-Novel Club");
    assert_eq!(meta.metadata["cover_source"], "embedded");
    assert_eq!(meta.metadata["sources"]["cover"], "embedded");
    assert_eq!(meta.metadata["tags_source"], "opf");
}

#[test]
fn epub_without_series_uses_folder_and_filename_order() {
    let mut extract = empty_extract();
    extract.book = Some(ExtractedBook {
        title: Some("Overlord - Volume 03 - A Valquíria Sangrenta".to_owned()),
        authors: vec!["Kugane Maruyama".to_owned()],
        language: Some("pt".to_owned()),
        year: None,
        overview: None,
        tags: vec![],
        ..ExtractedBook::default()
    });
    let meta = resolve(&ResolveInput {
        format: ReadFormat::Epub,
        stem: "Overlord - Volume 03 - A Valquíria Sangrenta",
        extract: &extract,
        series: Some("Overlord"),
        series_origin: SeriesOrigin::Folder,
        series_origin_source: None,
        folder_series: Some("Overlord"),
    });
    assert_eq!(meta.metadata["series_order"], 3.0);
    assert_eq!(meta.metadata["series_order_kind"], "volume");
    assert_eq!(meta.metadata["series_order_source"], "filename");
    assert_eq!(meta.metadata["sources"]["series"], "folder");
    assert_eq!(meta.metadata["series_source"], "folder");
    assert_eq!(meta.metadata["declared_series"], Value::Null);
    assert_eq!(meta.metadata["sources"]["title"], "opf");
    assert_eq!(meta.metadata["sources"]["author"], "opf");
    assert_eq!(meta.metadata["sources"]["tags"], "none");
    assert!(meta.sort_title.starts_with("overlord|!"));
}

#[test]
fn standalone_and_missing_fields_stay_null() {
    let extract = empty_extract();
    let meta = resolve_meta(ReadFormat::Txt, "Standalone Story", &extract, None);
    assert_eq!(meta.title, "Standalone Story");
    assert!(meta.author.is_none());
    assert!(meta.year.is_none());
    assert!(meta.language.is_none());
    assert!(meta.overview.is_none());
    assert!(meta.tags.is_empty());
    assert_eq!(meta.metadata["source"], "filename");
    assert_eq!(meta.metadata["series_source"], "none");
    assert_eq!(meta.metadata["sources"]["series"], "none");
    assert_eq!(meta.metadata["series_order"], Value::Null);
    assert_eq!(meta.metadata["series_order_kind"], Value::Null);
    assert_eq!(meta.metadata["declared_series"], Value::Null);
    assert_eq!(meta.metadata["cover_source"], "none");
    assert_eq!(meta.metadata["language"], Value::Null);
    assert_eq!(meta.metadata["publisher"], Value::Null);
    assert_eq!(
        meta.sort_title,
        crate::read::series_order::natural_key("Standalone Story")
    );
}

#[test]
fn pdf_info_source_and_filename_fallback() {
    let mut extract = empty_extract();
    extract.pdf_info = Some(crate::read::formats::pdf_info::PdfInfo {
        title: Some("Mob Psycho 100 Vol. 1".to_owned()),
        author: Some("ONE".to_owned()),
    });
    let meta = resolve_meta(
        ReadFormat::Pdf,
        "Mob Psycho 100 - Vol. 01",
        &extract,
        Some("Mob Psycho 100"),
    );
    assert_eq!(meta.title, "Mob Psycho 100 Vol. 1");
    assert_eq!(meta.author.as_deref(), Some("ONE"));
    assert_eq!(meta.metadata["source"], "pdf_info");
    assert_eq!(meta.metadata["pdf_title"], "Mob Psycho 100 Vol. 1");
    assert_eq!(meta.metadata["pdf_author"], "ONE");
    assert_eq!(meta.metadata["sources"]["title"], "pdf_info");
    assert_eq!(meta.metadata["sources"]["author"], "pdf_info");
    assert_eq!(meta.metadata["series_order"], 1.0);
    assert_eq!(meta.metadata["series_order_source"], "filename");

    let mut bare = empty_extract();
    bare.pdf_info = Some(crate::read::formats::pdf_info::PdfInfo::default());
    let meta = resolve_meta(ReadFormat::Pdf, "Vinland Saga Vol.01", &bare, None);
    assert_eq!(meta.title, "Vinland Saga Vol.01");
    assert_eq!(meta.metadata["source"], "filename");
    assert_eq!(meta.metadata["pdf_title"], Value::Null);
    assert_eq!(meta.metadata["sources"]["title"], "filename");
}
