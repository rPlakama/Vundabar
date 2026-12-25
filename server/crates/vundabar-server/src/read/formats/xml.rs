//! Small quick-xml / encoding helpers shared by the reflowable adapters
//! (EPUB OPF/container/nav, FB2, DOCX, MOBI and raw HTML/TXT decoding).
//!
//! quick-xml 0.42 emits entity references as `Event::GeneralRef` events and
//! keeps text events as literal characters; these helpers reconstruct plain
//! text or safe HTML text from the event stream without double-escaping.

use quick_xml::events::{BytesStart, Event};

use super::sanitize::html_escape;

/// Local part of a possibly namespace-prefixed XML name (`dc:title` → `title`).
#[must_use]
pub fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Unescape XML entities in an attribute value; falls back to the raw value on
/// unknown entities.
#[must_use]
pub fn attr_unescape(raw: &str) -> String {
    quick_xml::escape::unescape(raw)
        .map(std::borrow::Cow::into_owned)
        .unwrap_or_else(|_| raw.to_owned())
}

/// Collect the attributes of a start/empty element as unescaped `(name, value)`
/// pairs, preserving the raw qualified name.
#[must_use]
pub fn attrs_map(element: &BytesStart<'_>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for attr in element.attributes() {
        let Ok(attr) = attr else {
            continue;
        };
        out.push((attr.key.as_ref().to_owned(), attr_unescape(&attr.value)));
    }
    out
}

