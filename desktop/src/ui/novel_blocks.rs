//! Semantic block model and zero-dependency HTML parser for the Novel Reader.
//!
//! Mirrors the Android reader contract (`NovelBlocks.kt`) so content-anchored
//! progress (`block_idx`, `char_offset`), atomic full-page illustrations, and
//! deterministic pagination behave identically across Android and Desktop Linux.

/// Inline formatting span inside a text block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineSpan {
    Plain(String),
    Bold(String),
    Italic(String),
    BoldItalic(String),
    Code(String),
    Link { href: String, text: String },
}

impl InlineSpan {
    /// Raw text contributed by this span (concatenating all spans yields `block.text()`).
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Plain(s)
            | Self::Bold(s)
            | Self::Italic(s)
            | Self::BoldItalic(s)
            | Self::Code(s)
            | Self::Link { text: s, .. } => s,
        }
    }
}

/// Semantic block types extracted from a sanitized chapter HTML document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NovelBlock {
    Heading {
        level: u8,
        text: String,
        spans: Vec<InlineSpan>,
    },
    Paragraph {
        text: String,
        spans: Vec<InlineSpan>,
    },
    Quote {
        text: String,
        spans: Vec<InlineSpan>,
    },
    Preformatted {
        text: String,
    },
    Image {
        src: String,
        alt: String,
    },
    Divider,
    ListItem {
        text: String,
        spans: Vec<InlineSpan>,
        ordered: bool,
        number: usize,
    },
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
}

impl NovelBlock {
    /// Plain text backing character-offset slicing and search.
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Heading { text, .. }
            | Self::Paragraph { text, .. }
            | Self::Quote { text, .. }
            | Self::Preformatted { text }
            | Self::ListItem { text, .. } => text,
            Self::Image { alt, .. } => alt,
            Self::Divider | Self::Table { .. } => "",
        }
    }

    /// Inline spans when available (plain/preformatted fall back to empty slice).
    #[must_use]
    pub fn spans(&self) -> &[InlineSpan] {
        match self {
            Self::Heading { spans, .. }
            | Self::Paragraph { spans, .. }
            | Self::Quote { spans, .. }
            | Self::ListItem { spans, .. } => spans,
            Self::Preformatted { .. } | Self::Image { .. } | Self::Divider | Self::Table { .. } => {
                &[]
            }
        }
    }
}

/// Content-anchored reading position aligned with the Read Space wire contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NovelAnchor {
    pub block_idx: usize,
    pub char_offset: usize,
    pub page_idx: usize,
}

/// Horizontal slice of one block placed on a single paginated page.
///
/// Text blocks use character offsets (`start_char..end_char`) into `block.text()`.
/// An atomic illustration (`NovelBlock::Image`) uses sentinel `0..1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageSlice {
    pub block_index: usize,
    pub start_char: usize,
    pub end_char: usize,
}

impl PageSlice {
    #[must_use]
    pub fn len(self) -> usize {
        self.end_char.saturating_sub(self.start_char)
    }

    #[must_use]
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }
}

/// One composed reader page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NovelPage {
    pub slices: Vec<PageSlice>,
    pub start_block: usize,
    pub start_char: usize,
}

impl NovelPage {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slices.is_empty()
    }
}

/// Slice a string cleanly by Unicode scalar (`char`) indices.
#[must_use]
pub fn slice_chars(text: &str, start_char: usize, end_char: usize) -> &str {
    if start_char >= end_char {
        return "";
    }
    let mut start_byte = text.len();
    let mut end_byte = text.len();
    for (idx, (byte_idx, _)) in text.char_indices().enumerate() {
        if idx == start_char {
            start_byte = byte_idx;
        }
        if idx == end_char {
            end_byte = byte_idx;
            break;
        }
    }
    if start_byte >= end_byte {
        ""
    } else {
        &text[start_byte..end_byte]
    }
}

