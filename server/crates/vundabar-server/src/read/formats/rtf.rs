//! RTF reflowable adapter.
//!
//! A small control-word parser (font/color/stylesheet/info groups skipped,
//! `\par`/`\line`/`\tab`, `\b`/`\i`, `\fsN`, `\'hh` escapes) builds
//! paragraphs; larger-font (`\fs >= 28`) or fully bold paragraphs become
//! headings and split chapters. Inline bold/italic map to `<strong>`/`<em>`.

use std::path::Path;

use super::reflowable::{
    ExtractError, ExtractedBook, collapse_ws, finalize_chapters, title_from_stem,
};
use super::sanitize::html_escape;

// ---------------------------------------------------------------------------
// RTF
// ---------------------------------------------------------------------------

struct RtfParagraph {
    plain: String,
    html: String,
    /// Maximum `\fsN` (half-points) seen in the paragraph.
    max_fs: i32,
    bold_chars: usize,
    plain_chars: usize,
    bold: bool,
    italic: bool,
    strong_open: bool,
    em_open: bool,
}

impl RtfParagraph {
    fn new() -> Self {
        Self {
            plain: String::new(),
            html: String::new(),
            max_fs: 0,
            bold_chars: 0,
            plain_chars: 0,
            bold: false,
            italic: false,
            strong_open: false,
            em_open: false,
        }
    }

    fn sync_tags(&mut self) {
        if self.bold && !self.strong_open {
            self.html.push_str("<strong>");
            self.strong_open = true;
        } else if !self.bold && self.strong_open {
            self.html.push_str("</strong>");
            self.strong_open = false;
        }
        if self.italic && !self.em_open {
            self.html.push_str("<em>");
            self.em_open = true;
        } else if !self.italic && self.em_open {
            self.html.push_str("</em>");
            self.em_open = false;
        }
    }

    fn push_char(&mut self, ch: char, bold: bool, italic: bool) {
        self.bold = bold;
        self.italic = italic;
        if ch != '\n' {
            self.plain.push(ch);
            if !ch.is_whitespace() {
                self.plain_chars += 1;
                if self.bold {
                    self.bold_chars += 1;
                }
            }
        }
        self.sync_tags();
        self.html.push_str(&html_escape(&ch.to_string()));
    }

    fn push_break(&mut self, bold: bool, italic: bool) {
        self.bold = bold;
        self.italic = italic;
        self.sync_tags();
        self.html.push_str("<br>");
    }

    fn close_inline(&mut self) {
        if self.strong_open {
            self.html.push_str("</strong>");
            self.strong_open = false;
        }
        if self.em_open {
            self.html.push_str("</em>");
            self.em_open = false;
        }
    }

    fn finish(&mut self) -> Option<(bool, String, String)> {
        self.close_inline();
        let plain = collapse_ws(&self.plain);
        if plain.is_empty() {
            return None;
        }
        let heading = self.max_fs >= 28
            || (self.bold_chars > 0 && self.bold_chars == self.plain_chars && self.plain_chars > 0);
        Some((heading, plain, std::mem::take(&mut self.html)))
    }
}

fn cp1252_char(byte: u8) -> char {
    if byte < 0x80 {
        char::from(byte)
    } else {
        let single = [byte];
        let (decoded, _, _) = encoding_rs::WINDOWS_1252.decode(&single);
        decoded.chars().next().unwrap_or('?')
    }
}

fn hex_pair(chars: &[char], start: usize) -> Option<u8> {
    let hi = chars.get(start)?.to_digit(16)?;
    let lo = chars.get(start + 1)?.to_digit(16)?;
    u8::try_from(hi * 16 + lo).ok()
}

