//! DOCX (OOXML WordprocessingML) reflowable adapter.
//!
//! Reads `word/document.xml` from the ZIP package; `<w:p>` paragraphs with
//! `Heading1`/`Heading2`/`Title` styles (or `outlineLvl`) split chapters, body
//! paragraphs become `<p>` blocks; `docProps/core.xml` supplies
//! title/creator/language/date/description/keywords.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::Event;

use super::reflowable::{
    ExtractError, ExtractedBook, collapse_ws, finalize_chapters, parse_year, title_from_stem,
};
use super::sanitize::html_escape;
use super::xml::{attr_ci, attrs_map, local_name, push_plain_event};

// ---------------------------------------------------------------------------
// DOCX
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct CoreMeta {
    title: Option<String>,
    author: Option<String>,
    language: Option<String>,
    year: Option<i32>,
    overview: Option<String>,
    tags: Vec<String>,
}

fn read_zip_text(path: &Path, entry_name: &str) -> Result<Option<String>, ExtractError> {
    let file = File::open(path).map_err(|err| ExtractError(format!("open DOCX: {err}")))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|err| ExtractError(format!("invalid DOCX archive: {err}")))?;
    let entry = match archive.by_name(entry_name) {
        Ok(entry) => entry,
        Err(_) => return Ok(None),
    };
    const MAX_DOCX_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
    let mut bytes = Vec::new();
    entry
        .take(MAX_DOCX_ENTRY_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| ExtractError(format!("read DOCX entry {entry_name}: {err}")))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_DOCX_ENTRY_BYTES {
        return Err(ExtractError(format!(
            "DOCX entry {entry_name} exceeds size limit"
        )));
    }
    Ok(Some(super::xml::decode_markup(&bytes)))
}