/// Resolve a relative EPUB/chapter image URL against the work resource endpoint.
#[must_use]
pub fn resolve_resource_url(raw_src: &str, resources_base: Option<&str>, work_id: i64) -> String {
    let src = raw_src.trim();
    if src.is_empty() {
        return String::new();
    }
    if src.starts_with('/') || src.starts_with("http://") || src.starts_with("https://") {
        return src.to_owned();
    }
    let cleaned = src.trim_start_matches("./");
    if let Some(base) = resources_base.filter(|b| !b.trim().is_empty()) {
        let base_trimmed = base.trim_end_matches('/');
        return format!("{base_trimmed}/{cleaned}");
    }
    format!("/api/v1/read/works/{work_id}/resources/{cleaned}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Paragraph,
    Heading(u8),
    Quote,
    Preformatted,
    ListItem { ordered: bool, number: usize },
}

#[derive(Debug, Default)]
struct StyleState {
    bold: usize,
    italic: usize,
    code: usize,
    link_href: Option<String>,
}

impl StyleState {
    fn wrap(&self, text: String) -> InlineSpan {
        if self.code > 0 {
            InlineSpan::Code(text)
        } else if let Some(ref href) = self.link_href {
            InlineSpan::Link {
                href: href.clone(),
                text,
            }
        } else if self.bold > 0 && self.italic > 0 {
            InlineSpan::BoldItalic(text)
        } else if self.bold > 0 {
            InlineSpan::Bold(text)
        } else if self.italic > 0 {
            InlineSpan::Italic(text)
        } else {
            InlineSpan::Plain(text)
        }
    }
}

struct Parser {
    blocks: Vec<NovelBlock>,
    work_id: i64,
    resources_base: Option<String>,
    current_kind: Option<BlockKind>,
    current_spans: Vec<InlineSpan>,
    buf: String,
    style: StyleState,
    in_skip: Option<String>,
    list_stack: Vec<(bool, usize)>,
    in_table: bool,
    table_headers: Vec<String>,
    table_rows: Vec<Vec<String>>,
    table_row: Vec<String>,
    in_cell: Option<bool>,
    cell_buf: String,
}

impl Parser {
    fn new(work_id: i64, resources_base: Option<&str>) -> Self {
        Self {
            blocks: Vec::new(),
            work_id,
            resources_base: resources_base.map(str::to_owned),
            current_kind: None,
            current_spans: Vec::new(),
            buf: String::new(),
            style: StyleState::default(),
            in_skip: None,
            list_stack: Vec::new(),
            in_table: false,
            table_headers: Vec::new(),
            table_rows: Vec::new(),
            table_row: Vec::new(),
            in_cell: None,
            cell_buf: String::new(),
        }
    }

    fn flush_span(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        let raw = std::mem::take(&mut self.buf);
        if self.in_cell.is_some() {
            self.cell_buf.push_str(&raw);
            return;
        }
        let text = if self.current_kind == Some(BlockKind::Preformatted) {
            decode_entities(&raw)
        } else {
            collapse_ws(&decode_entities(&raw))
        };
        if text.is_empty() {
            return;
        }
        // Avoid duplicating consecutive whitespace between adjacent spans.
        let normalized = if self.current_kind == Some(BlockKind::Preformatted) {
            text
        } else if self.current_spans.is_empty()
            || self
                .current_spans
                .last()
                .is_some_and(|s| s.text().ends_with(' '))
        {
            text.trim_start().to_owned()
        } else {
            text
        };
        if !normalized.is_empty() {
            let span = self.style.wrap(normalized);
            self.current_spans.push(span);
        }
    }

    fn flush_block(&mut self) {
        self.flush_span();
        let Some(kind) = self.current_kind.take() else {
            self.current_spans.clear();
            return;
        };
        let mut spans = std::mem::take(&mut self.current_spans);
        if kind != BlockKind::Preformatted
            && let Some(last) = spans.last_mut()
        {
            let trimmed = last.text().trim_end().to_owned();
            if trimmed.is_empty() {
                spans.pop();
            } else {
                replace_span_text(last, trimmed);
            }
        }
        let full_text: String = spans.iter().map(InlineSpan::text).collect();
        let non_empty = !full_text.trim().is_empty();
        if !non_empty {
            return;
        }
        let block = match kind {
            BlockKind::Heading(level) => NovelBlock::Heading {
                level,
                text: full_text,
                spans,
            },
            BlockKind::Paragraph => NovelBlock::Paragraph {
                text: full_text,
                spans,
            },
            BlockKind::Quote => NovelBlock::Quote {
                text: full_text,
                spans,
            },
            BlockKind::Preformatted => NovelBlock::Preformatted { text: full_text },
            BlockKind::ListItem { ordered, number } => NovelBlock::ListItem {
                text: full_text,
                spans,
                ordered,
                number,
            },
        };
        self.blocks.push(block);
    }

    fn flush_table(&mut self) {
        if !self.table_row.is_empty() {
            self.table_rows.push(std::mem::take(&mut self.table_row));
        }
        if !self.table_headers.is_empty() || !self.table_rows.is_empty() {
            self.blocks.push(NovelBlock::Table {
                headers: std::mem::take(&mut self.table_headers),
                rows: std::mem::take(&mut self.table_rows),
            });
        }
        self.in_table = false;
        self.in_cell = None;
        self.cell_buf.clear();
    }

    fn handle_tag(&mut self, raw_tag: &str) {
        let trimmed = raw_tag.trim();
        if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.starts_with('?') {
            return;
        }
        let is_close = trimmed.starts_with('/');
        let body = if is_close {
            trimmed.trim_start_matches('/').trim()
        } else {
            trimmed.trim_end_matches('/').trim()
        };
        let mut parts = body.split_whitespace();
        let name = parts.next().unwrap_or("").to_ascii_lowercase();
        if name.is_empty() {
            return;
        }

        if let Some(ref skip) = self.in_skip {
            if is_close && *skip == name {
                self.in_skip = None;
            }
            return;
        }

        if !is_close && matches!(name.as_str(), "script" | "style" | "head") {
            self.flush_span();
            self.in_skip = Some(name);
            return;
        }

        if self.in_table && !matches!(name.as_str(), "table") {
            self.handle_table_tag(&name, is_close);
            return;
        }

        match name.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let lvl = name[1..].parse::<u8>().unwrap_or(2).clamp(1, 6);
                if is_close {
                    self.flush_block();
                } else {
                    self.flush_block();
                    self.current_kind = Some(BlockKind::Heading(lvl));
                }
            }
            "p" | "section" | "article" => {
                if is_close {
                    self.flush_block();
                } else {
                    self.flush_block();
                    self.current_kind = Some(BlockKind::Paragraph);
                }
            }
            "div" => {
                self.flush_block();
            }
            "blockquote" => {
                if is_close {
                    self.flush_block();
                } else {
                    self.flush_block();
                    self.current_kind = Some(BlockKind::Quote);
                }
            }
            "pre" => {
                if is_close {
                    self.flush_block();
                } else {
                    self.flush_block();
                    self.current_kind = Some(BlockKind::Preformatted);
                }
            }
            "ul" => {
                if is_close {
                    self.flush_block();
                    let _ = self.list_stack.pop();
                } else {
                    self.flush_block();
                    self.list_stack.push((false, 0));
                }
            }
            "ol" => {
                if is_close {
                    self.flush_block();
                    let _ = self.list_stack.pop();
                } else {
                    self.flush_block();
                    self.list_stack.push((true, 0));
                }
            }
            "li" => {
                if is_close {
                    self.flush_block();
                } else {
                    self.flush_block();
                    let (ordered, number) = if let Some((ord, count)) = self.list_stack.last_mut() {
                        *count += 1;
                        (*ord, *count)
                    } else {
                        (false, 1)
                    };
                    self.current_kind = Some(BlockKind::ListItem { ordered, number });
                }
            }
            "hr" => {
                self.flush_block();
                self.blocks.push(NovelBlock::Divider);
            }
            "br" => {
                if self.current_kind == Some(BlockKind::Preformatted) {
                    self.buf.push('\n');
                } else {
                    self.flush_block();
                }
            }
            "img" if !is_close => {
                self.flush_block();
                let raw_src = extract_attr(body, "src").unwrap_or_default();
                let alt = extract_attr(body, "alt")
                    .map(|a| decode_entities(&a))
                    .unwrap_or_default();
                let resolved =
                    resolve_resource_url(&raw_src, self.resources_base.as_deref(), self.work_id);
                if !resolved.is_empty() {
                    self.blocks.push(NovelBlock::Image { src: resolved, alt });
                }
            }
            "table" => {
                if is_close {
                    self.flush_table();
                } else {
                    self.flush_block();
                    self.in_table = true;
                }
            }
            "strong" | "b" => {
                self.flush_span();
                if is_close {
                    self.style.bold = self.style.bold.saturating_sub(1);
                } else {
                    self.style.bold += 1;
                }
            }
            "em" | "i" => {
                self.flush_span();
                if is_close {
                    self.style.italic = self.style.italic.saturating_sub(1);
                } else {
                    self.style.italic += 1;
                }
            }
            "code" if self.current_kind != Some(BlockKind::Preformatted) => {
                self.flush_span();
                if is_close {
                    self.style.code = self.style.code.saturating_sub(1);
                } else {
                    self.style.code += 1;
                }
            }
            "a" => {
                self.flush_span();
                if is_close {
                    self.style.link_href = None;
                } else {
                    self.style.link_href = extract_attr(body, "href");
                }
            }
            _ => {}
        }
    }

    fn handle_table_tag(&mut self, name: &str, is_close: bool) {
        match name {
            "tr" if is_close => {
                if !self.table_row.is_empty() {
                    self.table_rows.push(std::mem::take(&mut self.table_row));
                }
            }
            "th" => {
                if is_close {
                    self.flush_span();
                    let val = collapse_ws(&decode_entities(&std::mem::take(&mut self.cell_buf)));
                    self.table_headers.push(val.trim().to_owned());
                    self.in_cell = None;
                } else {
                    self.cell_buf.clear();
                    self.in_cell = Some(true);
                }
            }
            "td" => {
                if is_close {
                    self.flush_span();
                    let val = collapse_ws(&decode_entities(&std::mem::take(&mut self.cell_buf)));
                    self.table_row.push(val.trim().to_owned());
                    self.in_cell = None;
                } else {
                    self.cell_buf.clear();
                    self.in_cell = Some(false);
                }
            }
            _ => {}
        }
    }

    fn push_text(&mut self, ch: char) {
        if self.in_skip.is_some() {
            return;
        }
        if self.current_kind.is_none() && self.in_cell.is_none() && !ch.is_whitespace() {
            self.current_kind = Some(BlockKind::Paragraph);
        }
        self.buf.push(ch);
    }
}

