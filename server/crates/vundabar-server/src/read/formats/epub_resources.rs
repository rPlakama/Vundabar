//! EPUB/FB2 resource resolution and safe response preparation for
//! `GET /api/v1/read/works/{id}/resources/{*path}`.
//!
//! Resolution order for a requested path: exact stored href, percent-decoded
//! href, normalized href, percent-decoded+normalized href, then a basename
//! fallback. Traversal (`..`) is rejected before lookup. The MIME type is
//! normalized with `vundabar_metadata::base_mime` **before** dispatch so
//! `image/svg+xml; charset=utf-8` can never bypass SVG sanitization:
//!
//! * SVG (declared or sniffed): parsed/serialized by the XML-preserving SVG
//!   sanitizer, served as `image/svg+xml; charset=utf-8`; invalid SVG fails
//!   closed with 422.
//! * HTML/XHTML: body sanitized with ammonia, served as `text/html; charset=utf-8`.
//! * Raster images: sniffed magic MIME; never SVG.
//! * CSS/plain text: `charset=utf-8`; fonts passed through with their font MIME;
//!   script types are downgraded to `text/plain`; everything unknown becomes
//!   `application/octet-stream` (with `nosniff`).

use vundabar_metadata::{base_mime, is_raster_image_mime, sniff_image_mime};

use super::sanitize::{
    HtmlContext, extract_html_body, is_html_mime, is_svg_mime, sanitize_html_fragment,
    sanitize_svg_bytes, sniff_raster_mime,
};
use super::urlpath::{basename, normalize_path, normalized_mime_or_guess, percent_decode};
use super::xml::decode_markup;

/// A resource prepared for serving: normalized content type + safe bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedResource {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

/// Why a resource could not be prepared for serving.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceError {
    /// The SVG failed to parse or the sanitizer rejected it (fail closed).
    InvalidSvg(String),
    /// The resource type cannot be served safely.
    Unsupported(String),
}

impl std::fmt::Display for ResourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSvg(detail) => write!(f, "SVG resource could not be sanitized: {detail}"),
            Self::Unsupported(detail) => write!(f, "{detail}"),
        }
    }
}

impl std::error::Error for ResourceError {}

/// Resolve a request path against the stored `(href, mime)` rows.
///
/// Returns the stored href to load. Rejects `..`/`.` path traversal and empty
/// paths; falls back to a unique basename match (`img/foo.png` → `foo.png`).
#[must_use]
pub fn resolve_href(rows: &[(String, String)], requested: &str) -> Option<String> {
    let raw = requested.trim();
    let raw = raw.split(['?', '#']).next().unwrap_or(raw);
    let raw = raw.trim_start_matches('/');
    if raw.is_empty() {
        return None;
    }
    // Reject traversal attempts outright before any normalization.
    if raw
        .split(['/', '\\'])
        .any(|component| component == ".." || component == ".")
    {
        return None;
    }
    let decoded = percent_decode(raw);
    let candidates = [
        raw.to_owned(),
        decoded.clone(),
        normalize_path("", raw),
        normalize_path("", &decoded),
    ];
    if let Some((href, _)) = rows
        .iter()
        .find(|(href, _)| candidates.iter().any(|candidate| candidate == href))
    {
        return Some(href.clone());
    }
    // Basename fallback (e.g. relative hrefs with a different directory depth).
    let wanted = basename(&decoded);
    if wanted.is_empty() {
        return None;
    }
    rows.iter()
        .find(|(href, _)| basename(href) == wanted)
        .map(|(href, _)| href.clone())
}

