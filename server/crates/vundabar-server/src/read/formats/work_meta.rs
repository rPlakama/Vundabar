//! Resolution of a scanned work's metadata from container facts, folder/
//! filename fallbacks and a provenance record stored in `metadata_json`.
//!
//! Precedence (Luthesca `expected-metadata.md` §5):
//! * declared container fields (`ComicInfo.xml`, EPUB OPF, FB2 `title-info`,
//!   PDF `/Info`) win;
//! * a declared title missing from the container falls back to the cleaned
//!   filename stem (`[Group] Title (2020) [Digital]` → `Title`);
//! * series comes from the scanner's folder resolution (folder name, or the
//!   declared majority when ≥60% of a folder agrees); root-level works only
//!   use a declared series;
//! * ordering comes from container metadata first (`ComicInfo Number/Volume`,
//!   OPF `calibre:series_index`, FB2 sequence number) and filename parsing
//!   second;
//! * fields with no declared value stay `NULL` (never invented).
//!
//! `metadata_json` keeps both the resolved values and a per-field provenance
//! map (`sources`) plus the raw declaration inputs so the literature audit can
//! compare against the container ground truth. External metadata applied by
//! admin review is merged/preserved by the scanner, not here.

use serde_json::{Map, Value, json};
use vundabar_types::ReadFormat;

use super::comic_info::MAX_TAG_CHARS;
use super::fallback::{clean_title_from_stem, parse_filename_order};
use super::scan_extract::ScanExtract;

/// Maximum authors kept per work.
pub const MAX_AUTHORS: usize = 20;
/// Maximum characters kept for an author name.
pub const MAX_AUTHOR_CHARS: usize = 200;
/// Maximum tags kept per work.
pub const MAX_TAGS: usize = 64;

/// Where the resolved series came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeriesOrigin {
    /// No series (standalone work or books/articles without a declared one).
    None,
    /// Declared by the work's own container metadata.
    Metadata,
    /// Cleaned series folder name.
    Folder,
    /// Declared majority across the series folder (≥60% agreement).
    FolderMajority,
}

/// Inputs for [`resolve`].
pub struct ResolveInput<'a> {
    pub format: ReadFormat,
    pub stem: &'a str,
    pub extract: &'a ScanExtract,
    /// Resolved series title (from the scanner's folder resolution).
    pub series: Option<&'a str>,
    pub series_origin: SeriesOrigin,
    /// Container source of the resolved series when it came from metadata
    /// (`comicinfo`, `opf`, `fb2`).
    pub series_origin_source: Option<String>,
    /// Cleaned folder-series candidate, recorded for diagnostics.
    pub folder_series: Option<&'a str>,
}

/// Fully resolved work metadata ready to persist.
#[derive(Debug, Clone)]
pub struct ResolvedMeta {
    pub title: String,
    pub sort_title: String,
    pub authors: Vec<String>,
    pub author: Option<String>,
    pub year: Option<i32>,
    pub language: Option<String>,
    pub overview: Option<String>,
    pub tags: Vec<String>,
    /// File-derived metadata keys (external review keys are merged separately).
    pub metadata: Map<String, Value>,
}

fn trim_opt(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn normalize_language(raw: Option<&str>) -> Option<(String, String)> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let normalized = raw.to_lowercase();
    Some((raw.to_owned(), normalized))
}

/// Generic `<Series>` / `calibre:series` values that describe a fandom,
/// anthology or "original work" bucket rather than a library series.
#[must_use]
pub fn is_generic_series(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "original"
            | "original work"
            | "original works"
            | "various"
            | "various authors"
            | "none"
            | "n/a"
    )
}

/// Placeholder author strings from containers (`Unknown`, `N/A`, ...) are
/// treated as "no author" rather than invented metadata.
#[must_use]
pub fn is_placeholder_author(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "unknown" | "n/a" | "na" | "none" | "null" | "anonymous" | "not available"
    )
}

fn normalize_authors(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for author in raw {
        let name = author.trim();
        if name.is_empty() || name.chars().count() > MAX_AUTHOR_CHARS || is_placeholder_author(name)
        {
            continue;
        }
        if out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(name))
        {
            continue;
        }
        if out.len() >= MAX_AUTHORS {
            break;
        }
        out.push(name.to_owned());
    }
    out
}

fn normalize_tags(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in raw {
        let name = tag.trim();
        if name.is_empty() || name.chars().count() > MAX_TAG_CHARS {
            continue;
        }
        if out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(name))
        {
            continue;
        }
        if out.len() >= MAX_TAGS {
            break;
        }
        out.push(name.to_owned());
    }
    out
}

