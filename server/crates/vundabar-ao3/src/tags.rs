//! AO3 tag autocomplete, live tag search, and per-tag works browsing.
//!
//! All upstream requests share [`Ao3Client`]'s rate governor, retry policy,
//! SSRF guard and optional FlareSolverr bridge. Tag path segments follow AO3's
//! path escaping (`/` -> `*s*`, `&` -> `*a*`, `.` -> `*d*`, `?` -> `*q*`,
//! `#` -> `*h*`) before UTF-8 percent encoding.

use std::collections::HashSet;
use std::sync::LazyLock;

use scraper::{Html, Selector};
use serde_json::Value;
use vundabar_types::{Ao3TagEntry, Ao3WorkCard};

use crate::client::{Ao3Client, Ao3Error, Ao3Query, ao3_rating_id, ao3_sort_column, encode_query};
use crate::parser::parse_search_results_doc;

static TAG_LIST_ITEM_SELECTOR: LazyLock<Option<Selector>> =
    LazyLock::new(|| Selector::parse("ol.tag.index li, ul.tags li").ok());
static TAG_LINK_SELECTOR: LazyLock<Option<Selector>> =
    LazyLock::new(|| Selector::parse("a.tag").ok());
static TAG_CANONICAL_SELECTOR: LazyLock<Option<Selector>> =
    LazyLock::new(|| Selector::parse("span.canonical").ok());
static TAG_WORKS_HEADING_SELECTOR: LazyLock<Option<Selector>> =
    LazyLock::new(|| Selector::parse("h2.heading").ok());

/// Parsed result of an AO3 `/tags/{tag}/works` listing page.
#[derive(Debug, Clone, PartialEq)]
pub struct Ao3TagWorksPage {
    pub canonical_tag: Option<String>,
    pub total: Option<i64>,
    pub works: Vec<Ao3WorkCard>,
}

/// Normalize an autocomplete or filter tag kind to one of AO3's supported
/// endpoints (`tag`, `fandom`, `relationship`, `character`, `freeform`, `pseud`).
#[must_use]
pub fn normalize_tag_kind(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "tag" | "all" | "any" => Some("tag"),
        "fandom" | "fandoms" => Some("fandom"),
        "relationship" | "relationships" => Some("relationship"),
        "character" | "characters" => Some("character"),
        "freeform" | "freeforms" | "additional" | "additional_tag" | "additional tags" => {
            Some("freeform")
        }
        "pseud" | "author" | "creator" => Some("pseud"),
        _ => None,
    }
}

/// Map a normalized tag kind to AO3's `tag_search[type]` parameter value.
#[must_use]
fn ao3_tag_search_type(kind: &str) -> Option<&'static str> {
    match kind {
        "fandom" => Some("Fandom"),
        "relationship" => Some("Relationship"),
        "character" => Some("Character"),
        "freeform" => Some("Freeform"),
        _ => None,
    }
}

/// Encode an AO3 tag name for `/tags/{segment}/works`.
///
/// AO3 substitutes reserved punctuation before percent-encoding path segments:
/// `/` → `*s*`, `&` → `*a*`, `.` → `*d*`, `?` → `*q*`, `#` → `*h*`.
#[must_use]
pub fn ao3_encode_tag_segment(tag: &str) -> String {
    let mut substituted = String::with_capacity(tag.len() + 8);
    for ch in tag.trim().chars() {
        match ch {
            '/' => substituted.push_str("*s*"),
            '&' => substituted.push_str("*a*"),
            '.' => substituted.push_str("*d*"),
            '?' => substituted.push_str("*q*"),
            '#' => substituted.push_str("*h*"),
            other => substituted.push(other),
        }
    }
    let mut encoded = String::with_capacity(substituted.len() + 12);
    for byte in substituted.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'~' | b'*' => {
                encoded.push(byte as char);
            }
            other => {
                encoded.push('%');
                encoded.push_str(&format!("{other:02X}"));
            }
        }
    }
    encoded
}

/// Build the `/tags/{tag}/works` path with optional filter/sort/page parameters.
#[must_use]
pub fn tag_works_path(tag: &str, query: &Ao3Query) -> String {
    let encoded_tag = ao3_encode_tag_segment(tag);
    let mut parts: Vec<String> = Vec::new();
    if let Some(q) = query.q.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!(
            "work_search[search_within_results]={}",
            encode_query(q)
        ));
    }
    if let Some(extra_tag) = query
        .tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!(
            "work_search[other_tag_names]={}",
            encode_query(extra_tag)
        ));
    }
    if let Some(rating) = query
        .rating
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!(
            "include_work_search[rating_ids][]={}",
            encode_query(ao3_rating_id(rating))
        ));
    }
    if let Some(sort) = query
        .sort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!(
            "work_search[sort_column]={}",
            encode_query(ao3_sort_column(sort))
        ));
    }
    let page = query.page_or_first();
    if page > 1 {
        parts.push(format!("page={page}"));
    }
    if parts.is_empty() {
        format!("/tags/{encoded_tag}/works")
    } else {
        format!("/tags/{encoded_tag}/works?{}", parts.join("&"))
    }
}

