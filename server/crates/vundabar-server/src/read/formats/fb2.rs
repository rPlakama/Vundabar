//! FictionBook 2 (FB2) reflowable adapter.
//!
//! `description/title-info` supplies metadata (`book-title`, authors, `lang`,
//! `date`, `annotation`, `genre`, `coverpage`); `body` sections become
//! chapters (`title` → chapter title, `<p>` → paragraphs, inline `<emphasis>`,
//! `<strong>`, `<strikethrough>`, `<sub>`, `<sup>`, `<code>`, `<a>`, `<image>`,
//! `<empty-line/>`). Inline `<image l:href="#id"/>` and the cover page resolve
//! against `<binary id="...">` base64 payloads, which are stored as resources
//! and rewritten to same-origin `/api/v1/read/works/{id}/resources/{id}` URLs.

use std::io::Read;
use std::path::Path;

const MAX_FB2_BYTES: u64 = 64 * 1024 * 1024;

use base64::Engine as _;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use vundabar_metadata::{is_raster_image_mime, sniff_image_mime};

use super::reflowable::{
    ExtractError, ExtractedBook, ExtractedChapter, ExtractedCover, ExtractedResource, collapse_ws,
    parse_year, sanitize_chapter, title_from_stem,
};
use super::urlpath::percent_encode_path;
use super::xml::{attr_ci, attrs_map, local_name, push_html_event, push_plain_event};

#[derive(Debug, Default)]
struct ChapterBuilder {
    chapters: Vec<(String, String)>,
    current: Option<(String, String)>,
}

impl ChapterBuilder {
    fn ensure(&mut self) {
        if self.current.is_none() {
            self.current = Some((String::new(), String::new()));
        }
    }

    fn html_mut(&mut self) -> Option<&mut String> {
        self.ensure();
        self.current.as_mut().map(|(_, html)| html)
    }

    fn push_html(&mut self, fragment: &str) {
        if let Some(html) = self.html_mut() {
            html.push_str(fragment);
        }
    }

    fn set_title(&mut self, title: &str) {
        self.ensure();
        if let Some((current_title, _)) = &mut self.current
            && current_title.is_empty()
        {
            *current_title = title.to_owned();
        }
    }

    fn finish(&mut self) {
        if let Some((title, html)) = self.current.take()
            && (!html.trim().is_empty() || !title.is_empty())
        {
            self.chapters.push((title, html));
        }
    }
}

#[derive(Default)]
struct Fb2State {
    in_title_info: bool,
    in_annotation: bool,
    in_coverpage: bool,
    in_author: bool,
    in_body: bool,
    in_binary: bool,
    section_depth: usize,
    title_scope: Option<u8>,
    collecting_title: bool,
    overlay_title: String,
    overlay_buf: String,
    meta_capture: Option<(String, String)>,
    date_attr: String,
    author_parts: Vec<String>,
    binary_id: String,
    binary_mime: String,
    binary_buf: String,
    cover_href: Option<String>,
    // Metadata
    title: Option<String>,
    authors: Vec<String>,
    language: Option<String>,
    year: Option<i32>,
    overview: Option<String>,
    tags: Vec<String>,
    /// `[sequence name="…" number="…"]` declared in `[title-info]`.
    series: Option<String>,
    series_index: Option<f64>,
    // Body
    builder: ChapterBuilder,
    inline: Vec<&'static str>,
    // Binaries
    resources: Vec<ExtractedResource>,
}

fn reset_binary(state: &mut Fb2State) {
    state.binary_id.clear();
    state.binary_mime.clear();
    state.binary_buf.clear();
}

fn flush_meta(state: &mut Fb2State, tag: &str, value: &str) {
    let value = value.trim();
    match tag {
        "book-title" => {
            if !value.is_empty() {
                state.title = Some(value.to_owned());
            }
        }
        "first-name" | "middle-name" | "last-name" | "nickname" => {
            if !value.is_empty() {
                state.author_parts.push(value.to_owned());
            }
        }
        "genre" => {
            if !value.is_empty() && !state.tags.iter().any(|existing| existing == value) {
                state.tags.push(value.to_owned());
            }
        }
        "lang" => {
            if !value.is_empty() {
                state.language = Some(value.to_owned());
            }
        }
        "date" if state.year.is_none() => {
            state.year = parse_year(value).or_else(|| parse_year(&state.date_attr));
        }
        _ => {}
    }
}