/// Parse sanitized chapter HTML into Android-compatible semantic [`NovelBlock`]s.
#[must_use]
pub fn parse_novel_html(html: &str, work_id: i64, resources_base: Option<&str>) -> Vec<NovelBlock> {
    let mut parser = Parser::new(work_id, resources_base);
    let mut in_tag = false;
    let mut tag_buf = String::new();

    for ch in html.chars() {
        match ch {
            '<' => {
                if in_tag {
                    parser.push_text('<');
                    tag_buf.clear();
                } else {
                    in_tag = true;
                    tag_buf.clear();
                }
            }
            '>' if in_tag => {
                in_tag = false;
                let tag = std::mem::take(&mut tag_buf);
                parser.handle_tag(&tag);
            }
            _ if in_tag => tag_buf.push(ch),
            _ => parser.push_text(ch),
        }
    }
    parser.flush_block();
    if parser.in_table {
        parser.flush_table();
    }
    parser.blocks
}

fn replace_span_text(span: &mut InlineSpan, text: String) {
    match span {
        InlineSpan::Plain(s)
        | InlineSpan::Bold(s)
        | InlineSpan::Italic(s)
        | InlineSpan::BoldItalic(s)
        | InlineSpan::Code(s)
        | InlineSpan::Link { text: s, .. } => *s = text,
    }
}

