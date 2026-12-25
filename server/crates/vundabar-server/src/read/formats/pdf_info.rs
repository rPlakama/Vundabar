//! PDF `/Info` dictionary extraction from `mutool info` output.
//!
//! `mutool info [file]` prints the trailer `/Info` dictionary (when present)
//! as an `Info object (N 0 R):` block before `Pages: N`. The scanner runs the
//! same command once for the page count; this module parses both values out of
//! that single output, so PDF metadata costs no extra process invocation.
//!
//! Supported PDF string forms: literal strings `(…)` with escapes/balanced
//! parentheses/octal escapes, hex strings `[…]`, and UTF-16BE strings with a
//! `FE FF` BOM. Everything is clamped and whitespace-collapsed; missing or
//! unparseable `/Title` or `/Author` stays `None` (never invented from the
//! filename here — the scanner applies the filename fallback).

use super::reflowable::clean_overview;

/// Maximum characters kept from `/Title` or `/Author`.
pub const MAX_PDF_INFO_CHARS: usize = 512;

/// Declared PDF document information (only the fields the Read catalog uses).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PdfInfo {
    pub title: Option<String>,
    pub author: Option<String>,
}

impl PdfInfo {
    /// True when neither `/Title` nor `/Author` carried a usable value.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.title.is_none() && self.author.is_none()
    }
}

/// Parse `mutool info` stdout into `(page_count, PdfInfo)`.
#[must_use]
pub fn parse_mutool_info(stdout: &str) -> (Option<u32>, PdfInfo) {
    let mut pages: Option<u32> = None;
    let mut info_dict = String::new();
    let mut in_info = false;
    let mut depth = 0i32;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Pages:") {
            if pages.is_none() {
                pages = rest.trim().parse::<u32>().ok();
            }
            if in_info {
                break;
            }
            continue;
        }
        if !in_info && trimmed.starts_with("Info object") {
            in_info = true;
            // The dictionary can begin on the same line or the next lines.
            if let Some(position) = line.find("<<") {
                let rest = &line[position..];
                depth += rest.matches("<<").count() as i32 - rest.matches(">>").count() as i32;
                info_dict.push_str(rest);
                info_dict.push(' ');
            }
            continue;
        }
        if in_info {
            depth += trimmed.matches("<<").count() as i32 - trimmed.matches(">>").count() as i32;
            info_dict.push_str(trimmed);
            info_dict.push(' ');
            if depth <= 0 {
                // Dictionary finished; keep scanning for the `Pages:` line.
                in_info = false;
            }
        }
    }
    let info = PdfInfo {
        title: extract_pdf_string(&info_dict, "Title"),
        author: extract_pdf_string(&info_dict, "Author"),
    };
    (pages, info)
}

fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// Find `/Key` in the dictionary and decode the following PDF string.
fn extract_pdf_string(dict: &str, key: &str) -> Option<String> {
    let bytes = dict.as_bytes();
    let mut index = 0usize;
    while let Some(found) = dict[index..].find('/') {
        let start = index + found + 1;
        let rest = &dict[start..];
        let name_len = rest
            .char_indices()
            .take_while(|(_, c)| is_key_char(*c))
            .map(|(i, c)| i + c.len_utf8())
            .last()
            .unwrap_or(0);
        let name = &rest[..name_len];
        let after = start + name_len;
        if name.eq_ignore_ascii_case(key) {
            let value = parse_pdf_value(bytes, after)?;
            let cleaned = clean_overview(&value)?;
            let text: String = cleaned.chars().take(MAX_PDF_INFO_CHARS).collect();
            if !text.trim().is_empty() {
                return Some(text);
            }
            return None;
        }
        index = after.max(index + found + 1);
    }
    None
}

/// Parse one PDF value at `start`: literal string, hex string, or `null`.
fn parse_pdf_value(bytes: &[u8], start: usize) -> Option<String> {
    let mut index = start;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    match bytes.get(index)? {
        b'(' => parse_literal_string(bytes, index + 1),
        b'<' => parse_hex_string(bytes, index + 1),
        b'n' if bytes[index..].starts_with(b"null") => None,
        _ => None,
    }
}