/// Parse AO3's `/autocomplete/{kind}.json` response (`[{"id":"...","name":"..."}]`).
#[must_use]
pub fn parse_autocomplete_json(body: &str, kind: &str) -> Vec<Ao3TagEntry> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let normalized_kind = normalize_tag_kind(kind).unwrap_or("tag").to_owned();
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let name = match &item {
            Value::String(s) => s.trim(),
            Value::Object(map) => map
                .get("name")
                .and_then(Value::as_str)
                .or_else(|| map.get("id").and_then(Value::as_str))
                .map(str::trim)
                .unwrap_or(""),
            _ => "",
        };
        if name.is_empty() {
            continue;
        }
        let lower = name.to_lowercase();
        if !seen.insert(lower) {
            continue;
        }
        out.push(Ao3TagEntry {
            name: name.to_owned(),
            kind: normalized_kind.clone(),
            canonical: true,
            canonical_name: None,
            work_count: None,
            use_count: 1,
            source: "autocomplete".to_owned(),
        });
    }
    out
}

/// Parse AO3's `/tags/search` HTML listing into tag entries (preserving kind,
/// canonical flag and trailing `(count)` work count when present).
#[must_use]
pub fn parse_tag_search_results(html: &str, default_kind: &str) -> Vec<Ao3TagEntry> {
    let doc = Html::parse_document(html);
    let Some(li_sel) = TAG_LIST_ITEM_SELECTOR.as_ref() else {
        return Vec::new();
    };
    let Some(a_sel) = TAG_LINK_SELECTOR.as_ref() else {
        return Vec::new();
    };
    let Some(span_sel) = TAG_CANONICAL_SELECTOR.as_ref() else {
        return Vec::new();
    };
    let fallback_kind = normalize_tag_kind(default_kind).unwrap_or("tag");
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in doc.select(li_sel) {
        let Some(link) = item.select(a_sel).next() else {
            continue;
        };
        let name = collapse_ws(&link.text().collect::<Vec<_>>().join(" "));
        if name.is_empty() {
            continue;
        }
        let full_text = collapse_ws(&item.text().collect::<Vec<_>>().join(" "));
        let detected_kind = detect_kind_prefix(&full_text).unwrap_or(fallback_kind);
        let canonical = item.select(span_sel).next().is_some();
        let work_count = extract_trailing_count(&full_text);
        let dedupe_key = (detected_kind.to_owned(), name.to_lowercase());
        if !seen.insert(dedupe_key) {
            continue;
        }
        out.push(Ao3TagEntry {
            name,
            kind: detected_kind.to_owned(),
            canonical,
            canonical_name: None,
            work_count,
            use_count: 1,
            source: "tag_search".to_owned(),
        });
    }
    out
}

/// Parse an AO3 `/tags/{tag}/works` page: works list (reusing the shared search
/// card parser) plus optional canonical tag name and total work count.
#[must_use]
pub fn parse_tag_works_page(html: &str) -> Ao3TagWorksPage {
    let doc = Html::parse_document(html);
    let works = parse_search_results_doc(&doc);
    let mut canonical_tag = None;
    let mut total = None;
    if let Some(h2_sel) = TAG_WORKS_HEADING_SELECTOR.as_ref() {
        let tag_sel = TAG_LINK_SELECTOR.as_ref();
        for heading in doc.select(h2_sel) {
            let text = collapse_ws(&heading.text().collect::<Vec<_>>().join(" "));
            if let Some(count) = extract_works_total(&text) {
                total = Some(count);
            }
            if canonical_tag.is_none()
                && let Some(sel) = tag_sel
                && let Some(a) = heading.select(sel).next()
            {
                let name = collapse_ws(&a.text().collect::<Vec<_>>().join(" "));
                if !name.is_empty() {
                    canonical_tag = Some(name);
                }
            }
            if canonical_tag.is_some() && total.is_some() {
                break;
            }
        }
    }
    Ao3TagWorksPage {
        canonical_tag,
        total,
        works,
    }
}

impl Ao3Client {
    /// Fetch live tag autocomplete suggestions from AO3 (`/autocomplete/{kind}.json`).
    pub async fn autocomplete(
        &self,
        kind: &str,
        term: &str,
        cookie_header: Option<&str>,
    ) -> Result<Vec<Ao3TagEntry>, Ao3Error> {
        let trimmed = term.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let kind = normalize_tag_kind(kind).unwrap_or("tag");
        let url = format!(
            "{}/autocomplete/{kind}.json?term={}",
            self.base_url(),
            encode_query(trimmed)
        );
        let body = self
            .get_with_accept(
                &url,
                cookie_header,
                "application/json, text/javascript, */*; q=0.01",
            )
            .await?;
        Ok(parse_autocomplete_json(&body, kind))
    }

