//! Reflowable format adapters: EPUB, FB2, MOBI, HTML, TXT, DOCX and RTF.
//!
//! [`extract_reflowable`] dispatches to the per-format extractors and returns
//! an [`ExtractedBook`]: metadata, sanitized chapter HTML fragments (stored in
//! `media.db:chapter_cache`), resources (EPUB manifest items / FB2 binaries
//! stored in `media.db:epub_resources`) and an optional embedded cover.
//!
//! Every chapter's HTML is passed through [`super::sanitize::sanitize_html_fragment`]
//! before it reaches the database. Adapters never touch the network and never
//! write to disk; the scanner runs them inside `spawn_blocking`.

use std::path::Path;

use vundabar_types::ReadFormat;

use super::sanitize::{
    HtmlContext, ResourceRewrite, count_words, html_to_text, sanitize_html_fragment,
};
use super::urlpath::strip_query_fragment;

/// Extraction failure (scan error, never fatal for the whole scan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractError(pub String);

impl std::fmt::Display for ExtractError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ExtractError {}

/// One sanitized chapter ready to be cached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedChapter {
    pub title: String,
    /// Sanitized HTML fragment, resource URLs already rewritten.
    pub html: String,
    pub word_count: i64,
}

/// One embedded resource (EPUB manifest item, FB2 `<binary>`), stored in
/// `media.db:epub_resources` under `href`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedResource {
    /// Normalized href relative to the OPF directory (EPUB) or the binary id.
    pub href: String,
    /// Declared MIME type (normalized before storage/guessed from extension).
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// Embedded cover image extracted from the book container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedCover {
    pub bytes: Vec<u8>,
    pub mime: String,
    /// Source href/entry name stored in `read_works.cover_rel`.
    pub source: String,
}

/// Everything the scanner needs from one reflowable file.
#[derive(Debug, Clone, Default)]
pub struct ExtractedBook {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub language: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub tags: Vec<String>,
    /// Publisher declared by the container (`dc:publisher` for EPUB; `None`
    /// for formats without one).
    pub publisher: Option<String>,
    /// Series declared by the container (`calibre:series` /
    /// `belongs-to-collection` for EPUB, `<sequence name>` for FB2).
    pub series: Option<String>,
    /// Series position declared by the container (`calibre:series_index` /
    /// `group-position`, FB2 sequence `number`).
    pub series_index: Option<f64>,
    pub cover: Option<ExtractedCover>,
    pub chapters: Vec<ExtractedChapter>,
    pub resources: Vec<ExtractedResource>,
}

impl ExtractedBook {
    /// Sum of chapter word counts.
    #[must_use]
    pub fn word_count(&self) -> i64 {
        self.chapters.iter().fold(0i64, |total, chapter| {
            total.saturating_add(chapter.word_count)
        })
    }
}

/// Extract any reflowable format. Synchronous; call from `spawn_blocking`.
pub fn extract_reflowable(
    format: ReadFormat,
    path: &Path,
    work_id: i64,
) -> Result<ExtractedBook, ExtractError> {
    match format {
        ReadFormat::Epub => super::epub::extract(path, work_id),
        ReadFormat::Fb2 => super::fb2::extract(path, work_id),
        ReadFormat::Mobi => super::mobi::extract(path),
        ReadFormat::Html => super::txt_html::extract_html(path),
        ReadFormat::Txt => super::txt_html::extract_txt(path),
        ReadFormat::Docx => super::docx::extract_docx(path),
        ReadFormat::Rtf => super::rtf::extract_rtf(path),
        other => Err(ExtractError(format!(
            "format '{}' is not a reflowable format",
            other.as_str()
        ))),
    }
}

/// Sanitize a chapter body with an optional EPUB resource rewrite.
#[must_use]
pub fn sanitize_chapter(body: &str, rewrite: Option<ResourceRewrite>) -> String {
    sanitize_html_fragment(body, &HtmlContext { rewrite })
}

