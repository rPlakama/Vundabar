//! `ComicInfo.xml` metadata for CBZ/CBR/CB7 archives.
//!
//! The container is read through [`super::archive::read_comic_info_bytes`]
//! (bounded to [`MAX_COMIC_INFO_BYTES`], root entry preferred, then the
//! shallowest entry, deterministic lexicographic tie-break). Parsing is
//! tolerant: unknown elements are ignored, malformed XML yields `None` so a
//! bad sidecar never fails the scan, and every extracted field is clamped to a
//! safe size/character budget before it reaches the database.
//!
//! Field mapping (Luthesca `expected-metadata.md` §4.1 / §8.2):
//! * `Title` → work title (fallback: cleaned filename stem)
//! * `Series` → declared series (`series` / folder-majority input)
//! * `Number` → numeric order (chapter-numbered series), `Volume` → volume
//! * `Writer` → author; `Penciller` is the author fallback
//! * `Summary` → plain-text overview (HTML stripped, capped)
//! * `Genre` + `Tags` → work tags (comma/semicolon split, deduped, capped)
//! * `Language` → declared language (raw value preserved; `es`, `pt-BR`, ...)
//! * `Year` (else `CoverDate` year), `Publisher`, `Manga` (reading direction),
//!   `Count`, `Web`, `Notes`, `Translator`, `Inker`, `CoverArtist`, `GTIN` →
//!   stored in `read_works.metadata_json` (no dedicated columns).

use quick_xml::Reader;
use quick_xml::events::Event;

use super::archive::{self, MAX_COMIC_INFO_BYTES};
use super::reflowable::clean_overview;
use super::xml::{local_name, push_plain_event};
use vundabar_types::ReadFormat;

/// Hard cap on the `ComicInfo.xml` entry size read from an archive (16 MiB).
pub const MAX_COMIC_INFO_BYTES_LIMIT: u64 = MAX_COMIC_INFO_BYTES;
/// Maximum number of tags kept from `Genre` + `Tags`.
pub const MAX_COMIC_INFO_TAGS: usize = 64;
/// Maximum characters kept for a single tag (longer declared values are
/// dropped, matching the Read tag cap policy).
pub const MAX_TAG_CHARS: usize = 128;
/// Maximum overview characters persisted.
pub const MAX_OVERVIEW_CHARS: usize = 4000;

/// Extracted `ComicInfo.xml` fields. Numeric fields are parsed when possible;
/// the raw text of malformed numbers is dropped rather than guessed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ComicInfo {
    pub title: Option<String>,
    pub series: Option<String>,
    pub volume: Option<f64>,
    pub number: Option<f64>,
    pub writer: Option<String>,
    pub penciller: Option<String>,
    pub summary: Option<String>,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub language: Option<String>,
    pub year: Option<i32>,
    pub publisher: Option<String>,
    pub manga: Option<String>,
    pub count: Option<i64>,
    pub web: Option<String>,
    pub notes: Option<String>,
    pub translator: Option<String>,
    pub inker: Option<String>,
    pub cover_artist: Option<String>,
    pub gtin: Option<String>,
    /// `<Format>` (e.g. `doujinshi`) and `<AgeRating>` — used to avoid
    /// treating dojinshi fandom/parody `<Series>` values as library series.
    pub format: Option<String>,
    pub age_rating: Option<String>,
    /// Names of the non-empty elements that were extracted (in document
    /// order, deduplicated). Used by the audit/diagnostics (`comicinfo_fields`)
    /// to distinguish "no ComicInfo" from "ComicInfo with unextracted fields".
    pub fields: Vec<String>,
}