fn parse_literal_string(bytes: &[u8], start: usize) -> Option<String> {
    let mut out: Vec<u8> = Vec::new();
    let mut depth = 1usize;
    let mut index = start;
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'\\' => {
                index += 1;
                let escaped = *bytes.get(index)?;
                match escaped {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0c),
                    b'(' => out.push(b'('),
                    b')' => out.push(b')'),
                    b'\\' => out.push(b'\\'),
                    b'\r' => {
                        if bytes.get(index + 1) == Some(&b'\n') {
                            index += 1;
                        }
                    }
                    b'\n' => {}
                    b'0'..=b'7' => {
                        let mut value = 0u32;
                        let mut consumed = 0usize;
                        while consumed < 3
                            && let Some(digit) = bytes.get(index + consumed)
                            && (b'0'..=b'7').contains(digit)
                        {
                            value = value * 8 + u32::from(digit - b'0');
                            consumed += 1;
                        }
                        if consumed > 0 {
                            out.push((value & 0xFF) as u8);
                            index += consumed - 1;
                        }
                    }
                    other => out.push(other),
                }
                index += 1;
            }
            b'(' => {
                depth += 1;
                out.push(byte);
                index += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(decode_pdf_bytes(&out));
                }
                out.push(byte);
                index += 1;
            }
            _ => {
                out.push(byte);
                index += 1;
            }
        }
    }
    None
}

fn parse_hex_string(bytes: &[u8], start: usize) -> Option<String> {
    let mut digits: Vec<u8> = Vec::new();
    let mut index = start;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'>' {
            break;
        }
        if byte.is_ascii_hexdigit() {
            digits.push(byte);
        } else if !byte.is_ascii_whitespace() {
            return None;
        }
        index += 1;
    }
    if index >= bytes.len() || bytes[index] != b'>' || !digits.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(digits.len() / 2);
    for pair in digits.chunks(2) {
        let high = (pair[0] as char).to_digit(16)?;
        let low = (pair[1] as char).to_digit(16)?;
        out.push(((high << 4) | low) as u8);
    }
    Some(decode_pdf_bytes(&out))
}

/// Decode PDF string bytes: UTF-16BE (with `FE FF` BOM) or BOM-less UTF-16
/// heuristic for even-length byte strings with many NUL bytes; otherwise UTF-8
/// lossy.
fn decode_pdf_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .chunks(2)
            .filter(|chunk| chunk.len() == 2)
            .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if bytes.len() >= 4
        && bytes.len().is_multiple_of(2)
        && bytes.iter().step_by(2).filter(|b| **b == 0).count() >= bytes.len() / 4
    {
        let units: Vec<u16> = bytes
            .chunks(2)
            .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn parses_info_block_and_page_count() {
        let stdout = "/tmp/book.pdf:\n\nPDF-1.4\nInfo object (5 0 R):\n<<\n  /Title (Mob Psycho 100 Vol. 1)\n  /Author (ONE)\n>>\nPages: 12\n\nNot a ZUGFeRD file.\n";
        let (pages, info) = parse_mutool_info(stdout);
        assert_eq!(pages, Some(12));
        assert_eq!(info.title.as_deref(), Some("Mob Psycho 100 Vol. 1"));
        assert_eq!(info.author.as_deref(), Some("ONE"));
        assert!(!info.is_empty());
    }

    #[test]
    fn parses_inline_dict_and_escapes() {
        let stdout = "Info object (5 0 R):\n<< /Title (A \\(nested\\) \\101 title) /Author (A\\\\B) >>\nPages: 2\n";
        let (pages, info) = parse_mutool_info(stdout);
        assert_eq!(pages, Some(2));
        assert_eq!(info.title.as_deref(), Some("A (nested) A title"));
        assert_eq!(info.author.as_deref(), Some("A\\B"));
    }

    #[test]
    fn hex_and_utf16_titles_decode() {
        // "Café" in UTF-16BE with BOM: FEFF 0043 0061 0066 00E9
        let stdout = "Info object (1 0 R):\n<< /Title <FEFF00430061006600E9> /Author <4F4E45> >>\nPages: 1\n";
        let (_, info) = parse_mutool_info(stdout);
        assert_eq!(info.title.as_deref(), Some("Café"));
        assert_eq!(info.author.as_deref(), Some("ONE"));
    }

    #[test]
    fn missing_or_null_info_yields_none() {
        let stdout = "/tmp/x.pdf:\n\nPDF-1.4\nPages: 3\n\nMediaboxes (1):\n";
        let (pages, info) = parse_mutool_info(stdout);
        assert_eq!(pages, Some(3));
        assert!(info.is_empty());
        let (_, info) =
            parse_mutool_info("Info object (1 0 R):\n<< /Title (x) /Author null >>\nPages: 1\n");
        assert_eq!(info.title.as_deref(), Some("x"));
        assert_eq!(info.author, None);
        assert_eq!(
            parse_mutool_info("Info object (1 0 R):\n<< /Title () /Author (  ) >>\nPages: 1\n").1,
            PdfInfo::default()
        );
    }
}
