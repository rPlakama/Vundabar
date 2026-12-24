//! Security-critical HTML and SVG sanitizers for the Read pipeline.
//!
//! * [`sanitize_html_fragment`] runs `ammonia` with a strict allowlist:
//!   formatting, headings, links, images, tables, `blockquote`/`code`,
//!   `figure`/`figcaption` and emphasis survive; `<script>`, `<style>`,
//!   `<iframe>`, `<object>`, `<embed>`, `<form>`/`<input>`, event handler
//!   attributes (`on*`), `javascript:` URLs, inline `style` and comments are
//!   stripped. `<img src>` is only kept when it is an already-rewritten
//!   `/api/...` resource URL or a relative resource resolved (and verified
//!   against the extracted EPUB resource set) by the supplied
//!   [`ResourceRewrite`]. External and `data:` image URLs are dropped. Links
//!   are restricted to fragments, same-origin paths/relative URLs and
//!   `http(s)`/`mailto`/`tel`, and always receive `rel="noopener noreferrer"`.
//! * [`sanitize_svg`] is a dedicated XML parser/serializer (not an HTML
//!   round-trip) that preserves canonical camelCase SVG element/attribute
//!   names (`viewBox`, `preserveAspectRatio`, `clipPath`, `linearGradient`,
//!   `radialGradient`, `stdDeviation`, `gradientUnits`, `patternUnits`, ...)
//!   while dropping `<script>`, `<style>`, `<foreignObject>`, animation
//!   elements, `on*` attributes, `javascript:`/`data:` URLs, non-local
//!   `url(...)` references and every `href`/`xlink:href` that is not an
//!   internal `#fragment` (internal `xlink:href` is rewritten to plain `href`).
//! * [`is_svg_mime`]/[`is_html_mime`]/[`is_raster_mime`] normalize the MIME
//!   type through `vundabar_metadata::base_mime` *before* dispatch so
//!   `image/svg+xml; charset=utf-8` can never bypass SVG sanitization.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use vundabar_metadata::{base_mime, is_raster_image_mime, sniff_image_mime};

use super::urlpath::{normalize_path, percent_encode_path};

pub use super::sanitize_svg::{MAX_SVG_BYTES, SvgError, sanitize_svg, sanitize_svg_bytes};

// ---------------------------------------------------------------------------
// MIME dispatch helpers (always normalize via base_mime first)
// ---------------------------------------------------------------------------

/// Whether a MIME type must be treated as SVG after normalizing parameters.
#[must_use]
pub fn is_svg_mime(mime: &str) -> bool {
    base_mime(mime) == "image/svg+xml"
}

/// Whether a MIME type is an HTML/XHTML document.
#[must_use]
pub fn is_html_mime(mime: &str) -> bool {
    matches!(
        base_mime(mime).as_str(),
        "text/html" | "application/xhtml+xml"
    )
}

/// Whether a MIME type is a raster image format safe to serve as artwork/page
/// bytes (SVG excluded).
#[must_use]
pub fn is_raster_mime(mime: &str) -> bool {
    is_raster_image_mime(mime)
}

// ---------------------------------------------------------------------------
// HTML sanitizer
// ---------------------------------------------------------------------------

/// Context that lets the sanitizer rewrite relative `<img src>` references in
/// an EPUB chapter to `/api/v1/read/works/{work_id}/resources/{resolved}`.
#[derive(Debug, Clone)]
pub struct ResourceRewrite {
    /// Work id used in the rewritten URL.
    pub work_id: i64,
    /// Directory of the chapter document relative to the OPF directory
    /// (`"text"` for `text/chapter2.xhtml`); used to resolve `../images/x.svg`.
    pub chapter_dir: String,
    /// Resource hrefs (relative to the OPF directory) extracted from the EPUB.
    pub resources: HashSet<String>,
}

/// Options for [`sanitize_html_fragment`].
#[derive(Debug, Clone, Default)]
pub struct HtmlContext {
    /// Rewrite relative `<img src>` to same-origin `/api/.../resources/...`
    /// URLs. When `None`, all non-`/api/...` image sources are stripped.
    pub rewrite: Option<ResourceRewrite>,
}

/// Tags whose entire content is removed (not just the tags). Complements
/// ammonia's defaults (script/style) with every executable/embedded element.
const CLEAN_CONTENT_TAGS: &[&str] = &[
    "script",
    "style",
    "iframe",
    "object",
    "embed",
    "form",
    "input",
    "button",
    "select",
    "textarea",
    "noscript",
    "template",
    "svg",
    "math",
    "canvas",
    "audio",
    "video",
    "source",
    "track",
    "applet",
    "frame",
    "frameset",
    "noframes",
    "title",
    "head",
    "meta",
    "link",
    "base",
    "xmp",
    "plaintext",
    "listing",
    "option",
    "optgroup",
    "fieldset",
    "legend",
    "dialog",
    "menu",
    "menuitem",
];

/// Safe image URL rewriting for sanitized HTML.
fn sanitize_img_src(value: &str, rewrite: Option<&ResourceRewrite>) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
        return None;
    }
    // Already-rewritten same-origin API resources are allowed as-is.
    if trimmed.starts_with("/api/") {
        return Some(trimmed.to_owned());
    }
    if trimmed.starts_with('/') {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("data:") || lower.starts_with("http:") || lower.starts_with("https:") {
        return None;
    }
    let Some(rewrite) = rewrite else {
        return None;
    };
    let cleaned = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    if cleaned.is_empty() {
        return None;
    }
    let target = normalize_path(&rewrite.chapter_dir, cleaned);
    if target.is_empty() || !rewrite.resources.contains(&target) {
        return None;
    }
    Some(format!(
        "/api/v1/read/works/{}/resources/{}",
        rewrite.work_id,
        percent_encode_path(&target)
    ))
}