impl ComicInfo {
    /// True when no recognised field carried a value (an empty `<ComicInfo/>`
    /// still counts as "ComicInfo present" for diagnostics).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// True for doujinshi-style sidecars where `<Series>` names a fandom /
    /// parody rather than a library series (`Format=doujinshi`, or an adult
    /// `AgeRating`). The declared `<Series>` is then ignored as a series
    /// source so root-level works stay standalone and folders keep their
    /// cleaned folder name.
    #[must_use]
    pub fn is_doujinshi(&self) -> bool {
        let format = self.format.as_deref().unwrap_or("").to_ascii_lowercase();
        let rating = self
            .age_rating
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        format.contains("doujin")
            || rating.contains("adults only")
            || rating.contains("18+")
            || rating.contains("mature")
    }

    /// Author derived from `Writer`, falling back to `Penciller`.
    #[must_use]
    pub fn author(&self) -> Option<String> {
        self.writer
            .clone()
            .filter(|value| !value.is_empty())
            .or_else(|| self.penciller.clone().filter(|value| !value.is_empty()))
    }

    /// All tags: `Genre` items followed by `Tags` items, split on commas /
    /// semicolons / newlines, trimmed, deduplicated case-insensitively, capped
    /// in count and length.
    #[must_use]
    pub fn all_tags(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for raw in self.genres.iter().chain(self.tags.iter()) {
            for part in raw.split([',', ';', '\n', '\r']) {
                let tag = part.trim();
                if tag.is_empty() || tag.chars().count() > MAX_TAG_CHARS {
                    continue;
                }
                if out
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(tag))
                {
                    continue;
                }
                if out.len() >= MAX_COMIC_INFO_TAGS {
                    return out;
                }
                out.push(tag.to_owned());
            }
        }
        out
    }
}

fn clamp_text(raw: &str, max_chars: usize) -> Option<String> {
    let collapsed = collapse_ws(raw);
    if collapsed.is_empty() {
        return None;
    }
    Some(collapsed.chars().take(max_chars).collect())
}