fn parse_core(xml: &str) -> CoreMeta {
    let mut meta = CoreMeta::default();
    let mut reader = Reader::from_str(xml);
    let mut current: Option<String> = None;
    let mut text = String::new();
    while let Ok(event) = reader.read_event() {
        match &event {
            Event::Start(element) => {
                let name = local_name(element.name().as_ref()).to_ascii_lowercase();
                if matches!(
                    name.as_str(),
                    "title"
                        | "creator"
                        | "language"
                        | "created"
                        | "modified"
                        | "description"
                        | "keywords"
                        | "subject"
                ) {
                    current = Some(name);
                    text.clear();
                }
            }
            Event::Empty(_) => {}
            Event::Eof => break,
            Event::End(end) => {
                let name = local_name(end.name().as_ref()).to_ascii_lowercase();
                if current.as_deref() == Some(name.as_str()) {
                    let value = collapse_ws(&text);
                    if !value.is_empty() {
                        match name.as_str() {
                            "title" if meta.title.is_none() => meta.title = Some(value),
                            "creator" if meta.author.is_none() => meta.author = Some(value),
                            "language" if meta.language.is_none() => meta.language = Some(value),
                            "created" if meta.year.is_none() => meta.year = parse_year(&value),
                            "description" if meta.overview.is_none() => {
                                meta.overview = Some(value);
                            }
                            "keywords" | "subject" => {
                                for tag in value.split([',', ';']) {
                                    let tag = tag.trim();
                                    if !tag.is_empty()
                                        && !meta.tags.iter().any(|existing| existing == tag)
                                    {
                                        meta.tags.push(tag.to_owned());
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    current = None;
                    text.clear();
                }
            }
            _ => {
                if current.is_some() {
                    push_plain_event(&event, &mut text);
                }
            }
        }
    }
    meta
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DocBlock {
    Heading(u8, String),
    Paragraph(String),
}

fn docx_heading_level(style: Option<&str>, outline: Option<u8>) -> Option<u8> {
    if let Some(style) = style {
        let lower = style.to_ascii_lowercase();
        if lower.starts_with("heading") {
            let digits: String = lower.chars().filter(char::is_ascii_digit).collect();
            let level = digits.parse::<u8>().unwrap_or(1).clamp(1, 6);
            return Some(level);
        }
        if lower == "title" {
            return Some(1);
        }
    }
    outline.map(|level| level.saturating_add(1).clamp(1, 6))
}

fn parse_docx_body(xml: &str) -> Vec<DocBlock> {
    let mut blocks = Vec::new();
    let mut reader = Reader::from_str(xml);
    let mut in_para = false;
    let mut in_text = false;
    let mut para_text = String::new();
    let mut style: Option<String> = None;
    let mut outline: Option<u8> = None;
    while let Ok(event) = reader.read_event() {
        match &event {
            Event::Start(element) => {
                let name = local_name(element.name().as_ref()).to_ascii_lowercase();
                match name.as_str() {
                    "p" => {
                        in_para = true;
                        in_text = false;
                        para_text.clear();
                        style = None;
                        outline = None;
                    }
                    "pstyle" if in_para => {
                        let attrs = attrs_map(element);
                        style = attr_ci(&attrs, "val");
                    }
                    "outlinelvl" if in_para => {
                        let attrs = attrs_map(element);
                        outline =
                            attr_ci(&attrs, "val").and_then(|value| value.trim().parse().ok());
                    }
                    "t" if in_para => in_text = true,
                    _ => {}
                }
            }
            Event::Empty(element) => {
                let name = local_name(element.name().as_ref()).to_ascii_lowercase();
                if name == "pstyle" && in_para {
                    let attrs = attrs_map(element);
                    style = attr_ci(&attrs, "val");
                } else if name == "outlinelvl" && in_para {
                    let attrs = attrs_map(element);
                    outline = attr_ci(&attrs, "val").and_then(|value| value.trim().parse().ok());
                } else if in_para && matches!(name.as_str(), "tab" | "ptab") {
                    para_text.push(' ');
                } else if in_para && matches!(name.as_str(), "br" | "cr") {
                    para_text.push('\n');
                }
            }
            Event::End(end) => {
                let name = local_name(end.name().as_ref()).to_ascii_lowercase();
                match name.as_str() {
                    "t" => in_text = false,
                    "p" if in_para => {
                        in_para = false;
                        in_text = false;
                        let text = para_text.trim().to_owned();
                        if !text.is_empty() {
                            if let Some(level) = docx_heading_level(style.as_deref(), outline) {
                                blocks.push(DocBlock::Heading(level, text));
                            } else {
                                blocks.push(DocBlock::Paragraph(text));
                            }
                        }
                        para_text.clear();
                        style = None;
                        outline = None;
                    }
                    _ => {}
                }
            }
            Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {
                if in_para && in_text {
                    push_plain_event(&event, &mut para_text);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    blocks
}

fn blocks_to_chapters(blocks: &[DocBlock], fallback_title: &str) -> Vec<(String, String)> {
    let mut chapters: Vec<(String, String)> = Vec::new();
    let mut current_title = String::new();
    let mut current_html = String::new();
    for block in blocks {
        match block {
            DocBlock::Heading(level, text) => {
                if *level <= 2 {
                    if !current_html.trim().is_empty() {
                        chapters.push((current_title.clone(), current_html.clone()));
                        current_html.clear();
                        current_title.clear();
                    }
                    if current_title.is_empty() {
                        current_title = text.clone();
                    }
                    current_html.push_str(&format!("<h{level}>{}</h{level}>", html_escape(text)));
                } else {
                    current_html.push_str(&format!("<h3>{}</h3>", html_escape(text)));
                }
            }
            DocBlock::Paragraph(text) => {
                let escaped = html_escape(text).replace('\n', "<br>");
                current_html.push_str(&format!("<p>{escaped}</p>"));
            }
        }
    }
    if !current_html.trim().is_empty() {
        chapters.push((current_title, current_html));
    }
    // Chapter titles: first chapter falls back to the document title/stem.
    chapters
        .into_iter()
        .enumerate()
        .map(|(index, (title, html))| {
            let title = if title.trim().is_empty() {
                if index == 0 {
                    fallback_title.to_owned()
                } else {
                    format!("Chapter {}", index + 1)
                }
            } else {
                title
            };
            (title, html)
        })
        .collect()
}

/// Extract a `.docx` file.
pub fn extract_docx(path: &Path) -> Result<ExtractedBook, ExtractError> {
    let document = read_zip_text(path, "word/document.xml")?
        .ok_or_else(|| ExtractError("DOCX is missing word/document.xml".to_owned()))?;
    let core = match read_zip_text(path, "docProps/core.xml")? {
        Some(xml) => parse_core(&xml),
        None => CoreMeta::default(),
    };
    let blocks = parse_docx_body(&document);
    if blocks.is_empty() {
        return Err(ExtractError(
            "DOCX document has no readable paragraphs".to_owned(),
        ));
    }
    let first_heading = blocks.iter().find_map(|block| match block {
        DocBlock::Heading(_, text) => Some(text.clone()),
        DocBlock::Paragraph(_) => None,
    });
    let stem = title_from_stem(path);
    let doc_title = core
        .title
        .clone()
        .or_else(|| first_heading.clone())
        .unwrap_or_else(|| stem.clone());
    let raw_chapters = blocks_to_chapters(&blocks, &doc_title);
    let chapters = finalize_chapters(raw_chapters);
    if chapters.is_empty() {
        return Err(ExtractError(
            "DOCX document has no readable content".to_owned(),
        ));
    }
    Ok(ExtractedBook {
        title: Some(doc_title),
        authors: core.author.into_iter().collect(),
        language: core.language,
        year: core.year,
        overview: core.overview,
        tags: core.tags,
        publisher: None,
        series: None,
        series_index: None,
        cover: None,
        chapters,
        resources: Vec::new(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join("tests/fixtures/read-library/novels")
            .join(name)
    }

    #[test]
    fn docx_fixture_extracts_heading_and_paragraphs() {
        let book = extract_docx(&fixture("Sample Document.docx")).expect("docx extract");
        assert_eq!(book.title.as_deref(), Some("Sample Document"));
        assert_eq!(book.authors, vec!["Riley Writer".to_owned()]);
        assert_eq!(book.year, Some(2024));
        assert_eq!(book.chapters.len(), 1);
        assert_eq!(book.chapters[0].title, "Sample Document");
        let html = &book.chapters[0].html;
        assert!(html.contains("<h1>Sample Document</h1>"), "{html}");
        assert!(html.contains("<p>This is the first paragraph"), "{html}");
        assert!(
            html.contains("<p>The third paragraph closes the document"),
            "{html}"
        );
        assert_eq!(html.matches("<p>").count(), 3);
        assert!(book.chapters[0].word_count > 20);
    }

    #[test]
    fn docx_heading_levels() {
        assert_eq!(docx_heading_level(Some("Heading1"), None), Some(1));
        assert_eq!(docx_heading_level(Some("Heading 2"), None), Some(2));
        assert_eq!(docx_heading_level(Some("Title"), None), Some(1));
        assert_eq!(docx_heading_level(Some("Normal"), None), None);
        assert_eq!(docx_heading_level(None, Some(0)), Some(1));
        assert_eq!(docx_heading_level(None, Some(2)), Some(3));
    }
}