fn value_or_null<T: serde::Serialize>(value: Option<T>) -> Value {
    match value {
        Some(value) => json!(value),
        None => Value::Null,
    }
}

/// Per-format container declaration collected from the extraction payload.
#[derive(Default)]
struct Declared {
    title: Option<String>,
    authors: Vec<String>,
    year: Option<i32>,
    language: Option<String>,
    overview: Option<String>,
    tags: Vec<String>,
    publisher: Option<String>,
    series: Option<String>,
    /// Source label for title/author/overview/language/year/tags/series.
    source: &'static str,
    tags_source: &'static str,
    /// Metadata order from the container and its kind/source.
    order: Option<f64>,
    order_kind: Option<&'static str>,
    order_source: &'static str,
    /// Raw ComicInfo numeric fields.
    volume: Option<f64>,
    number: Option<f64>,
    /// Raw OPF series fields (EPUB diagnostics).
    opf_series: Option<String>,
    opf_series_index: Option<f64>,
    /// Raw PDF `/Info` fields (PDF diagnostics).
    pdf_title: Option<String>,
    pdf_author: Option<String>,
    // Extra ComicInfo keys persisted for a full-featured library.
    manga: Option<String>,
    count: Option<i64>,
    web: Option<String>,
    notes: Option<String>,
    translator: Option<String>,
    inker: Option<String>,
    cover_artist: Option<String>,
    gtin: Option<String>,
    comic_info_present: Option<bool>,
    comic_info_fields: Option<Vec<String>>,
}

fn collect_declared(format: ReadFormat, extract: &ScanExtract) -> Declared {
    if let Some(info) = &extract.comic_info {
        let order = info.number.or(info.volume);
        let order_kind = match (info.number.is_some(), info.volume.is_some()) {
            (true, false) => Some("chapter"),
            (_, true) => Some("volume"),
            _ => None,
        };
        let author = info.author().filter(|name| !is_placeholder_author(name));
        let tags = info.all_tags();
        // Doujinshi `<Series>` is a fandom/parody tag, not a library series.
        let declared_series = if info.is_doujinshi() {
            None
        } else {
            trim_opt(info.series.as_deref()).filter(|series| !is_generic_series(series))
        };
        return Declared {
            title: trim_opt(info.title.as_deref()),
            authors: author.into_iter().collect(),
            year: info.year,
            language: trim_opt(info.language.as_deref()),
            overview: trim_opt(info.summary.as_deref()),
            tags,
            publisher: trim_opt(info.publisher.as_deref()),
            series: declared_series,
            source: "comicinfo",
            tags_source: "comicinfo",
            order,
            order_kind,
            order_source: if order.is_some() { "comicinfo" } else { "none" },
            volume: info.volume,
            number: info.number,
            opf_series: None,
            opf_series_index: None,
            pdf_title: None,
            pdf_author: None,
            manga: trim_opt(info.manga.as_deref()),
            count: info.count,
            web: trim_opt(info.web.as_deref()),
            notes: trim_opt(info.notes.as_deref()),
            translator: trim_opt(info.translator.as_deref()),
            inker: trim_opt(info.inker.as_deref()),
            cover_artist: trim_opt(info.cover_artist.as_deref()),
            gtin: trim_opt(info.gtin.as_deref()),
            comic_info_present: Some(true),
            comic_info_fields: Some(info.fields.clone()),
        };
    }
    if matches!(format, ReadFormat::Pdf | ReadFormat::Djvu) {
        let info = extract.pdf_info.clone().unwrap_or_default();
        let title = trim_opt(info.title.as_deref());
        let author = trim_opt(info.author.as_deref());
        let source = if title.is_some() || author.is_some() {
            "pdf_info"
        } else {
            "none"
        };
        return Declared {
            title,
            authors: author.iter().cloned().collect(),
            source,
            tags_source: "none",
            order_source: "none",
            pdf_title: if format == ReadFormat::Pdf {
                info.title.clone()
            } else {
                None
            },
            pdf_author: if format == ReadFormat::Pdf {
                info.author.clone()
            } else {
                None
            },
            manga: None,
            count: None,
            web: None,
            notes: None,
            translator: None,
            inker: None,
            cover_artist: None,
            gtin: None,
            comic_info_present: None,
            comic_info_fields: None,
            ..Declared::default()
        };
    }
    if let Some(book) = &extract.book {
        let (source, tags_source) = match format {
            ReadFormat::Epub => ("opf", "opf"),
            ReadFormat::Fb2 => ("fb2", "fb2"),
            ReadFormat::Docx => ("docx", "docx"),
            _ => ("filename", "none"),
        };
        let series = trim_opt(book.series.as_deref()).filter(|series| !is_generic_series(series));
        let series_index = book.series_index;
        return Declared {
            title: trim_opt(book.title.as_deref()),
            authors: normalize_authors(&book.authors),
            year: book.year.filter(|year| (1000..=2999).contains(year)),
            language: trim_opt(book.language.as_deref()),
            overview: trim_opt(book.overview.as_deref()),
            tags: normalize_tags(&book.tags),
            publisher: trim_opt(book.publisher.as_deref()),
            series: series.clone(),
            source,
            tags_source,
            order: series_index,
            order_kind: if series_index.is_some() {
                Some("volume")
            } else {
                None
            },
            order_source: if series_index.is_some() {
                source
            } else {
                "none"
            },
            volume: None,
            number: None,
            opf_series: if format == ReadFormat::Epub {
                series.clone()
            } else {
                None
            },
            opf_series_index: if format == ReadFormat::Epub {
                series_index
            } else {
                None
            },
            pdf_title: None,
            pdf_author: None,
            manga: None,
            count: None,
            web: None,
            notes: None,
            translator: None,
            inker: None,
            cover_artist: None,
            gtin: None,
            comic_info_present: None,
            comic_info_fields: None,
        };
    }
    Declared {
        source: "filename",
        tags_source: "none",
        order_source: "none",
        ..Declared::default()
    }
}

