//! MOBI (PalmDOC/EXTH) best-effort reflowable adapter using the `mobi` crate.
//!
//! `mobi` 0.8 decodes the PalmDOC text/HTML payload and EXTH metadata
//! (title/author/language/description/publish date). The payload is treated as
//! HTML: `<body>` inner HTML is sanitized with `ammonia`; `<mbp:pagebreak/>`
//! markers split chapters; plain-text payloads become `<p>` paragraphs. KF8
//! (`azw3`) section tables are not parsed by the crate — the extracted text is
//! still indexed; malformed/encrypted files fail cleanly as a scan error (the
//! scanner counts them and continues) and never panic.

use std::path::Path;

const MAX_MOBI_BYTES: u64 = 64 * 1024 * 1024;

use super::reflowable::{
    ExtractError, ExtractedBook, ExtractedChapter, chapter_from_html, clean_overview, parse_year,
    sanitize_chapter, title_from_stem,
};
use super::sanitize::{count_words, extract_html_body, html_escape};
use super::txt_html::text_of;

fn language_code(language: mobi::headers::Language) -> Option<String> {
    use mobi::headers::Language::{
        Arabic, Chinese, Czech, Danish, Dutch, English, Finnish, French, German, Greek, Hebrew,
        Hindi, Hungarian, Indonesian, Italian, Japanese, Korean, Norwegian, Polish, Portuguese,
        Romanian, Russian, Spanish, Swedish, Thai, Turkish, Ukrainian, Vietnamese,
    };
    let code = match language {
        English => "en",
        French => "fr",
        German => "de",
        Spanish => "es",
        Portuguese => "pt",
        Italian => "it",
        Dutch => "nl",
        Japanese => "ja",
        Chinese => "zh",
        Russian => "ru",
        Korean => "ko",
        Polish => "pl",
        Swedish => "sv",
        Danish => "da",
        Norwegian => "no",
        Finnish => "fi",
        Czech => "cs",
        Greek => "el",
        Turkish => "tr",
        Arabic => "ar",
        Hebrew => "he",
        Hindi => "hi",
        Ukrainian => "uk",
        Vietnamese => "vi",
        Indonesian => "id",
        Romanian => "ro",
        Hungarian => "hu",
        Thai => "th",
        _ => return None,
    };
    Some(code.to_owned())
}

/// Split the MOBI HTML payload on `<mbp:pagebreak ...>` markers (case
/// insensitive).
fn split_pagebreaks(raw: &str) -> Vec<String> {
    let lower = raw.to_ascii_lowercase();
    let mut parts = Vec::new();
    let mut rest_start = 0usize;
    let mut search = 0usize;
    while let Some(relative) = lower[search..].find("<mbp:pagebreak") {
        let position = search + relative;
        if position > rest_start {
            parts.push(raw[rest_start..position].to_owned());
        }
        let end = lower[position..]
            .find('>')
            .map(|offset| position + offset + 1)
            .unwrap_or(lower.len());
        rest_start = end;
        search = end;
    }
    if rest_start < raw.len() {
        parts.push(raw[rest_start..].to_owned());
    }
    parts.retain(|part| !part.trim().is_empty());
    parts
}

fn plain_to_html(raw: &str) -> String {
    let mut out = String::new();
    for block in raw.split("\n\n") {
        let trimmed = block.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.push_str("<p>");
        for (index, line) in trimmed.lines().enumerate() {
            if index > 0 {
                out.push_str("<br>");
            }
            out.push_str(&html_escape(line.trim()));
        }
        out.push_str("</p>");
    }
    if out.is_empty() {
        out.push_str("<p>");
        out.push_str(&html_escape(raw.trim()));
        out.push_str("</p>");
    }
    out
}

/// Extract a `.mobi` file. Best-effort; returns a clean error on invalid input.
pub fn extract(path: &Path) -> Result<ExtractedBook, ExtractError> {
    let meta = std::fs::metadata(path).map_err(|err| ExtractError(format!("read MOBI: {err}")))?;
    if meta.len() > MAX_MOBI_BYTES {
        return Err(ExtractError(format!(
            "MOBI file exceeds {} MiB limit",
            MAX_MOBI_BYTES / (1024 * 1024)
        )));
    }
    let book = mobi::Mobi::from_path(path)
        .map_err(|err| ExtractError(format!("invalid MOBI file: {err}")))?;
    let raw = book
        .content_as_string()
        .map_err(|err| ExtractError(format!("MOBI text could not be decoded: {err}")))?;
    let stem = title_from_stem(path);
    let metadata_title = {
        let title = book.title();
        let trimmed = title.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    };
    let author = book
        .author()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let language = language_code(book.language());
    let overview = book.description().as_deref().and_then(clean_overview);
    let year = book.publish_date().as_deref().and_then(parse_year);
    let work_title = metadata_title.clone().unwrap_or_else(|| stem.clone());

    let parts = split_pagebreaks(&raw);
    let mut chapters: Vec<ExtractedChapter> = Vec::new();
    if parts.len() > 1 {
        for (index, part) in parts.iter().enumerate() {
            let body = if part.to_ascii_lowercase().contains("<body") {
                extract_html_body(part)
            } else {
                part.as_str()
            };
            let html = sanitize_chapter(body, None);
            if html.trim().is_empty() {
                continue;
            }
            let title = if index == 0 {
                work_title.clone()
            } else {
                format!("Chapter {}", index + 1)
            };
            chapters.push(chapter_from_html(title, html));
        }
    } else {
        let body = if raw.to_ascii_lowercase().contains("<body") {
            extract_html_body(&raw).to_owned()
        } else if raw.contains('<') {
            raw.clone()
        } else {
            plain_to_html(&raw)
        };
        let html = sanitize_chapter(&body, None);
        if !html.trim().is_empty() {
            chapters.push(chapter_from_html(work_title.clone(), html));
        }
    }
    if chapters.is_empty() {
        return Err(ExtractError("MOBI has no readable text content".to_owned()));
    }
    Ok(ExtractedBook {
        title: metadata_title,
        authors: author.into_iter().collect(),
        language,
        year,
        overview,
        tags: Vec::new(),
        publisher: None,
        series: None,
        series_index: None,
        cover: None,
        chapters,
        resources: Vec::new(),
    })
}

/// Plain-text view of an extracted chapter (debug/tests).
#[must_use]
pub fn chapter_plain(html: &str) -> String {
    text_of(html)
}

/// Count words in an HTML fragment (re-exported helper for tests).
#[must_use]
pub fn word_count(html: &str) -> i64 {
    count_words(html)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn invalid_mobi_fails_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "vb-mobi-{}-{}",
            std::process::id(),
            crate::db::now_ms()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("broken.mobi");
        std::fs::write(&path, b"not a mobi file at all").unwrap();
        let err = extract(&path).expect_err("garbage must not parse");
        assert!(err.to_string().contains("MOBI"), "error: {err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pagebreaks_split_chapters_and_plain_text_becomes_paragraphs() {
        let raw = "<html><body><h1>One</h1><p>first</p><mbp:pagebreak/><p>second</p></body></html>";
        let parts = split_pagebreaks(raw);
        assert_eq!(parts.len(), 2);
        assert!(parts[0].contains("first"));
        assert!(parts[1].contains("second"));
        let html = plain_to_html("para one\nline two\n\npara two");
        assert!(html.contains("<p>para one<br>line two</p>"), "{html}");
        assert!(html.contains("<p>para two</p>"), "{html}");
    }
}
