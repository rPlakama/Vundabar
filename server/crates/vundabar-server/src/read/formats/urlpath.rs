//! Small URL/path helpers shared by the reflowable adapters, the EPUB
//! resource store and the resource route: relative-href resolution, percent
//! encoding/decoding and MIME guessing from a file extension.

use vundabar_metadata::base_mime;

/// Strip a `?query` and `#fragment` suffix from an href.
#[must_use]
pub fn strip_query_fragment(href: &str) -> &str {
    let end = href.find(['?', '#']).unwrap_or(href.len());
    &href[..end]
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Percent-decode `%XX` sequences as UTF-8. Invalid sequences are kept
/// literally; decoding is lossy for malformed UTF-8.
#[must_use]
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2]))
        {
            out.push(hi * 16 + lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Percent-encode a relative path for use in a URL, keeping `/` and the RFC
/// 3986 unreserved characters (`A-Z a-z 0-9 - . _ ~`).
#[must_use]
pub fn percent_encode_path(path: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Parent directory of a relative path (`""` for a bare filename).
#[must_use]
pub fn parent_dir(path: &str) -> &str {
    match path.rfind('/') {
        Some(index) => &path[..index],
        None => "",
    }
}

/// Basename of a path.
#[must_use]
pub fn basename(path: &str) -> &str {
    match path.rfind('/') {
        Some(index) => &path[index + 1..],
        None => path,
    }
}

/// Resolve `rel` against `base_dir` and normalize `.`/`..` components without
/// ever escaping above the archive root. Both inputs are relative paths; a
/// leading `/` in `rel` resolves from the root. Query strings, fragments and
/// percent-encoding are stripped/decoded first.
#[must_use]
pub fn normalize_path(base_dir: &str, rel: &str) -> String {
    let cleaned = strip_query_fragment(rel);
    let decoded = percent_decode(cleaned);
    let mut parts: Vec<&str> = Vec::new();
    let chain = base_dir
        .split('/')
        .chain(decoded.split('/'))
        .filter(|part| !part.is_empty());
    if decoded.starts_with('/') {
        // Root-relative href: ignore the base directory.
        parts.clear();
        for part in decoded.split('/').filter(|part| !part.is_empty()) {
            match part {
                "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other),
            }
        }
    } else {
        for part in chain {
            match part {
                "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other),
            }
        }
    }
    parts.join("/")
}

/// Normalize a MIME type or guess one from the path extension; returns the
/// base MIME (lowercase, parameters stripped) or `None` when unknown.
#[must_use]
pub fn normalized_mime_or_guess(mime: &str, path: &str) -> Option<String> {
    let base = base_mime(mime);
    if !base.is_empty() && base != "application/octet-stream" {
        return Some(base);
    }
    mime_guess::from_path(strip_query_fragment(path))
        .first_raw()
        .map(|guessed| base_mime(guessed))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_hrefs_inside_root() {
        assert_eq!(
            normalize_path("OEBPS", "text/chapter1.xhtml"),
            "OEBPS/text/chapter1.xhtml"
        );
        assert_eq!(
            normalize_path("text", "../images/scene.svg"),
            "images/scene.svg"
        );
        assert_eq!(normalize_path("a/b", "../../c.png"), "c.png");
        assert_eq!(normalize_path("a/b", "../../../c.png"), "c.png");
        assert_eq!(normalize_path("OEBPS", "/images/x.png"), "images/x.png");
        assert_eq!(
            normalize_path("", "images/my%20file.png"),
            "images/my file.png"
        );
        assert_eq!(normalize_path("", "img/a.png#frag"), "img/a.png");
        assert_eq!(normalize_path("", "./a/./b.png"), "a/b.png");
        assert_eq!(normalize_path("", ""), "");
    }

    #[test]
    fn percent_encoding_round_trips() {
        let encoded = percent_encode_path("images/my file #1.png");
        assert_eq!(encoded, "images/my%20file%20%231.png");
        assert_eq!(percent_decode(&encoded), "images/my file #1.png");
        assert_eq!(percent_encode_path("a/b-c_d.e~f"), "a/b-c_d.e~f");
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn parent_and_basename() {
        assert_eq!(parent_dir("text/chapter1.xhtml"), "text");
        assert_eq!(parent_dir("chapter1.xhtml"), "");
        assert_eq!(basename("text/chapter1.xhtml"), "chapter1.xhtml");
        assert_eq!(basename("chapter1.xhtml"), "chapter1.xhtml");
    }

    #[test]
    fn mime_normalization_and_guessing() {
        assert_eq!(
            normalized_mime_or_guess("image/svg+xml; charset=utf-8", "evil.svg").as_deref(),
            Some("image/svg+xml")
        );
        assert_eq!(
            normalized_mime_or_guess("application/octet-stream", "fonts/a.woff2").as_deref(),
            Some("font/woff2")
        );
        assert_eq!(
            normalized_mime_or_guess("", "style.css").as_deref(),
            Some("text/css")
        );
    }
}
