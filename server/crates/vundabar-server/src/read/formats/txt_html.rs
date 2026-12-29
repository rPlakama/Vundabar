//! Raw HTML and plain-text reflowable adapters.
//!
//! * HTML: body inner HTML is sanitized with `ammonia` (script/handlers/
//!   `javascript:` stripped, external images dropped), `<title>`/`lang`/
//!   `<meta name="author"|"description"|"keywords">` feed work metadata.
//! * TXT: charset detected with `chardetng`/`encoding_rs`; text is split on
//!   blank lines into paragraphs, on section markers (`Chapter 1`, `Part II`,
//!   `# Heading`, ...) into chapters, or else the leading title line becomes
//!   the single chapter title. Paragraphs become `<p>` blocks with `<br/>` for
//!   soft line breaks.

use std::io::Read;
use std::path::Path;

const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

fn read_bounded(path: &Path, label: &str) -> Result<Vec<u8>, ExtractError> {
    let meta =
        std::fs::metadata(path).map_err(|err| ExtractError(format!("read {label}: {err}")))?;
    if meta.len() > MAX_SOURCE_BYTES {
        return Err(ExtractError(format!(
            "{label} file exceeds {} MiB limit",
            MAX_SOURCE_BYTES / (1024 * 1024)
        )));
    }
    let file =
        std::fs::File::open(path).map_err(|err| ExtractError(format!("read {label}: {err}")))?;
    let mut bytes = Vec::new();
    file.take(MAX_SOURCE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| ExtractError(format!("read {label}: {err}")))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_SOURCE_BYTES {
        return Err(ExtractError(format!(
            "{label} file exceeds {} MiB limit",
            MAX_SOURCE_BYTES / (1024 * 1024)
        )));
    }
    Ok(bytes)
}

use super::reflowable::{
    ExtractError, ExtractedBook, ExtractedChapter, chapter_from_html, clean_overview,
    element_text_by_tag, sanitize_chapter, title_from_stem,
};
use super::sanitize::{extract_html_body, html_escape, html_to_text};
use super::xml::{decode_markup, decode_text};

/// Look up an attribute inside a single tag string (case-insensitive name).
fn attr_in_tag(lower_tag: &str, original_tag: &str, attribute: &str) -> Option<String> {
    let needle = format!("{attribute}=");
    let bytes = lower_tag.as_bytes();
    let mut search = 0;
    while let Some(relative) = lower_tag[search..].find(&needle) {
        let position = search + relative;
        let previous_ok = position == 0
            || (!bytes[position - 1].is_ascii_alphanumeric()
                && bytes[position - 1] != b'-'
                && bytes[position - 1] != b'_');
        if !previous_ok {
            search = position + needle.len();
            continue;
        }
        let value_start = position + needle.len();
        let after = original_tag.get(value_start..)?.trim_start();
        let quote = after.chars().next()?;
        if quote == '"' || quote == '\'' {
            let rest = &after[1..];
            let end = rest.find(quote)?;
            return Some(rest[..end].to_owned());
        }
        let end = after
            .find(|ch: char| ch.is_whitespace() || ch == '>' || ch == '/')
            .unwrap_or(after.len());
        return Some(after[..end].to_owned());
    }
    None
}

/// Find a `<meta name="..." content="...">` value (case-insensitive).
fn meta_content(markup: &str, name: &str) -> Option<String> {
    let lower = markup.to_ascii_lowercase();
    let mut index = 0;
    while let Some(relative) = lower[index..].find("<meta") {
        let start = index + relative;
        let Some(end_rel) = lower[start..].find('>') else {
            break;
        };
        let lower_tag = &lower[start..start + end_rel];
        let original_tag = &markup[start..start + end_rel];
        if attr_in_tag(lower_tag, original_tag, "name")
            .is_some_and(|value| value.eq_ignore_ascii_case(name))
            && let Some(content) = attr_in_tag(lower_tag, original_tag, "content")
        {
            return Some(content);
        }
        index = start + end_rel + 1;
    }
    None
}