/// Title derived from a filename stem (`Vol. 1 Ch. 1.cbz` → `Vol. 1 Ch. 1`).
#[must_use]
pub fn title_from_stem(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let trimmed = stem.trim();
    if trimmed.is_empty() {
        "Untitled".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Collapse runs of whitespace to single spaces and trim.
#[must_use]
pub fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Extract the first integer year (`1000..=2999`) from a date string
/// (`2024-01-01`, `2022`, `2024-01-01T00:00:00Z`).
#[must_use]
pub fn parse_year(text: &str) -> Option<i32> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index + 4 <= bytes.len() {
        if bytes[index..index + 4].iter().all(u8::is_ascii_digit) {
            let year = std::str::from_utf8(&bytes[index..index + 4])
                .ok()
                .and_then(|value| value.parse::<i32>().ok())?;
            if (1000..=2999).contains(&year) {
                return Some(year);
            }
        }
        index += 1;
    }
    None
}

/// Convert a metadata overview/description (possibly HTML) to clean plain
/// text; `None` when empty.
#[must_use]
pub fn clean_overview(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let text = if trimmed.contains('<') {
        let sanitized = sanitize_html_fragment(trimmed, &HtmlContext::default());
        html_to_text(&sanitized)
    } else {
        trimmed.to_owned()
    };
    let collapsed = collapse_ws(&text);
    if collapsed.is_empty() {
        None
    } else {
        Some(collapsed)
    }
}

/// Find the first `<tag ...>inner</tag>` (case-insensitive, simple scan) and
/// return its plain-text content, whitespace collapsed. Used for `<title>`
/// and first-heading title fallbacks.
#[must_use]
pub fn element_text_by_tag(doc: &str, tag: &str) -> Option<String> {
    let lower = doc.to_ascii_lowercase();
    let open_needle = format!("<{tag}");
    let close_needle = format!("</{tag}");
    let mut search_from = 0;
    while let Some(rel) = lower[search_from..].find(&open_needle) {
        let start = search_from + rel;
        let after_name = start + open_needle.len();
        let boundary_ok = lower[after_name..]
            .chars()
            .next()
            .is_some_and(|ch| ch == '>' || ch.is_whitespace() || ch == '/');
        if !boundary_ok {
            search_from = after_name;
            continue;
        }
        let gt_rel = lower[after_name..].find('>')?;
        let content_start = after_name + gt_rel + 1;
        let close_rel = lower[content_start..].find(&close_needle)?;
        let inner = &doc[content_start..content_start + close_rel];
        let text = collapse_ws(&html_to_text(inner));
        if !text.is_empty() {
            return Some(text);
        }
        search_from = content_start + close_rel + close_needle.len();
    }
    None
}

/// Build one chapter from already-sanitized HTML, computing its word count.
#[must_use]
pub fn chapter_from_html(title: impl Into<String>, html: String) -> ExtractedChapter {
    let word_count = count_words(&html);
    ExtractedChapter {
        title: title.into(),
        html,
        word_count,
    }
}

/// Sanitize raw chapter HTML pairs (`(title, raw_html)`) into
/// [`ExtractedChapter`]s with word counts; chapters that sanitize to empty HTML
/// are dropped. Shared by the DOCX and RTF adapters.
#[must_use]
pub fn finalize_chapters(raw_chapters: Vec<(String, String)>) -> Vec<ExtractedChapter> {
    raw_chapters
        .into_iter()
        .map(|(title, raw_html)| {
            let html = sanitize_chapter(&raw_html, None);
            ExtractedChapter {
                title,
                word_count: count_words(&html),
                html,
            }
        })
        .filter(|chapter| !chapter.html.trim().is_empty())
        .collect()
}

/// Strip a fragment/query from an href and return the raw path if it is a
/// relative document link (used by the HTML adapter).
#[must_use]
pub fn relative_link_path(href: &str) -> Option<&str> {
    let cleaned = strip_query_fragment(href).trim();
    if cleaned.is_empty() || cleaned.starts_with('#') {
        None
    } else {
        Some(cleaned)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn years_are_parsed_from_dates() {
        assert_eq!(parse_year("2024-01-01"), Some(2024));
        assert_eq!(parse_year("2022"), Some(2022));
        assert_eq!(parse_year("2024-01-01T00:00:00Z"), Some(2024));
        assert_eq!(parse_year("spring 1999"), Some(1999));
        assert_eq!(parse_year("n/a"), None);
        assert_eq!(parse_year("0001"), None);
    }

    #[test]
    fn tag_text_extraction_handles_attributes_and_nesting() {
        let doc = "<html><head><title>Chapter 1: The Beginning</title></head><body><h1 class=\"x\">Chapter <em>One</em></h1></body></html>";
        assert_eq!(
            element_text_by_tag(doc, "title").as_deref(),
            Some("Chapter 1: The Beginning")
        );
        assert_eq!(
            element_text_by_tag(doc, "h1").as_deref(),
            Some("Chapter One")
        );
        assert_eq!(element_text_by_tag(doc, "h2"), None);
        assert_eq!(element_text_by_tag("<p>no heading</p>", "h1"), None);
    }

    #[test]
    fn overview_cleaning_strips_markup() {
        assert_eq!(
            clean_overview("<p>A <em>short</em> overview.</p>").as_deref(),
            Some("A short overview.")
        );
        assert_eq!(
            clean_overview("  plain   text ").as_deref(),
            Some("plain text")
        );
        assert_eq!(clean_overview("   "), None);
    }

    #[test]
    fn stem_titles_and_collapse() {
        assert_eq!(
            title_from_stem(Path::new("/x/Vol. 2 Ch. 10.5.cbz")),
            "Vol. 2 Ch. 10.5"
        );
        assert_eq!(
            title_from_stem(Path::new("/x/Standalone Story.txt")),
            "Standalone Story"
        );
        assert_eq!(collapse_ws(" a  b\n c "), "a b c");
    }
}