fn extract_attr(tag_body: &str, attr_name: &str) -> Option<String> {
    let lower = tag_body.to_ascii_lowercase();
    let needle = format!("{attr_name}=");
    let pos = lower.find(&needle)?;
    let rest = tag_body[pos + needle.len()..].trim_start();
    if let Some(after_quote) = rest.strip_prefix('"') {
        let end = after_quote.find('"')?;
        Some(after_quote[..end].to_owned())
    } else if let Some(after_quote) = rest.strip_prefix('\'') {
        let end = after_quote.find('\'')?;
        Some(after_quote[..end].to_owned())
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>')
            .unwrap_or(rest.len());
        Some(rest[..end].to_owned())
    }
}

fn collapse_ws(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_ws = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

/// Decode named and numeric HTML entities.
#[must_use]
pub fn decode_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';').filter(|i| *i <= 12) else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        if let Some(decoded) = resolve_entity(entity) {
            out.push_str(&decoded);
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn resolve_entity(entity: &str) -> Option<String> {
    if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        let code = u32::from_str_radix(hex, 16).ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    if let Some(dec) = entity.strip_prefix('#') {
        let code = dec.parse::<u32>().ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    let s = match entity {
        "nbsp" => " ",
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "rsquo" => "’",
        "lsquo" => "‘",
        "rdquo" => "”",
        "ldquo" => "“",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "…",
        _ => return None,
    };
    Some(s.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_inline_lists_quotes_images_tables_and_entities() {
        let html = r#"
            <style>body{color:red}</style>
            <h1>Chapter &ldquo;One&rdquo; &#x2014; Start</h1>
            <p>Hello <strong>bold <em>world</em></strong> &amp; <a href="https://ex.test">link</a>.</p>
            <blockquote>A wise quote.</blockquote>
            <hr/>
            <img src="images/plate1.jpg" alt="Plate 1 &amp; Sky"/>
            <ol><li>First</li><li>Second</li></ol>
            <pre>fn main() {}</pre>
            <table><tr><th>K</th><th>V</th></tr><tr><td>A</td><td>1</td></tr></table>
        "#;
        let blocks = parse_novel_html(html, 42, None);
        assert_eq!(blocks.len(), 9);
        assert!(matches!(
            &blocks[0],
            NovelBlock::Heading { level: 1, text, .. } if text == "Chapter “One” — Start"
        ));
        assert!(matches!(
            &blocks[1],
            NovelBlock::Paragraph { text, spans } if text == "Hello bold world & link." && spans.len() >= 4
        ));
        assert!(matches!(&blocks[2], NovelBlock::Quote { text, .. } if text == "A wise quote."));
        assert_eq!(blocks[3], NovelBlock::Divider);
        assert!(matches!(
            &blocks[4],
            NovelBlock::Image { src, alt }
                if src == "/api/v1/read/works/42/resources/images/plate1.jpg" && alt == "Plate 1 & Sky"
        ));
        assert!(matches!(
            &blocks[5],
            NovelBlock::ListItem { ordered: true, number: 1, text, .. } if text == "First"
        ));
        assert!(matches!(
            &blocks[6],
            NovelBlock::ListItem { ordered: true, number: 2, text, .. } if text == "Second"
        ));
        assert!(matches!(&blocks[7], NovelBlock::Preformatted { text } if text == "fn main() {}"));
        assert!(matches!(
            &blocks[8],
            NovelBlock::Table { headers, rows }
                if headers == &["K", "V"] && rows == &[vec!["A".to_owned(), "1".to_owned()]]
        ));
    }

    #[test]
    fn slice_chars_is_utf8_safe() {
        assert_eq!(slice_chars("日本語テスト", 1, 4), "本語テ");
        assert_eq!(slice_chars("abc", 5, 10), "");
    }
}