fn html_language(markup: &str) -> Option<String> {
    let lower = markup.to_ascii_lowercase();
    let start = lower.find("<html")?;
    let end = lower[start..].find('>')? + start;
    let lower_tag = &lower[start..end];
    let original_tag = &markup[start..end];
    attr_in_tag(lower_tag, original_tag, "lang")
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// Extract a raw `.html` file.
pub fn extract_html(path: &Path) -> Result<ExtractedBook, ExtractError> {
    let bytes = read_bounded(path, "HTML")?;
    let markup = decode_markup(&bytes);
    let body = extract_html_body(&markup);
    let html = sanitize_chapter(body, None);
    let stem = title_from_stem(path);
    let tag_title = element_text_by_tag(&markup, "title").filter(|title| !title.is_empty());
    let chapter_title = tag_title.clone().unwrap_or_else(|| stem.clone());
    let language = html_language(&markup);
    let author = meta_content(&markup, "author")
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let overview = meta_content(&markup, "description").and_then(|value| clean_overview(&value));
    let tags: Vec<String> = meta_content(&markup, "keywords")
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let chapter = chapter_from_html(chapter_title, html);
    Ok(ExtractedBook {
        title: Some(tag_title.unwrap_or(stem)),
        authors: author.into_iter().collect(),
        language,
        year: None,
        overview,
        tags,
        publisher: None,
        series: None,
        series_index: None,
        cover: None,
        chapters: vec![chapter],
        resources: Vec::new(),
    })
}

/// Split normalized text into blank-line-separated paragraph blocks.
fn paragraph_blocks(text: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                blocks.push(current.join("\n"));
                current.clear();
            }
        } else {
            current.push(line.trim_end());
        }
    }
    if !current.is_empty() {
        blocks.push(current.join("\n"));
    }
    blocks
}

const SECTION_WORDS: &[&str] = &[
    "chapter",
    "ch.",
    "part",
    "prologue",
    "epilogue",
    "interlude",
    "section",
    "book",
    "volume",
];

/// If a paragraph block is a section heading (`Chapter 1`, `Part II`,
/// `# Heading`, ...) return its clean title.
fn section_marker_title(block: &str) -> Option<String> {
    if block.lines().count() != 1 {
        return None;
    }
    let trimmed = block.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 80 {
        return None;
    }
    let stripped = trimmed.trim_start_matches('#').trim();
    if stripped.is_empty() {
        return None;
    }
    if trimmed.starts_with('#') {
        return Some(stripped.to_owned());
    }
    let lower = stripped.to_ascii_lowercase();
    for word in SECTION_WORDS {
        if let Some(rest) = lower.strip_prefix(word) {
            let boundary_ok = rest.is_empty()
                || !rest
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_alphanumeric() || ch == '.');
            if boundary_ok {
                return Some(stripped.to_owned());
            }
        }
    }
    None
}

/// Render paragraph blocks to sanitized HTML (`<p>` per block, `<br/>` for
/// soft line breaks). The text is escaped before markup is added.
fn blocks_to_html(blocks: &[String]) -> String {
    let mut out = String::new();
    for block in blocks {
        out.push_str("<p>");
        for (index, line) in block.lines().enumerate() {
            if index > 0 {
                out.push_str("<br>");
            }
            out.push_str(&html_escape(line.trim()));
        }
        out.push_str("</p>");
    }
    sanitize_chapter(&out, None)
}