/// Whether an `<a href>` is same-origin, a fragment or `http(s)`/`mailto`/`tel`.
fn safe_link_href(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.starts_with("//") {
        return false;
    }
    if trimmed.starts_with('#') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(colon) = lower.find(':') {
        let scheme_region = &lower[..colon];
        if !scheme_region.contains(['/', '?', '#']) {
            return matches!(scheme_region, "http" | "https" | "mailto" | "tel");
        }
    }
    true
}

/// Sanitize an HTML fragment (or body content) and return safe HTML.
#[must_use]
pub fn sanitize_html_fragment(input: &str, ctx: &HtmlContext) -> String {
    let mut clean_tags: HashSet<&'static str> = CLEAN_CONTENT_TAGS.iter().copied().collect();
    clean_tags.extend(["script", "style"]);
    let rewrite = ctx.rewrite.clone();
    let mut builder = ammonia::Builder::new();
    builder
        .clean_content_tags(clean_tags)
        .link_rel(Some("noopener noreferrer"))
        .strip_comments(true)
        .generic_attributes(["lang", "title", "dir"].into_iter().collect::<HashSet<_>>())
        .tag_attributes(HashMap::new())
        .add_tag_attributes("a", &["href", "hreflang"])
        .add_tag_attributes("img", &["src", "alt", "width", "height"])
        .add_tag_attributes("td", &["colspan", "rowspan", "headers"])
        .add_tag_attributes("th", &["colspan", "rowspan", "headers", "scope"])
        .add_tag_attributes("ol", &["start"])
        .add_tag_attributes("blockquote", &["cite"])
        .add_tag_attributes("q", &["cite"])
        .add_tag_attributes("col", &["span", "width"])
        .add_tag_attributes("colgroup", &["span", "width"])
        .attribute_filter(move |element, attribute, value| {
            let element = element.to_ascii_lowercase();
            let attribute = attribute.to_ascii_lowercase();
            if attribute.starts_with("on") || attribute == "style" {
                return None;
            }
            if element == "img" && attribute == "src" {
                return sanitize_img_src(value, rewrite.as_ref()).map(Cow::Owned);
            }
            if element == "a" && attribute == "href" {
                return if safe_link_href(value) {
                    Some(Cow::Borrowed(value))
                } else {
                    None
                };
            }
            Some(Cow::Borrowed(value))
        });
    builder.clean(input).to_string()
}

/// Sanitize an HTML document (e.g. a raw `.html` file): only its body content
/// survives, sanitized as a fragment.
#[must_use]
pub fn sanitize_html_document(input: &str) -> String {
    let body = extract_html_body(input);
    sanitize_html_fragment(body, &HtmlContext::default())
}

/// Extract the inner HTML of `<body>...</body>` (case-insensitive), falling
/// back to the whole input when there is no body element.
#[must_use]
pub fn extract_html_body(input: &str) -> &str {
    let Some(body_open) = find_ci(input, "<body") else {
        return input;
    };
    let Some(gt) = input[body_open..].find('>') else {
        return input;
    };
    let content_start = body_open + gt + 1;
    if let Some(close) = find_ci(&input[content_start..], "</body") {
        &input[content_start..content_start + close]
    } else {
        &input[content_start..]
    }
}

/// ASCII case-insensitive substring search returning a byte offset.
#[must_use]
pub fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    let first = needle[0].to_ascii_lowercase();
    for start in 0..=(hay.len() - needle.len()) {
        if hay[start].to_ascii_lowercase() != first {
            continue;
        }
        if hay[start..start + needle.len()]
            .iter()
            .zip(needle)
            .all(|(a, b)| a.to_ascii_lowercase() == b.to_ascii_lowercase())
        {
            return Some(start);
        }
    }
    None
}

/// Escape text for safe inclusion in HTML element content.
#[must_use]
pub fn html_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';').filter(|semi| *semi <= 10) else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        let replacement: Option<char> = match entity {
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
                if let Some(hex) = entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = entity.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        match replacement {
            Some(ch) => out.push(ch),
            None => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// Convert sanitized HTML to plain text (tags stripped, common entities
/// decoded). Used for word counts and search snippets.
#[must_use]
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            other if !in_tag => out.push(other),
            _ => {}
        }
    }
    decode_entities(&out)
}

/// Count words in an HTML fragment (whitespace-separated tokens of the plain
/// text). Deterministic and cheap; used for `read_chapters.word_count`,
/// `read_works.word_count` and `chapter_cache.word_count`.
#[must_use]
pub fn count_words(html: &str) -> i64 {
    let count = html_to_text(html)
        .split_whitespace()
        .filter(|token| token.chars().any(char::is_alphanumeric))
        .count();
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// Sniffed raster MIME for a fetched image, or `None` when the bytes are not a
/// safe raster image (SVG/HTML/unknown).
#[must_use]
pub fn sniff_raster_mime(bytes: &[u8]) -> Option<&'static str> {
    sniff_image_mime(bytes).filter(|mime| is_raster_image_mime(mime))
}

#[cfg(test)]
#[path = "sanitize_tests.rs"]
mod tests;