fn handle_metadata_start(state: &mut Fb2State, element: &BytesStart<'_>, empty: bool) {
    let name = local_name(element.name().as_ref()).to_ascii_lowercase();
    let attrs = attrs_map(element);
    if name == "sequence" && state.in_title_info && !state.in_annotation {
        if state.series.is_none()
            && let Some(series) = attr_ci(&attrs, "name")
                .map(|value| collapse_ws(&value))
                .filter(|value| !value.is_empty())
        {
            state.series = Some(series);
        }
        if state.series_index.is_none()
            && let Some(number) = attr_ci(&attrs, "number")
            && let Ok(value) = number.trim().replace(',', ".").parse::<f64>()
            && value.is_finite()
            && value >= 0.0
        {
            state.series_index = Some(value);
        }
        if empty {
            return;
        }
    }
    if name == "image" && state.in_coverpage {
        if let Some(href) = attr_ci(&attrs, "href") {
            let trimmed = href.trim();
            if !trimmed.is_empty() {
                state.cover_href = Some(trimmed.trim_start_matches('#').to_owned());
            }
        }
        return;
    }
    if empty {
        return;
    }
    match name.as_str() {
        "title-info" => state.in_title_info = true,
        "annotation" => {
            state.in_annotation = true;
            state.overlay_buf.clear();
        }
        "coverpage" => state.in_coverpage = true,
        "author" if state.in_title_info => {
            state.in_author = true;
            state.author_parts.clear();
        }
        "book-title" | "first-name" | "middle-name" | "last-name" | "nickname" | "genre"
        | "lang" | "date"
            if state.in_title_info && !state.in_annotation =>
        {
            if name == "date" {
                state.date_attr = attr_ci(&attrs, "value").unwrap_or_default();
            }
            state.meta_capture = Some((name, String::new()));
        }
        _ => {}
    }
}

fn handle_metadata_end(state: &mut Fb2State, name: &str) {
    match name {
        "title-info" => state.in_title_info = false,
        "annotation" => {
            state.in_annotation = false;
            let text = collapse_ws(&state.overlay_buf);
            if !text.is_empty() && state.overview.is_none() {
                state.overview = Some(text);
            }
        }
        "coverpage" => state.in_coverpage = false,
        "author" if state.in_title_info => {
            state.in_author = false;
            let joined = collapse_ws(&state.author_parts.join(" "));
            if !joined.is_empty() && !state.authors.iter().any(|existing| existing == &joined) {
                state.authors.push(joined);
            }
            state.author_parts.clear();
        }
        other => {
            if let Some((tag, value)) = state.meta_capture.take() {
                if tag == other {
                    flush_meta(state, &tag, &value);
                } else {
                    state.meta_capture = Some((tag, value));
                }
            }
        }
    }
}

fn image_tag(work_id: i64, href: &str) -> Option<String> {
    let trimmed = href.trim();
    let id = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if id.is_empty() {
        return None;
    }
    Some(format!(
        "<img src=\"/api/v1/read/works/{work_id}/resources/{}\" alt=\"\">",
        percent_encode_path(id)
    ))
}

fn close_tag(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "p" => "p",
        "emphasis" => "em",
        "strong" => "strong",
        "strikethrough" => "s",
        "sub" => "sub",
        "sup" => "sup",
        "code" => "code",
        "a" => "a",
        "cite" | "epigraph" => "blockquote",
        _ => return None,
    })
}

fn open_tag(state: &mut Fb2State, work_id: i64, element: &BytesStart<'_>, name: &str) {
    let attrs = attrs_map(element);
    match name {
        "p" | "v" => {
            state.builder.push_html("<p>");
            state.inline.push("p");
        }
        "emphasis" => {
            state.builder.push_html("<em>");
            state.inline.push("em");
        }
        "strong" => {
            state.builder.push_html("<strong>");
            state.inline.push("strong");
        }
        "strikethrough" => {
            state.builder.push_html("<s>");
            state.inline.push("s");
        }
        "sub" => {
            state.builder.push_html("<sub>");
            state.inline.push("sub");
        }
        "sup" => {
            state.builder.push_html("<sup>");
            state.inline.push("sup");
        }
        "code" => {
            state.builder.push_html("<code>");
            state.inline.push("code");
        }
        "cite" | "epigraph" => {
            state.builder.push_html("<blockquote>");
            state.inline.push("blockquote");
        }
        "a" => {
            if let Some(href) = attr_ci(&attrs, "href") {
                let trimmed = href.trim();
                let lower = trimmed.to_ascii_lowercase();
                if lower.starts_with("http://")
                    || lower.starts_with("https://")
                    || lower.starts_with("mailto:")
                {
                    state.builder.push_html(&format!(
                        "<a href=\"{}\">",
                        super::sanitize::html_escape(trimmed)
                    ));
                    state.inline.push("a");
                }
            }
        }
        "image" => {
            if let Some(href) = attr_ci(&attrs, "href")
                && let Some(tag) = image_tag(work_id, &href)
            {
                state.builder.push_html(&tag);
            }
        }
        "empty-line" | "br" => state.builder.push_html("<br>"),
        _ => {}
    }
}