/// Extract a plain-text file.
pub fn extract_txt(path: &Path) -> Result<ExtractedBook, ExtractError> {
    let bytes = read_bounded(path, "TXT")?;
    let decoded = decode_text(&bytes);
    let stem = title_from_stem(path);
    let normalized = decoded
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let normalized = normalized.trim();
    if normalized.is_empty() {
        return Ok(ExtractedBook {
            chapters: vec![chapter_from_html(stem, String::new())],
            ..ExtractedBook::default()
        });
    }
    let blocks = paragraph_blocks(normalized);

    let markers: Vec<usize> = blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| section_marker_title(block).is_some())
        .map(|(index, _)| index)
        .collect();

    let mut chapters: Vec<ExtractedChapter> = Vec::new();
    if !markers.is_empty() {
        let first_marker = markers[0];
        if first_marker > 0 {
            let preamble = blocks_to_html(&blocks[..first_marker]);
            chapters.push(chapter_from_html(stem.clone(), preamble));
        }
        for (position, marker) in markers.iter().enumerate() {
            let end = markers.get(position + 1).copied().unwrap_or(blocks.len());
            let title = section_marker_title(&blocks[*marker]).unwrap_or_else(|| stem.clone());
            let body = blocks_to_html(&blocks[marker + 1..end]);
            chapters.push(chapter_from_html(title, body));
        }
    } else {
        // Leading plain title line (short, no terminal punctuation) before the
        // first blank line becomes the chapter title when more paragraphs follow.
        let has_title_line = blocks.len() >= 2
            && blocks[0].lines().count() == 1
            && blocks[0].chars().count() <= 80
            && !blocks[0]
                .trim_end()
                .ends_with(['.', '!', '?', ':', ';', ',']);
        let (title, body_blocks) = if has_title_line {
            (blocks[0].trim().to_owned(), &blocks[1..])
        } else {
            (stem.clone(), &blocks[..])
        };
        let html = blocks_to_html(body_blocks);
        chapters.push(chapter_from_html(title, html));
    }

    Ok(ExtractedBook {
        title: None,
        chapters,
        ..ExtractedBook::default()
    })
}

/// Extract the plain text of a chapter (helper for tests and word counts).
#[must_use]
pub fn text_of(html: &str) -> String {
    html_to_text(html)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn section_markers_are_recognized() {
        assert_eq!(
            section_marker_title("Chapter 1").as_deref(),
            Some("Chapter 1")
        );
        assert_eq!(
            section_marker_title("Ch. 2: The Middle").as_deref(),
            Some("Ch. 2: The Middle")
        );
        assert_eq!(
            section_marker_title("# Prelude").as_deref(),
            Some("Prelude")
        );
        assert_eq!(
            section_marker_title("Prologue"),
            Some("Prologue".to_owned())
        );
        assert_eq!(section_marker_title("Chapter"), Some("Chapter".to_owned()));
        assert_eq!(section_marker_title("Chapters are long"), None);
        assert_eq!(
            section_marker_title("The lighthouse keeper had been gone."),
            None
        );
        assert_eq!(section_marker_title("Line one\nLine two"), None);
        assert_eq!(section_marker_title(&"x".repeat(120)), None);
    }

    #[test]
    fn leading_title_line_is_split_from_paragraphs() {
        let blocks =
            paragraph_blocks("The Standalone Story\n\nFirst paragraph.\n\nSecond paragraph.");
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0], "The Standalone Story");
        let html = blocks_to_html(&blocks[1..]);
        assert_eq!(html, "<p>First paragraph.</p><p>Second paragraph.</p>");
    }

    #[test]
    fn soft_line_breaks_become_br_and_text_is_escaped() {
        let blocks = vec!["line one\nline <two> & more".to_owned()];
        let html = blocks_to_html(&blocks);
        assert!(html.contains("<br>"), "{html}");
        assert!(html.contains("&lt;two&gt; &amp; more"), "{html}");
    }

    #[test]
    fn html_meta_helpers_parse_attributes() {
        let markup = r#"<html lang="en"><head><title>T</title><meta name="author" content="A. Writer"><meta name="keywords" content="one, two"></head></html>"#;
        assert_eq!(html_language(markup).as_deref(), Some("en"));
        assert_eq!(meta_content(markup, "author").as_deref(), Some("A. Writer"));
        assert_eq!(
            meta_content(markup, "keywords").as_deref(),
            Some("one, two")
        );
        assert_eq!(meta_content(markup, "missing"), None);
    }
}