/// Resolve all metadata for one scanned work and compute `sort_title`.
#[must_use]
pub fn resolve(input: &ResolveInput<'_>) -> ResolvedMeta {
    let declared = collect_declared(input.format, input.extract);
    let clean_stem = clean_title_from_stem(input.stem);
    let filename_order = parse_filename_order(input.stem);

    let (title, title_source) = match declared.title.clone() {
        Some(title) => (title, declared.source),
        None => (clean_stem, "filename"),
    };
    let authors = declared.authors.clone();
    let author = if authors.is_empty() {
        None
    } else {
        Some(authors.join(", "))
    };
    let (language, language_normalized) = match normalize_language(declared.language.as_deref()) {
        Some((raw, normalized)) => (Some(raw), Some(normalized)),
        None => (None, None),
    };

    // Order: container metadata wins, filename parsing is the fallback.
    let (order, order_kind, order_source, order_source_label) = if let Some(order) = declared.order
    {
        (
            Some(order),
            declared.order_kind,
            "metadata",
            declared.order_source,
        )
    } else if let Some(order) = filename_order.order {
        (Some(order), filename_order.kind, "filename", "filename")
    } else {
        (None, None, "none", "none")
    };

    let series = input.series.map(str::trim).filter(|s| !s.is_empty());
    let origin_source = input.series_origin_source.as_deref();
    let (series_source, resolved_series_source) = match input.series_origin {
        SeriesOrigin::None => ("none", "none"),
        SeriesOrigin::Metadata => (origin_source.unwrap_or("filename"), "metadata"),
        SeriesOrigin::Folder => ("folder", "folder"),
        SeriesOrigin::FolderMajority => (
            origin_source.unwrap_or("filename"),
            "folder_metadata_majority",
        ),
    };
    let sort_title = crate::read::series_order::work_sort_key(series, order, &title);

    // Dominant container source for the audit's `source` field.
    let container_source = match declared.source {
        "comicinfo"
            if declared
                .comic_info_fields
                .as_ref()
                .is_some_and(|f| !f.is_empty()) =>
        {
            Some("comicinfo")
        }
        "pdf_info" => Some("pdf_info"),
        "opf" if declared_has_metadata(input.format, input.extract) => Some("opf"),
        "fb2" if declared_has_metadata(input.format, input.extract) => Some("fb2"),
        _ => None,
    };
    let source = container_source.unwrap_or("filename");

    let author_source = if authors.is_empty() {
        "none"
    } else {
        declared.source
    };
    let series_field_source = if series.is_none() {
        "none"
    } else {
        series_source
    };
    let cover_source = input.extract.cover_source.unwrap_or("none");

    let volume = declared.volume.or(filename_order.volume);
    let number = declared.number.or(filename_order.chapter);
    let chapter_range: Value = match filename_order.chapter_range {
        Some((start, end)) => json!([start, end]),
        None => Value::Null,
    };

    let mut metadata = Map::new();
    metadata.insert("source".to_owned(), json!(source));
    metadata.insert(
        "sources".to_owned(),
        json!({
            "title": title_source,
            "author": author_source,
            "series": series_field_source,
            "order": order_source_label,
            "tags": if declared.tags.is_empty() { "none" } else { declared.tags_source },
            "language": if language.is_some() { declared.source } else { "none" },
            "year": if declared.year.is_some() { declared.source } else { "none" },
            "overview": if declared.overview.is_some() { declared.source } else { "none" },
            "cover": cover_source,
        }),
    );
    if let Some(present) = declared.comic_info_present {
        metadata.insert("comicinfo_present".to_owned(), json!(present));
        metadata.insert(
            "comicinfo_fields".to_owned(),
            json!(declared.comic_info_fields.clone().unwrap_or_default()),
        );
    }
    metadata.insert(
        "declared_series".to_owned(),
        value_or_null(declared.series.clone()),
    );
    metadata.insert(
        "declared_series_source".to_owned(),
        value_or_null(declared.series.as_ref().map(|_| declared.source)),
    );
    metadata.insert("series_source".to_owned(), json!(resolved_series_source));
    metadata.insert("series_order".to_owned(), value_or_null(order));
    metadata.insert("series_order_kind".to_owned(), value_or_null(order_kind));
    metadata.insert("series_order_source".to_owned(), json!(order_source));
    metadata.insert("volume".to_owned(), value_or_null(volume));
    metadata.insert("number".to_owned(), value_or_null(number));
    metadata.insert("chapter_range".to_owned(), chapter_range);
    if input.format == ReadFormat::Epub {
        metadata.insert(
            "opf_series".to_owned(),
            value_or_null(declared.opf_series.clone()),
        );
        metadata.insert(
            "opf_series_index".to_owned(),
            value_or_null(declared.opf_series_index),
        );
    }
    if matches!(input.format, ReadFormat::Pdf | ReadFormat::Djvu) {
        metadata.insert(
            "pdf_title".to_owned(),
            value_or_null(declared.pdf_title.clone()),
        );
        metadata.insert(
            "pdf_author".to_owned(),
            value_or_null(declared.pdf_author.clone()),
        );
    }
    metadata.insert(
        "folder_series".to_owned(),
        value_or_null(input.folder_series.map(str::to_owned)),
    );
    metadata.insert("publisher".to_owned(), value_or_null(declared.publisher));
    metadata.insert("language".to_owned(), value_or_null(language.clone()));
    metadata.insert(
        "language_normalized".to_owned(),
        value_or_null(language_normalized),
    );
    metadata.insert(
        "tags_source".to_owned(),
        json!(if declared.tags.is_empty() {
            "none"
        } else {
            declared.tags_source
        }),
    );
    metadata.insert("cover_source".to_owned(), json!(cover_source));
    metadata.insert(
        "has_cover".to_owned(),
        json!(input.extract.artwork.is_some()),
    );
    metadata.insert("tags".to_owned(), json!(declared.tags.clone()));
    metadata.insert("authors".to_owned(), json!(authors.clone()));
    for (key, value) in [
        ("manga", value_or_null(declared.manga)),
        ("count", value_or_null(declared.count)),
        ("web", value_or_null(declared.web)),
        ("notes", value_or_null(declared.notes)),
        ("translator", value_or_null(declared.translator)),
        ("inker", value_or_null(declared.inker)),
        ("cover_artist", value_or_null(declared.cover_artist)),
        ("gtin", value_or_null(declared.gtin)),
    ] {
        metadata.insert(key.to_owned(), value);
    }

    ResolvedMeta {
        title,
        sort_title,
        authors,
        author,
        year: declared.year,
        language,
        overview: declared.overview,
        tags: declared.tags,
        metadata,
    }
}

/// True when the reflowable extractor found at least one declared field from
/// the container (title/author/series/publisher/language/year/overview/tags).
fn declared_has_metadata(format: ReadFormat, extract: &ScanExtract) -> bool {
    let Some(book) = &extract.book else {
        return false;
    };
    match format {
        ReadFormat::Epub | ReadFormat::Fb2 => {
            book.title.as_deref().is_some_and(|v| !v.trim().is_empty())
                || !book.authors.is_empty()
                || book.series.as_deref().is_some_and(|v| !v.trim().is_empty())
                || book
                    .publisher
                    .as_deref()
                    .is_some_and(|v| !v.trim().is_empty())
                || book.language.is_some()
                || book.year.is_some()
                || book.overview.is_some()
                || !book.tags.is_empty()
        }
        _ => false,
    }
}

#[cfg(test)]
#[path = "work_meta_tests.rs"]
mod tests;