fn handle_body_start(state: &mut Fb2State, work_id: i64, element: &BytesStart<'_>, empty: bool) {
    let name = local_name(element.name().as_ref()).to_ascii_lowercase();
    if empty {
        if state.title_scope.is_none() {
            open_tag(state, work_id, element, &name);
        }
        return;
    }
    match name.as_str() {
        "body" => {
            state.in_body = true;
            state.section_depth = 0;
            state.builder.finish();
            state.inline.clear();
        }
        "title" => {
            state.collecting_title = true;
            state.overlay_title.clear();
            state.title_scope = Some(match state.section_depth {
                0 => 0,
                1 => 1,
                _ => 2,
            });
        }
        "section" => {
            state.section_depth += 1;
            if state.section_depth == 1 {
                state.builder.finish();
                state.inline.clear();
            }
        }
        _ => {
            if state.title_scope.is_none() {
                open_tag(state, work_id, element, &name);
            }
        }
    }
}

fn handle_body_end(state: &mut Fb2State, name: &str) {
    if state.collecting_title {
        if name == "title" {
            state.collecting_title = false;
            let title = collapse_ws(&state.overlay_title);
            match state.title_scope.take() {
                Some(0) => {}
                Some(1) => state.builder.set_title(&title),
                Some(2) if !title.is_empty() => {
                    state.builder.push_html(&format!(
                        "<h3>{}</h3>",
                        super::sanitize::html_escape(&title)
                    ));
                }
                _ => {}
            }
        }
        return;
    }
    match name {
        "p" | "emphasis" | "strong" | "strikethrough" | "sub" | "sup" | "code" | "a" | "cite"
        | "epigraph" | "v" => {
            if let Some(close) = close_tag(name)
                && state.inline.last() == Some(&close)
            {
                state.inline.pop();
                state.builder.push_html(&format!("</{close}>"));
            }
        }
        "section" => {
            state.section_depth = state.section_depth.saturating_sub(1);
            if state.section_depth == 0 {
                state.builder.finish();
                state.inline.clear();
            }
        }
        "body" => {
            state.builder.finish();
            state.inline.clear();
            state.in_body = false;
            state.section_depth = 0;
        }
        _ => {}
    }
}

fn finish_binary(state: &mut Fb2State) {
    let id = state.binary_id.trim().to_owned();
    if id.is_empty() {
        reset_binary(state);
        return;
    }
    let cleaned: String = state
        .binary_buf
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(cleaned.as_bytes())
        && !bytes.is_empty()
    {
        let mime = if state.binary_mime.trim().is_empty() {
            "application/octet-stream".to_owned()
        } else {
            state.binary_mime.trim().to_ascii_lowercase()
        };
        let href = id.clone();
        if !state.resources.iter().any(|res| res.href == href) {
            state
                .resources
                .push(ExtractedResource { href, mime, bytes });
        }
    }
    reset_binary(state);
}

fn read_bounded(path: &Path) -> Result<Vec<u8>, ExtractError> {
    let meta = std::fs::metadata(path).map_err(|err| ExtractError(format!("read FB2: {err}")))?;
    if meta.len() > MAX_FB2_BYTES {
        return Err(ExtractError(format!(
            "FB2 file exceeds {} MiB limit",
            MAX_FB2_BYTES / (1024 * 1024)
        )));
    }
    let file = std::fs::File::open(path).map_err(|err| ExtractError(format!("read FB2: {err}")))?;
    let mut bytes = Vec::new();
    file.take(MAX_FB2_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| ExtractError(format!("read FB2: {err}")))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_FB2_BYTES {
        return Err(ExtractError(format!(
            "FB2 file exceeds {} MiB limit",
            MAX_FB2_BYTES / (1024 * 1024)
        )));
    }
    Ok(bytes)
}