    /// Perform a live AO3 tag search (`/tags/search?tag_search[name]=...`).
    pub async fn search_tags(
        &self,
        query: &str,
        kind: Option<&str>,
        cookie_header: Option<&str>,
    ) -> Result<Vec<Ao3TagEntry>, Ao3Error> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let norm_kind = kind.and_then(normalize_tag_kind).unwrap_or("tag");
        let mut params = vec![format!("tag_search[name]={}", encode_query(trimmed))];
        if let Some(ao3_type) = ao3_tag_search_type(norm_kind) {
            params.push(format!("tag_search[type]={ao3_type}"));
        }
        params.push("tag_search[sort_column]=uses".to_owned());
        params.push("tag_search[sort_direction]=desc".to_owned());
        let url = format!("{}/tags/search?{}", self.base_url(), params.join("&"));
        let html = self.get_html(&url, cookie_header).await?;
        Ok(parse_tag_search_results(&html, norm_kind))
    }

    /// Fetch works listed under a specific AO3 tag (`/tags/{tag}/works`).
    pub async fn fetch_tag_works(
        &self,
        tag: &str,
        query: &Ao3Query,
        cookie_header: Option<&str>,
    ) -> Result<Ao3TagWorksPage, Ao3Error> {
        let path = tag_works_path(tag, query);
        let url = format!("{}{path}", self.base_url());
        let html = self.get_html(&url, cookie_header).await?;
        Ok(parse_tag_works_page(&html))
    }
}

fn collapse_ws(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn detect_kind_prefix(text: &str) -> Option<&'static str> {
    let lower = text.trim_start().to_ascii_lowercase();
    if lower.starts_with("fandom:") {
        Some("fandom")
    } else if lower.starts_with("relationship:") {
        Some("relationship")
    } else if lower.starts_with("character:") {
        Some("character")
    } else if lower.starts_with("freeform:") || lower.starts_with("additional tag:") {
        Some("freeform")
    } else {
        None
    }
}

/// Extract trailing `(1,234)` work count from a tag search row.
fn extract_trailing_count(text: &str) -> Option<i64> {
    let trimmed = text.trim_end();
    let open = trimmed.rfind('(')?;
    let close = trimmed.rfind(')')?;
    if close <= open + 1 || close + 1 != trimmed.len() {
        return None;
    }
    let digits: String = trimmed[open + 1..close]
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<i64>().ok()
}

/// Extract total work count from headings like `"1 - 20 of 1,234 Works in Fluff"`
/// or `"42 Works in Fluff"`.
fn extract_works_total(text: &str) -> Option<i64> {
    let lower = text.to_ascii_lowercase();
    let idx = lower.find(" work")?;
    let before = text[..idx].trim_end();
    let token = before.split_whitespace().last()?;
    let digits: String = token.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<i64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_ao3_tag_special_punctuation() {
        assert_eq!(
            ao3_encode_tag_segment("A/B & C.D?E#F"),
            "A*s*B%20*a*%20C*d*D*q*E*h*F"
        );
        assert_eq!(
            tag_works_path("Slow Burn", &Ao3Query::default()),
            "/tags/Slow%20Burn/works"
        );
    }

    #[test]
    fn parses_autocomplete_json_and_deduplicates() {
        let json = r#"[
            {"id": "Fluff", "name": "Fluff"},
            {"id": "fluff", "name": "fluff"},
            {"id": "Fluff and Angst", "name": "Fluff and Angst"}
        ]"#;
        let hits = parse_autocomplete_json(json, "freeform");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].name, "Fluff");
        assert_eq!(hits[0].kind, "freeform");
        assert!(hits[0].canonical);
        assert_eq!(hits[1].name, "Fluff and Angst");
    }

    #[test]
    fn parses_tag_search_html_counts_and_kinds() {
        let html = r#"<ol class="tag index group">
            <li><span class="canonical">Fandom: <a class="tag" href="/tags/Original%20Work">Original Work</a> (42,100)</span></li>
            <li><span>Freeform: <a class="tag" href="/tags/Slow%20Burn">Slow Burn</a> (1850)</span></li>
        </ol>"#;
        let tags = parse_tag_search_results(html, "tag");
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].name, "Original Work");
        assert_eq!(tags[0].kind, "fandom");
        assert!(tags[0].canonical);
        assert_eq!(tags[0].work_count, Some(42_100));
        assert_eq!(tags[1].name, "Slow Burn");
        assert_eq!(tags[1].kind, "freeform");
        assert!(!tags[1].canonical);
        assert_eq!(tags[1].work_count, Some(1850));
    }

    #[test]
    fn parses_tag_works_heading_and_cards() {
        let html = r#"
            <h2 class="heading">1 - 20 of 1,234 Works in <a class="tag" href="/tags/Fluff">Fluff</a></h2>
            <ol class="work index group">
              <li class="work-77 work blurb group">
                <h4 class="heading"><a href="/works/77">Sunny Day</a></h4>
                <a rel="author" href="/users/alice">alice</a>
                <ul class="tags"><li><a class="tag">Fluff</a></li></ul>
                <dl class="stats"><dt class="words">Words:</dt><dd class="words">900</dd></dl>
              </li>
            </ol>
        "#;
        let parsed = parse_tag_works_page(html);
        assert_eq!(parsed.canonical_tag.as_deref(), Some("Fluff"));
        assert_eq!(parsed.total, Some(1234));
        assert_eq!(parsed.works.len(), 1);
        assert_eq!(parsed.works[0].ao3_id, "77");
    }
}