/// Look up an attribute by local name (case-insensitive, prefix-insensitive).
#[must_use]
pub fn attr_ci(attrs: &[(String, String)], name: &str) -> Option<String> {
    attrs
        .iter()
        .find(|(key, _)| local_name(key).eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

/// Look up an attribute by full qualified name (case-insensitive), e.g.
/// `epub:type` or `xlink:href`.
#[must_use]
pub fn attr_full_ci(attrs: &[(String, String)], name: &str) -> Option<String> {
    attrs
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

/// Resolve an XML character/entity reference name (`amp`, `#38`, `#x26`,
/// `nbsp`, ...) to a character.
#[must_use]
pub fn resolve_reference(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "mdash" => Some('—'),
        "ndash" => Some('–'),
        "hellip" => Some('…'),
        "rsquo" => Some('’'),
        "lsquo" => Some('‘'),
        "ldquo" => Some('“'),
        "rdquo" => Some('”'),
        _ => {
            if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(dec) = name.strip_prefix('#') {
                dec.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                None
            }
        }
    }
}

/// Append the plain-text content of a text event to `out`; returns `true` when
/// the event was consumed.
pub fn push_plain_event(event: &Event<'_>, out: &mut String) -> bool {
    match event {
        Event::Text(text) => {
            out.push_str(&text.xml10_content());
            true
        }
        Event::CData(data) => {
            out.push_str(&data.xml10_content());
            true
        }
        Event::GeneralRef(reference) => {
            if let Some(ch) = resolve_reference(&reference.xml10_content()) {
                out.push(ch);
            }
            true
        }
        _ => false,
    }
}

/// Append the HTML-escaped text content of a text event to `out`; returns
/// `true` when the event was consumed.
pub fn push_html_event(event: &Event<'_>, out: &mut String) -> bool {
    match event {
        Event::Text(text) => {
            out.push_str(&html_escape(&text.xml10_content()));
            true
        }
        Event::CData(data) => {
            out.push_str(&html_escape(&data.xml10_content()));
            true
        }
        Event::GeneralRef(reference) => {
            if let Some(ch) = resolve_reference(&reference.xml10_content()) {
                let mut buffer = [0u8; 4];
                out.push_str(&html_escape(ch.encode_utf8(&mut buffer)));
            }
            true
        }
        _ => false,
    }
}

/// Decode arbitrary text bytes: UTF-16 BOMs / NUL-pattern heuristic first,
/// then strict UTF-8, then charset detection (`chardetng`) + `encoding_rs`. A
/// UTF-8 BOM is stripped.
#[must_use]
pub fn decode_text(bytes: &[u8]) -> String {
    // Explicit UTF-16 BOMs first: chardetng's statistical guess is unreliable
    // for short UTF-16 inputs. (UTF-32 is not supported by `encoding_rs`.)
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (decoded, _, _) = encoding_rs::UTF_16LE.decode(rest);
        return decoded.into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (decoded, _, _) = encoding_rs::UTF_16BE.decode(rest);
        return decoded.into_owned();
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    // BOM-less UTF-16 heuristic: ASCII-heavy text has NUL bytes in every
    // second position (LE: odd indices, BE: even indices). Checked before the
    // UTF-8 validity test because NUL bytes are technically valid UTF-8.
    if bytes.len() >= 4 {
        let pairs = bytes.len() / 2;
        let even_nuls = bytes.iter().step_by(2).filter(|&&byte| byte == 0).count();
        let odd_nuls = bytes
            .iter()
            .skip(1)
            .step_by(2)
            .filter(|&&byte| byte == 0)
            .count();
        if odd_nuls * 4 >= pairs * 3 && even_nuls * 4 <= pairs {
            let (decoded, _, _) = encoding_rs::UTF_16LE.decode(bytes);
            return decoded.into_owned();
        }
        if even_nuls * 4 >= pairs * 3 && odd_nuls * 4 <= pairs {
            let (decoded, _, _) = encoding_rs::UTF_16BE.decode(bytes);
            return decoded.into_owned();
        }
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    let encoding = detector.guess(None, chardetng::Utf8Detection::Allow);
    let (decoded, _, _) = encoding.decode(bytes);
    decoded.into_owned()
}

/// Decode XML/HTML bytes, honoring an explicit `encoding="..."` declaration in
/// the first bytes (e.g. `windows-1251`), falling back to [`decode_text`].
#[must_use]
pub fn decode_markup(bytes: &[u8]) -> String {
    let head = &bytes[..bytes.len().min(512)];
    let head_text = String::from_utf8_lossy(head);
    if let Some(label) = xml_declared_encoding(&head_text)
        && let Some(encoding) = encoding_rs::Encoding::for_label(label.as_bytes())
    {
        let (decoded, _, _) = encoding.decode(bytes);
        return decoded.into_owned();
    }
    decode_text(bytes)
}

fn xml_declared_encoding(head: &str) -> Option<String> {
    let lower = head.to_ascii_lowercase();
    let decl_end = lower.find("?>")?;
    let declaration = &lower[..decl_end];
    if !declaration.contains("<?xml") {
        return None;
    }
    let index = declaration.find("encoding")?;
    let after = &head[index + "encoding".len()..];
    let after = after.trim_start();
    let after = after.strip_prefix('=')?.trim_start();
    let quote = after.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let rest = &after[1..];
    let end = rest.find(quote)?;
    let label = rest[..end].trim();
    if label.is_empty() {
        None
    } else {
        Some(label.to_owned())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;
    use quick_xml::Reader;

    #[test]
    fn decodes_utf8_latin1_and_utf16ish() {
        assert_eq!(decode_text("café".as_bytes()), "café");
        assert_eq!(decode_text(b"\xEF\xBB\xBFhello"), "hello");
        // Windows-1252 bytes (invalid UTF-8) are detected and decoded.
        assert_eq!(decode_text(b"caf\xE9"), "café");
        let utf16le: Vec<u8> = "hello"
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        assert_eq!(decode_text(&utf16le), "hello");
    }

    #[test]
    fn xml_declaration_encoding_is_honored() {
        let mut bytes = b"<?xml version=\"1.0\" encoding=\"windows-1251\"?><p>".to_vec();
        bytes.push(0xCF); // Cyrillic capital П in cp1251
        bytes.extend_from_slice(b"</p>");
        let decoded = decode_markup(&bytes);
        assert!(decoded.contains('П'), "decoded: {decoded}");
        assert_eq!(
            decode_markup("<?xml version=\"1.0\" encoding=\"utf-8\"?><p>café</p>".as_bytes()),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><p>café</p>"
        );
    }

    #[test]
    fn text_events_round_trip_entities() {
        let mut reader = Reader::from_str("<p>a &amp; b &lt;c&gt; &#233;</p>");
        let mut plain = String::new();
        let mut html = String::new();
        loop {
            let event = reader.read_event().unwrap();
            if matches!(event, Event::Eof) {
                break;
            }
            push_plain_event(&event, &mut plain);
            push_html_event(&event, &mut html);
        }
        assert_eq!(plain, "a & b <c> é");
        assert_eq!(html, "a &amp; b &lt;c&gt; é");
    }

    #[test]
    fn attribute_helpers_ignore_prefixes() {
        let mut reader =
            Reader::from_str("<item id=\"x\" xlink:href=\"a&amp;b\" epub:type=\"toc\"/>");
        let Event::Empty(element) = reader.read_event().unwrap() else {
            panic!("expected empty element");
        };
        let attrs = attrs_map(&element);
        assert_eq!(attr_ci(&attrs, "ID").as_deref(), Some("x"));
        assert_eq!(attr_full_ci(&attrs, "epub:type").as_deref(), Some("toc"));
        assert_eq!(attr_ci(&attrs, "href").as_deref(), Some("a&b"));
        assert_eq!(local_name("dc:title"), "title");
        assert_eq!(local_name("title"), "title");
    }
}