fn collapse_ws(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_number(raw: &str) -> Option<f64> {
    let trimmed = raw.trim().replace(',', ".");
    if trimmed.is_empty() || trimmed.len() > 24 {
        return None;
    }
    let value = trimmed.parse::<f64>().ok()?;
    (value.is_finite() && value >= 0.0).then_some(value)
}

/// Parse a year from `<Year>` or the leading year of `<CoverDate>`.
fn parse_year_value(raw: &str) -> Option<i32> {
    let digits: String = raw
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    if digits.len() != 4 {
        return None;
    }
    let year = digits.parse::<i32>().ok()?;
    (1000..=2999).contains(&year).then_some(year)
}

fn clean_summary(raw: &str) -> Option<String> {
    clean_overview(raw).and_then(|text| clamp_text(&text, MAX_OVERVIEW_CHARS))
}

/// Parse a `ComicInfo.xml` document (tolerant, case-insensitive element
/// names). Returns `None` only when the XML cannot be parsed at all.
#[must_use]
pub fn parse_comic_info(xml: &str) -> Option<ComicInfo> {
    // A real sidecar has a `<ComicInfo>` root element; arbitrary text is not
    // treated as an (empty) ComicInfo document.
    if !xml.to_ascii_lowercase().contains("<comicinfo") {
        return None;
    }
    let mut info = ComicInfo::default();
    let mut reader = Reader::from_str(xml);
    let mut current: Option<String> = None;
    let mut text = String::new();
    let mut seen: Vec<String> = Vec::new();
    let mut raw_year: Option<String> = None;
    let mut cover_date: Option<String> = None;

    loop {
        match reader.read_event() {
            Err(_) => return None,
            Ok(Event::Eof) => break,
            Ok(Event::Start(element)) => {
                let name = local_name(element.name().as_ref()).to_ascii_lowercase();
                if is_known(&name) {
                    current = Some(name);
                    text.clear();
                }
            }
            Ok(Event::End(end)) => {
                let name = local_name(end.name().as_ref()).to_ascii_lowercase();
                if current.as_deref() == Some(name.as_str()) {
                    let value = text.trim().to_owned();
                    if !value.is_empty() {
                        if !seen.iter().any(|existing| existing == &name) {
                            seen.push(name.clone());
                        }
                        match name.as_str() {
                            "title" if info.title.is_none() => {
                                info.title = clamp_text(&value, 512);
                            }
                            "series" if info.series.is_none() => {
                                info.series = clamp_text(&value, 512);
                            }
                            "volume" if info.volume.is_none() => {
                                info.volume = parse_number(&value);
                            }
                            "number" if info.number.is_none() => {
                                info.number = parse_number(&value);
                            }
                            "writer" if info.writer.is_none() => {
                                info.writer = clamp_text(&value, 200);
                            }
                            "penciller" if info.penciller.is_none() => {
                                info.penciller = clamp_text(&value, 200);
                            }
                            "summary" if info.summary.is_none() => {
                                info.summary = clean_summary(&value);
                            }
                            "genre" => info.genres.push(value),
                            "tags" => info.tags.push(value),
                            "language" if info.language.is_none() => {
                                info.language = clamp_text(&value, 32);
                            }
                            "languageiso" if info.language.is_none() => {
                                // Some sidecars (nhentai-style) declare only
                                // `LanguageISO`; it is the declared language
                                // (ISO codes are normalized lowercase).
                                info.language =
                                    clamp_text(&value, 32).map(|code| code.to_lowercase());
                            }
                            "year" if raw_year.is_none() => raw_year = Some(value),
                            "coverdate" if cover_date.is_none() => cover_date = Some(value),
                            "publisher" if info.publisher.is_none() => {
                                info.publisher = clamp_text(&value, 200);
                            }
                            "manga" if info.manga.is_none() => {
                                info.manga = clamp_text(&value, 64);
                            }
                            "count" if info.count.is_none() => {
                                info.count = value.parse::<i64>().ok().filter(|n| *n >= 0);
                            }
                            "web" if info.web.is_none() => {
                                info.web = clamp_text(&value, 1024);
                            }
                            "notes" if info.notes.is_none() => {
                                info.notes =
                                    clean_overview(&value).and_then(|text| clamp_text(&text, 2000));
                            }
                            "translator" if info.translator.is_none() => {
                                info.translator = clamp_text(&value, 200);
                            }
                            "inker" if info.inker.is_none() => {
                                info.inker = clamp_text(&value, 200);
                            }
                            "coverartist" if info.cover_artist.is_none() => {
                                info.cover_artist = clamp_text(&value, 200);
                            }
                            "gtin" if info.gtin.is_none() => {
                                info.gtin = clamp_text(&value, 32);
                            }
                            "format" if info.format.is_none() => {
                                info.format = clamp_text(&value, 32);
                            }
                            "agerating" if info.age_rating.is_none() => {
                                info.age_rating = clamp_text(&value, 64);
                            }
                            _ => {}
                        }
                    }
                    current = None;
                    text.clear();
                }
            }
            Ok(other) => {
                if current.is_some() {
                    let _ = push_plain_event(&other, &mut text);
                }
            }
        }
    }

    let year_from_cover_date = raw_year.is_none() && cover_date.is_some();
    info.year = raw_year
        .as_deref()
        .and_then(parse_year_value)
        .or_else(|| cover_date.as_deref().and_then(parse_year_value));
    if info.year.is_some() && year_from_cover_date {
        // CoverDate supplied the year: expose it as an extracted field.
        seen.retain(|name| name != "coverdate");
        seen.push("year".to_owned());
    }
    info.fields = seen
        .into_iter()
        .map(|lower| canonical_field_name(&lower).to_owned())
        .collect();
    Some(info)
}

fn is_known(name: &str) -> bool {
    matches!(
        name,
        "title"
            | "series"
            | "volume"
            | "number"
            | "writer"
            | "penciller"
            | "summary"
            | "genre"
            | "tags"
            | "language"
            | "languageiso"
            | "year"
            | "coverdate"
            | "publisher"
            | "manga"
            | "count"
            | "web"
            | "notes"
            | "translator"
            | "inker"
            | "coverartist"
            | "gtin"
            | "format"
            | "agerating"
    )
}

fn canonical_field_name(lower: &str) -> &'static str {
    match lower {
        "title" => "Title",
        "series" => "Series",
        "volume" => "Volume",
        "number" => "Number",
        "writer" => "Writer",
        "penciller" => "Penciller",
        "summary" => "Summary",
        "genre" => "Genre",
        "tags" => "Tags",
        "language" => "Language",
        "languageiso" => "LanguageISO",
        "year" => "Year",
        "coverdate" => "CoverDate",
        "publisher" => "Publisher",
        "manga" => "Manga",
        "count" => "Count",
        "web" => "Web",
        "notes" => "Notes",
        "translator" => "Translator",
        "inker" => "Inker",
        "coverartist" => "CoverArtist",
        "gtin" => "GTIN",
        "format" => "Format",
        "agerating" => "AgeRating",
        _ => "Other",
    }
}