/// Extract an FB2 file.
pub fn extract(path: &Path, work_id: i64) -> Result<ExtractedBook, ExtractError> {
    let bytes = read_bounded(path)?;
    let markup = super::xml::decode_markup(&bytes);
    let mut state = Fb2State::default();
    let mut reader = Reader::from_str(&markup);
    let mut stopped = false;
    loop {
        if stopped {
            break;
        }
        let event = reader
            .read_event()
            .map_err(|err| ExtractError(format!("invalid FB2 XML: {err}")))?;
        match &event {
            Event::Start(element) => {
                let name = local_name(element.name().as_ref()).to_ascii_lowercase();
                if name == "binary" {
                    state.in_binary = true;
                    let attrs = attrs_map(element);
                    state.binary_id = attr_ci(&attrs, "id").unwrap_or_default();
                    state.binary_mime = attr_ci(&attrs, "content-type").unwrap_or_default();
                    state.binary_buf.clear();
                } else if state.in_binary {
                    // Ignore nested tags inside base64 payloads.
                } else if name == "body" || state.in_body {
                    // The `<body>` start itself must enter body mode before the
                    // metadata branch can swallow it.
                    handle_body_start(&mut state, work_id, element, false);
                } else {
                    handle_metadata_start(&mut state, element, false);
                }
            }
            Event::Empty(element) => {
                if state.in_binary {
                    // ignore
                } else if state.in_body {
                    handle_body_start(&mut state, work_id, element, true);
                } else {
                    handle_metadata_start(&mut state, element, true);
                }
            }
            Event::End(end) => {
                let name = local_name(end.name().as_ref()).to_ascii_lowercase();
                if name == "binary" && state.in_binary {
                    finish_binary(&mut state);
                    state.in_binary = false;
                } else if state.in_binary {
                    // nested end tag inside binary
                } else if state.in_body {
                    handle_body_end(&mut state, &name);
                } else {
                    handle_metadata_end(&mut state, &name);
                }
            }
            Event::Text(text) => {
                if state.in_binary {
                    state.binary_buf.push_str(&text.xml10_content());
                } else if state.in_body {
                    if state.collecting_title {
                        push_plain_event(&event, &mut state.overlay_title);
                    } else if let Some(html) = state.builder.html_mut() {
                        push_html_event(&event, html);
                    }
                } else if state.in_annotation {
                    push_plain_event(&event, &mut state.overlay_buf);
                } else if let Some((_, buffer)) = &mut state.meta_capture {
                    push_plain_event(&event, buffer);
                }
            }
            Event::CData(data) => {
                if state.in_binary {
                    state.binary_buf.push_str(&data.xml10_content());
                } else if state.in_body {
                    if state.collecting_title {
                        state.overlay_title.push_str(&data.xml10_content());
                    } else if let Some(html) = state.builder.html_mut() {
                        html.push_str(&super::sanitize::html_escape(&data.xml10_content()));
                    }
                } else if state.in_annotation {
                    state.overlay_buf.push_str(&data.xml10_content());
                } else if let Some((_, buffer)) = &mut state.meta_capture {
                    buffer.push_str(&data.xml10_content());
                }
            }
            Event::GeneralRef(reference) => {
                let name = reference.xml10_content();
                if state.in_body && state.collecting_title {
                    if let Some(ch) = super::xml::resolve_reference(&name) {
                        state.overlay_title.push(ch);
                    }
                } else if state.in_body {
                    if let Some(ch) = super::xml::resolve_reference(&name)
                        && let Some(html) = state.builder.html_mut()
                    {
                        let mut buffer = [0u8; 4];
                        html.push_str(&super::sanitize::html_escape(ch.encode_utf8(&mut buffer)));
                    }
                } else if !state.in_binary
                    && let Some(ch) = super::xml::resolve_reference(&name)
                {
                    if state.in_annotation {
                        state.overlay_buf.push(ch);
                    } else if let Some((_, buffer)) = &mut state.meta_capture {
                        buffer.push(ch);
                    }
                }
            }
            Event::Eof => stopped = true,
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) | Event::DocType(_) => {}
        }
    }
    state.builder.finish();

    let mut chapters: Vec<ExtractedChapter> = Vec::new();
    for (index, (title, raw_html)) in state.builder.chapters.iter().enumerate() {
        let html = sanitize_chapter(raw_html, None);
        if html.trim().is_empty() && title.trim().is_empty() {
            continue;
        }
        let chapter_title = if title.trim().is_empty() {
            format!("Chapter {}", index + 1)
        } else {
            title.trim().to_owned()
        };
        chapters.push(ExtractedChapter {
            title: chapter_title,
            word_count: super::sanitize::count_words(&html),
            html,
        });
    }
    if chapters.is_empty() {
        return Err(ExtractError("FB2 has no readable body content".to_owned()));
    }

    // Embedded cover page image resolved against the decoded binaries.
    let cover = state.cover_href.as_deref().and_then(|id| {
        let resource = state.resources.iter().find(|res| res.href == id)?;
        let sniffed = sniff_image_mime(&resource.bytes)?;
        if !is_raster_image_mime(sniffed) {
            return None;
        }
        Some(ExtractedCover {
            bytes: resource.bytes.clone(),
            mime: sniffed.to_owned(),
            source: id.to_owned(),
        })
    });

    let fallback_title = title_from_stem(path);
    Ok(ExtractedBook {
        title: state.title.or(Some(fallback_title)),
        authors: state.authors,
        language: state.language,
        year: state.year,
        overview: state.overview,
        tags: state.tags,
        publisher: None,
        series: state.series,
        series_index: state.series_index,
        cover,
        chapters,
        resources: state.resources,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    fn fixture() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join("tests/fixtures/read-library/novels/Annotated Tale.fb2")
    }

    #[test]
    fn fixture_fb2_extracts_metadata_and_two_sections() {
        let book = extract(&fixture(), 9).expect("fb2 extract");
        assert_eq!(book.title.as_deref(), Some("Annotated Tale"));
        assert_eq!(book.authors, vec!["Nora Novelist".to_owned()]);
        assert_eq!(book.language.as_deref(), Some("en"));
        assert_eq!(book.year, Some(2022));
        assert_eq!(book.tags, vec!["prose_classic".to_owned()]);
        assert!(
            book.overview
                .as_deref()
                .is_some_and(|text| text.contains("FictionBook adapter")),
            "overview: {:?}",
            book.overview
        );
        assert_eq!(book.chapters.len(), 2);
        assert_eq!(book.chapters[0].title, "Chapter 1");
        assert_eq!(book.chapters[1].title, "Chapter 2");
        assert!(
            book.chapters[0]
                .html
                .contains("<p>The archivist found the notebook"),
            "{:?}",
            book.chapters[0].html
        );
        assert!(!book.chapters[0].html.contains("café")); // chapter 2 carries the café text
        assert!(
            book.chapters[1].html.contains("café"),
            "{:?}",
            book.chapters[1].html
        );
        assert!(book.chapters[0].word_count > 20);
        assert!(book.cover.is_none(), "fixture carries no binary cover");
        assert!(book.resources.is_empty());
    }

    #[test]
    fn embedded_cover_and_inline_image_resolve_to_resources() {
        let dir = std::env::temp_dir().join(format!(
            "vb-fb2-{}-{}",
            std::process::id(),
            crate::db::now_ms()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("inline.fb2");
        let png = b"\x89PNG\r\n\x1a\nfake-cover-bytes";
        let encoded = base64::engine::general_purpose::STANDARD.encode(png);
        let xml = format!(
            r##"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
  <description><title-info>
    <author><first-name>Ada</first-name><last-name>Lovelace</last-name></author>
    <book-title>Inline Book</book-title>
    <coverpage><image l:href="#cover.png"/></coverpage>
    <lang>en</lang>
  </title-info></description>
  <body>
    <section><title><p>First</p></title>
      <p>Hello <emphasis>italic</emphasis> and <strong>bold</strong> and <a l:href="https://example.com">link</a>.</p>
      <image l:href="#pic.png"/>
    </section>
  </body>
  <binary id="cover.png" content-type="image/png">{encoded}</binary>
  <binary id="pic.png" content-type="image/png">{encoded}</binary>
</FictionBook>"##
        );
        std::fs::write(&path, xml).unwrap();
        let book = extract(&path, 12).expect("fb2 extract");
        assert_eq!(book.title.as_deref(), Some("Inline Book"));
        assert_eq!(book.authors, vec!["Ada Lovelace".to_owned()]);
        assert_eq!(book.chapters.len(), 1);
        assert_eq!(book.chapters[0].title, "First");
        let html = &book.chapters[0].html;
        assert!(html.contains("<em>italic</em>"), "{html}");
        assert!(html.contains("<strong>bold</strong>"), "{html}");
        assert!(html.contains("href=\"https://example.com\""), "{html}");
        assert!(
            html.contains("src=\"/api/v1/read/works/12/resources/pic.png\""),
            "{html}"
        );
        assert_eq!(book.resources.len(), 2);
        let cover = book.cover.expect("cover");
        assert_eq!(cover.mime, "image/png");
        assert_eq!(cover.source, "cover.png");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