fn rtf_blocks(input: &str) -> Vec<(bool, String, String)> {
    let chars: Vec<char> = input.chars().collect();
    let mut blocks: Vec<(bool, String, String)> = Vec::new();
    let mut para = RtfParagraph::new();
    let mut stack: Vec<(bool, bool, bool)> = Vec::new();
    let mut bold = false;
    let mut italic = false;
    let mut skip = false;
    let mut skip_fallback = false;
    let mut index = 0usize;

    let flush = |para: &mut RtfParagraph, blocks: &mut Vec<(bool, String, String)>| {
        if let Some(block) = para.finish() {
            blocks.push(block);
        }
        *para = RtfParagraph::new();
    };

    while index < chars.len() {
        let ch = chars[index];
        match ch {
            '{' => {
                stack.push((bold, italic, skip));
                index += 1;
            }
            '}' => {
                if let Some((saved_bold, saved_italic, saved_skip)) = stack.pop() {
                    bold = saved_bold;
                    italic = saved_italic;
                    skip = saved_skip;
                }
                index += 1;
            }
            '\\' => {
                let Some(&next) = chars.get(index + 1) else {
                    break;
                };
                match next {
                    '\\' | '{' | '}' => {
                        if !skip && !skip_fallback {
                            para.push_char(next, bold, italic);
                        }
                        skip_fallback = false;
                        index += 2;
                    }
                    '\'' => {
                        if let Some(byte) = hex_pair(&chars, index + 2) {
                            if skip_fallback {
                                skip_fallback = false;
                            } else if !skip {
                                para.push_char(cp1252_char(byte), bold, italic);
                            }
                        }
                        index += 4;
                    }
                    '*' => {
                        // `{\*\...}` destination: skip until the group closes.
                        skip = true;
                        index += 2;
                    }
                    '\n' | '\r' => {
                        if !skip {
                            flush(&mut para, &mut blocks);
                        }
                        index += 2;
                    }
                    c if c.is_ascii_alphabetic() => {
                        let word_start = index + 1;
                        let mut cursor = word_start;
                        while cursor < chars.len() && chars[cursor].is_ascii_alphabetic() {
                            cursor += 1;
                        }
                        let word: String = chars[word_start..cursor]
                            .iter()
                            .collect::<String>()
                            .to_ascii_lowercase();
                        let mut has_param = false;
                        let param_start = cursor;
                        if cursor < chars.len()
                            && (chars[cursor] == '-' || chars[cursor].is_ascii_digit())
                        {
                            cursor += 1;
                            while cursor < chars.len() && chars[cursor].is_ascii_digit() {
                                cursor += 1;
                            }
                            has_param = cursor > param_start;
                        }
                        let param: i32 = if has_param {
                            chars[param_start..cursor]
                                .iter()
                                .collect::<String>()
                                .parse()
                                .unwrap_or(0)
                        } else {
                            0
                        };
                        // A single space after a control word is a delimiter.
                        if cursor < chars.len() && chars[cursor] == ' ' {
                            cursor += 1;
                        }
                        index = cursor;
                        match word.as_str() {
                            "fonttbl" | "colortbl" | "stylesheet" | "info" | "pict" | "header"
                            | "footer" | "footnote" | "annotation" => {
                                skip = true;
                            }
                            "par" => {
                                if !skip {
                                    flush(&mut para, &mut blocks);
                                }
                            }
                            "line" => {
                                if !skip {
                                    para.push_break(bold, italic);
                                }
                            }
                            "tab" => {
                                if !skip {
                                    para.push_char(' ', bold, italic);
                                }
                            }
                            "b" => {
                                if !skip {
                                    bold = !has_param || param != 0;
                                }
                            }
                            "i" => {
                                if !skip {
                                    italic = !has_param || param != 0;
                                }
                            }
                            "plain" => {
                                if !skip {
                                    bold = false;
                                    italic = false;
                                }
                            }
                            "pard" => {
                                if !skip {
                                    bold = false;
                                    italic = false;
                                }
                            }
                            "fs" => {
                                if !skip && has_param {
                                    para.max_fs = para.max_fs.max(param);
                                }
                            }
                            "u" if !skip && has_param => {
                                let code = if param < 0 { param + 65536 } else { param };
                                if let Ok(code) = u32::try_from(code)
                                    && let Some(decoded) = char::from_u32(code)
                                {
                                    para.push_char(decoded, bold, italic);
                                }
                                skip_fallback = true;
                            }
                            _ => {}
                        }
                    }
                    '~' => {
                        if !skip && !skip_fallback {
                            para.push_char(' ', bold, italic);
                        }
                        skip_fallback = false;
                        index += 2;
                    }
                    '-' | '_' => {
                        index += 2;
                    }
                    _ => {
                        index += 2;
                    }
                }
            }
            '\r' | '\n' => {
                index += 1;
            }
            other => {
                if !skip {
                    if skip_fallback {
                        skip_fallback = false;
                    } else {
                        para.push_char(other, bold, italic);
                    }
                }
                index += 1;
            }
        }
    }
    flush(&mut para, &mut blocks);
    blocks
}