/// Normalize the MIME for serving and sanitize/transform the bytes as needed.
pub fn prepare_resource(
    declared_mime: &str,
    href: &str,
    bytes: &[u8],
) -> Result<PreparedResource, ResourceError> {
    let base = base_mime(declared_mime);
    let sniffed = sniff_image_mime(bytes);

    // SVG dispatch: declared SVG *or* sniffed SVG (with any MIME parameters).
    if is_svg_mime(declared_mime) || sniffed == Some("image/svg+xml") {
        let sanitized =
            sanitize_svg_bytes(bytes).map_err(|err| ResourceError::InvalidSvg(err.to_string()))?;
        return Ok(PreparedResource {
            content_type: "image/svg+xml; charset=utf-8".to_owned(),
            bytes: sanitized.into_bytes(),
        });
    }

    // HTML/XHTML resources are sanitized before being served, never executed
    // raw (scripts/handlers/external embeds removed; images restricted).
    if is_html_mime(declared_mime) || sniffed == Some("text/html") {
        let markup = decode_markup(bytes);
        let body = extract_html_body(&markup);
        let sanitized = sanitize_html_fragment(body, &HtmlContext::default());
        return Ok(PreparedResource {
            content_type: "text/html; charset=utf-8".to_owned(),
            bytes: sanitized.into_bytes(),
        });
    }

    // Raster images: trust magic bytes over declared type.
    if let Some(raster) = sniff_raster_mime(bytes) {
        return Ok(PreparedResource {
            content_type: raster.to_owned(),
            bytes: bytes.to_vec(),
        });
    }

    // Non-image resources: normalize/guess MIME, whitelist safe types.
    let mut normalized = base;
    if normalized.is_empty() || normalized == "application/octet-stream" {
        normalized = normalized_mime_or_guess("", href)
            .unwrap_or_else(|| "application/octet-stream".to_owned());
    }
    if is_raster_image_mime(&normalized) {
        // Declared raster whose magic was not recognized: still a raster MIME
        // (e.g. an unusual JPEG/AVIF variant); never SVG.
        return Ok(PreparedResource {
            content_type: normalized,
            bytes: bytes.to_vec(),
        });
    }
    let content_type = match normalized.as_str() {
        "text/css" => "text/css; charset=utf-8".to_owned(),
        "text/plain" | "text/vtt" | "application/json" => format!("{normalized}; charset=utf-8"),
        "text/javascript"
        | "application/javascript"
        | "application/ecmascript"
        | "text/ecmascript"
        | "application/x-javascript" => "text/plain; charset=utf-8".to_owned(),
        "font/ttf"
        | "font/otf"
        | "font/woff"
        | "font/woff2"
        | "font/collection"
        | "application/font-woff"
        | "application/font-sfnt"
        | "application/vnd.ms-opentype"
        | "application/x-font-ttf"
        | "application/x-font-otf"
        | "application/x-font-woff" => normalized,
        other if other.starts_with("font/") && !other.contains(';') => other.to_owned(),
        _ => "application/octet-stream".to_owned(),
    };
    Ok(PreparedResource {
        content_type,
        bytes: bytes.to_vec(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    fn rows() -> Vec<(String, String)> {
        vec![
            ("images/scene.svg".to_owned(), "image/svg+xml".to_owned()),
            ("styles/book.css".to_owned(), "text/css".to_owned()),
            ("images/cover.jpg".to_owned(), "image/jpeg".to_owned()),
            (
                "images/evil.svg".to_owned(),
                "image/svg+xml; charset=utf-8".to_owned(),
            ),
        ]
    }

    #[test]
    fn href_resolution_handles_exact_decoded_and_basename() {
        let rows = rows();
        assert_eq!(
            resolve_href(&rows, "images/scene.svg").as_deref(),
            Some("images/scene.svg")
        );
        assert_eq!(
            resolve_href(&rows, "/images/scene.svg").as_deref(),
            Some("images/scene.svg")
        );
        assert_eq!(
            resolve_href(&rows, "images%2Fscene.svg").as_deref(),
            Some("images/scene.svg")
        );
        assert_eq!(
            resolve_href(&rows, "scene.svg").as_deref(),
            Some("images/scene.svg")
        );
        assert_eq!(resolve_href(&rows, "missing.png"), None);
        assert_eq!(resolve_href(&rows, ""), None);
        assert_eq!(resolve_href(&rows, "../secret"), None);
        assert_eq!(resolve_href(&rows, "images/../../etc/passwd"), None);
        assert_eq!(
            resolve_href(&rows, "images/scene.svg?x=1#frag").as_deref(),
            Some("images/scene.svg")
        );
    }

    #[test]
    fn svg_with_mime_parameters_is_sanitized() {
        let raw = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" onload="alert(1)"><script>alert(2)</script><rect width="10" height="10" fill="#000"/></svg>"##;
        let prepared =
            prepare_resource("image/svg+xml; charset=utf-8", "images/evil.svg", raw).unwrap();
        assert_eq!(prepared.content_type, "image/svg+xml; charset=utf-8");
        let text = String::from_utf8(prepared.bytes).unwrap();
        assert!(text.contains("viewBox=\"0 0 10 10\""), "{text}");
        assert!(!text.contains("onload"), "{text}");
        assert!(!text.contains("<script"), "{text}");
        assert!(!text.contains("alert"), "{text}");
    }

    #[test]
    fn svg_declared_as_html_mime_still_sanitized() {
        let raw = br##"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script><rect width="2" height="2"/></svg>"##;
        // Declared text/plain, sniffed SVG -> must be sanitized, not passed through.
        let prepared = prepare_resource("text/plain", "x.txt", raw).unwrap();
        assert_eq!(prepared.content_type, "image/svg+xml; charset=utf-8");
        let text = String::from_utf8(prepared.bytes).unwrap();
        assert!(!text.contains("<script"), "{text}");
    }

    #[test]
    fn css_fonts_images_and_html_get_safe_content_types() {
        let css = prepare_resource("text/css", "styles/book.css", b"body{color:red}").unwrap();
        assert_eq!(css.content_type, "text/css; charset=utf-8");
        let font = prepare_resource("application/octet-stream", "fonts/a.woff2", b"wOF2").unwrap();
        assert_eq!(font.content_type, "font/woff2");
        let png = prepare_resource("image/png", "images/x.png", b"\x89PNG\r\n\x1a\nrest").unwrap();
        assert_eq!(png.content_type, "image/png");
        let js = prepare_resource("text/javascript", "x.js", b"alert(1)").unwrap();
        assert_eq!(js.content_type, "text/plain; charset=utf-8");
        let html = prepare_resource(
            "application/xhtml+xml",
            "text/x.xhtml",
            b"<html><body><p onclick=\"x()\">hi</p><script>bad()</script></body></html>",
        )
        .unwrap();
        assert_eq!(html.content_type, "text/html; charset=utf-8");
        let text = String::from_utf8(html.bytes).unwrap();
        assert!(text.contains("hi"), "{text}");
        assert!(!text.contains("onclick"), "{text}");
        assert!(!text.contains("bad()"), "{text}");
        let unknown = prepare_resource("application/x-msdownload", "x.bin", b"MZ").unwrap();
        assert_eq!(unknown.content_type, "application/octet-stream");
    }

    #[test]
    fn invalid_svg_fails_closed() {
        let err = prepare_resource(
            "image/svg+xml; charset=utf-8",
            "x.svg",
            b"<svg><rect></svg>",
        )
        .unwrap_err();
        assert!(matches!(err, ResourceError::InvalidSvg(_)));
    }
}