/// Read and parse the `ComicInfo.xml` sidecar of a CBZ/CBR/CB7 archive.
/// Any missing entry, archive error or malformed XML yields `None` (the scan
/// silently degrades to folder/filename fallbacks).
#[must_use]
pub fn read_comic_info(path: &std::path::Path, format: ReadFormat) -> Option<ComicInfo> {
    let bytes = archive::read_comic_info_bytes(path, format, MAX_COMIC_INFO_BYTES_LIMIT)?;
    let xml = super::xml::decode_markup(&bytes);
    parse_comic_info(&xml)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn parses_all_expected_fields() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<ComicInfo xmlns:xsd="http://www.w3.org/2001/XMLSchema">
  <Title>Capítulo 10</Title>
  <Series>Tokyo Ghoul</Series>
  <Number>10</Number>
  <Volume>1</Volume>
  <Writer>Sui Ishida</Writer>
  <Penciller>Some Artist</Penciller>
  <Summary>&lt;p&gt;A &lt;b&gt;dark&lt;/b&gt; tale &amp; more.&lt;/p&gt;</Summary>
  <Genre>Horror, Supernatural; Drama</Genre>
  <Tags>Seinen, horror</Tags>
  <Language>es</Language>
  <Year>2014</Year>
  <Publisher>Shueisha</Publisher>
  <Manga>YesAndRightToLeft</Manga>
  <Count>14</Count>
  <Web>https://example.test/series</Web>
  <Notes>Scanned</Notes>
  <Translator>Tradutor</Translator>
  <Inker>Inker Name</Inker>
  <CoverArtist>Cover Name</CoverArtist>
  <GTIN>9781234567897</GTIN>
</ComicInfo>"#;
        let info = parse_comic_info(xml).expect("parse");
        assert_eq!(info.title.as_deref(), Some("Capítulo 10"));
        assert_eq!(info.series.as_deref(), Some("Tokyo Ghoul"));
        assert_eq!(info.number, Some(10.0));
        assert_eq!(info.volume, Some(1.0));
        assert_eq!(info.writer.as_deref(), Some("Sui Ishida"));
        assert_eq!(info.penciller.as_deref(), Some("Some Artist"));
        assert_eq!(info.author().as_deref(), Some("Sui Ishida"));
        assert_eq!(
            info.summary.as_deref(),
            Some("A dark tale & more."),
            "HTML stripped, entities decoded"
        );
        assert_eq!(
            info.all_tags(),
            vec!["Horror", "Supernatural", "Drama", "Seinen"],
            "genre+tags split, deduped case-insensitively"
        );
        assert_eq!(info.language.as_deref(), Some("es"));
        assert_eq!(info.year, Some(2014));
        assert_eq!(info.publisher.as_deref(), Some("Shueisha"));
        assert_eq!(info.manga.as_deref(), Some("YesAndRightToLeft"));
        assert_eq!(info.count, Some(14));
        assert_eq!(info.web.as_deref(), Some("https://example.test/series"));
        assert_eq!(info.translator.as_deref(), Some("Tradutor"));
        assert_eq!(info.inker.as_deref(), Some("Inker Name"));
        assert_eq!(info.cover_artist.as_deref(), Some("Cover Name"));
        assert_eq!(info.gtin.as_deref(), Some("9781234567897"));
        for field in [
            "Title",
            "Series",
            "Number",
            "Volume",
            "Writer",
            "Penciller",
            "Summary",
            "Genre",
            "Tags",
            "Language",
            "Year",
            "Publisher",
            "Manga",
            "Count",
            "Web",
            "Notes",
            "Translator",
            "Inker",
            "CoverArtist",
            "GTIN",
        ] {
            assert!(info.fields.iter().any(|f| f == field), "missing {field}");
        }
    }

    #[test]
    fn penciller_is_author_fallback_and_cover_date_gives_year() {
        let xml = "<ComicInfo><Penciller>Artist Only</Penciller><CoverDate>2019-05-01</CoverDate></ComicInfo>";
        let info = parse_comic_info(xml).expect("parse");
        assert_eq!(info.writer, None);
        assert_eq!(info.author().as_deref(), Some("Artist Only"));
        assert_eq!(info.year, Some(2019));
        assert!(info.fields.iter().any(|f| f == "Year"));
    }

    #[test]
    fn empty_and_malformed_documents_are_tolerated() {
        let empty = parse_comic_info("<ComicInfo/>").expect("empty parses");
        assert!(empty.is_empty());
        assert_eq!(empty.all_tags(), Vec::<String>::new());
        assert!(parse_comic_info("not xml at all").is_none());
    }

    #[test]
    fn tags_are_capped_and_long_values_dropped() {
        let mut xml = String::from("<ComicInfo><Genre>");
        for index in 0..(MAX_COMIC_INFO_TAGS + 10) {
            if index > 0 {
                xml.push(',');
            }
            xml.push_str(&format!("tag{index}"));
        }
        xml.push_str("</Genre><Tags>");
        xml.push_str(&"x".repeat(MAX_TAG_CHARS + 1));
        xml.push_str("</Tags></ComicInfo>");
        let info = parse_comic_info(&xml).expect("parse");
        let tags = info.all_tags();
        assert_eq!(tags.len(), MAX_COMIC_INFO_TAGS);
        assert!(!tags.iter().any(|tag| tag.starts_with("xxxx")));
    }

    #[test]
    fn language_iso_is_a_declared_language_fallback() {
        let info = parse_comic_info(
            "<ComicInfo><LanguageISO>en</LanguageISO><Title>X</Title></ComicInfo>",
        )
        .expect("parse");
        assert_eq!(info.language.as_deref(), Some("en"));
        assert!(info.fields.iter().any(|field| field == "LanguageISO"));
        // ISO fallback values are trimmed/lowercased (`EN` → `en`).
        let info = parse_comic_info(
            "<ComicInfo><LanguageISO> EN </LanguageISO><Title>X</Title></ComicInfo>",
        )
        .expect("parse");
        assert_eq!(info.language.as_deref(), Some("en"));
        // An explicit `<Language>` wins over `LanguageISO` regardless of order.
        let info = parse_comic_info(
            "<ComicInfo><Language>es</Language><LanguageISO>en</LanguageISO></ComicInfo>",
        )
        .expect("parse");
        assert_eq!(info.language.as_deref(), Some("es"));
    }

    #[test]
    fn malformed_numbers_are_dropped_not_guessed() {
        let xml = "<ComicInfo><Volume>abc</Volume><Number>12.5</Number><Year>99</Year></ComicInfo>";
        let info = parse_comic_info(xml).expect("parse");
        assert_eq!(info.volume, None);
        assert_eq!(info.number, Some(12.5));
        assert_eq!(info.year, None);
        assert_eq!(info.fields, vec!["Volume", "Number", "Year"]);
    }
}