fn rtf_to_chapters(
    blocks: &[(bool, String, String)],
    fallback_title: &str,
) -> Vec<(String, String)> {
    let mut chapters: Vec<(String, String)> = Vec::new();
    let mut current_title = String::new();
    let mut current_html = String::new();
    for (heading, plain, html) in blocks {
        if *heading {
            if !current_html.trim().is_empty() {
                chapters.push((current_title.clone(), current_html.clone()));
                current_html.clear();
                current_title.clear();
            }
            if current_title.is_empty() {
                current_title = plain.clone();
            }
            current_html.push_str(&format!("<h1>{}</h1>", html_escape(plain)));
        } else {
            current_html.push_str(&format!("<p>{html}</p>"));
        }
    }
    if !current_html.trim().is_empty() {
        chapters.push((current_title, current_html));
    }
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

/// Extract a `.rtf` file.
pub fn extract_rtf(path: &Path) -> Result<ExtractedBook, ExtractError> {
    let bytes = std::fs::read(path).map_err(|err| ExtractError(format!("read RTF: {err}")))?;
    let decoded = match std::str::from_utf8(&bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => {
            let (cow, _, _) = encoding_rs::WINDOWS_1252.decode(&bytes);
            cow.into_owned()
        }
    };
    let blocks = rtf_blocks(&decoded);
    if blocks.is_empty() {
        return Err(ExtractError(
            "RTF document has no readable paragraphs".to_owned(),
        ));
    }
    let stem = title_from_stem(path);
    let first_heading = blocks
        .iter()
        .find(|(heading, _, _)| *heading)
        .map(|(_, plain, _)| plain.clone());
    let doc_title = first_heading.unwrap_or_else(|| stem.clone());
    let chapters = finalize_chapters(rtf_to_chapters(&blocks, &doc_title));
    if chapters.is_empty() {
        return Err(ExtractError(
            "RTF document has no readable content".to_owned(),
        ));
    }
    Ok(ExtractedBook {
        title: Some(doc_title),
        chapters,
        ..ExtractedBook::default()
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
    fn rtf_fixture_extracts_heading_and_paragraphs() {
        let book = extract_rtf(&fixture("Legacy Note.rtf")).expect("rtf extract");
        assert_eq!(book.title.as_deref(), Some("Legacy Note"));
        assert_eq!(book.chapters.len(), 1);
        assert_eq!(book.chapters[0].title, "Legacy Note");
        let html = &book.chapters[0].html;
        assert!(html.contains("<h1>Legacy Note</h1>"), "{html}");
        assert!(
            html.contains("<p>This note was written for a reader"),
            "{html}"
        );
        assert!(
            html.contains("<p>The third paragraph ends the note."),
            "{html}"
        );
        assert!(!html.contains("\\par"), "control words leaked: {html}");
        assert!(!html.contains("fs22"), "control words leaked: {html}");
        assert_eq!(html.matches("<p>").count(), 3);
    }

    #[test]
    fn rtf_inline_and_groups() {
        let input = r#"{\rtf1\ansi{\fonttbl{\f0 Helvetica;}}Plain \b bold\b0  and \i italic\i0.\par Second \'e9 paragraph.\par}"#;
        let blocks = rtf_blocks(input);
        assert_eq!(blocks.len(), 2);
        assert!(!blocks[0].0);
        assert!(
            blocks[0].2.contains("<strong>bold</strong>"),
            "{:?}",
            blocks[0]
        );
        assert!(blocks[0].2.contains("<em>italic</em>"), "{:?}", blocks[0]);
        assert!(blocks[0].2.contains("Plain"), "{:?}", blocks[0]);
        assert!(
            !blocks[0].2.contains("Helvetica"),
            "font table leaked: {:?}",
            blocks[0]
        );
        assert!(blocks[1].1.contains("é"), "{:?}", blocks[1]);
    }
}
