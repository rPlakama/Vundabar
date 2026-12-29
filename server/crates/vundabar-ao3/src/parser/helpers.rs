//! Shared selector/text helpers and AO3 tag classification for the parser
//! submodules.

use std::collections::HashMap;
use std::sync::LazyLock;

use parking_lot::RwLock;
use scraper::{ElementRef, Html, Selector};

pub(super) const MAX_SUMMARY_CHARS: usize = 2000;
pub(super) const MAX_SEARCH_SUMMARY_CHARS: usize = 1200;

static SELECTOR_CACHE: LazyLock<RwLock<HashMap<&'static str, Option<Selector>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

pub(super) fn with_selector<R>(css: &'static str, f: impl FnOnce(&Selector) -> R) -> Option<R> {
    if let Some(entry) = SELECTOR_CACHE.read().get(css) {
        return entry.as_ref().map(f);
    }
    let compiled = Selector::parse(css).ok();
    {
        let mut cache = SELECTOR_CACHE.write();
        cache.entry(css).or_insert(compiled);
    }
    SELECTOR_CACHE
        .read()
        .get(css)
        .and_then(Option::as_ref)
        .map(f)
}

pub(super) fn select_first<'a>(doc: &'a Html, css: &'static str) -> Option<ElementRef<'a>> {
    with_selector(css, |sel| doc.select(sel).next()).flatten()
}

pub(super) fn select_all<'a>(doc: &'a Html, css: &'static str) -> Vec<ElementRef<'a>> {
    with_selector(css, |sel| doc.select(sel).collect()).unwrap_or_default()
}

pub(super) fn text_of(element: &ElementRef<'_>) -> String {
    let joined: Vec<String> = element
        .text()
        .map(|fragment| fragment.trim().to_owned())
        .filter(|fragment| !fragment.is_empty())
        .collect();
    collapse_ws(&joined.join(" "))
}

pub(super) fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn first_text(doc: &Html, selectors: &[&'static str]) -> Option<String> {
    for &css in selectors {
        if let Some(element) = select_first(doc, css) {
            let text = text_of(&element);
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

pub(super) fn texts(doc: &Html, selectors: &[&'static str]) -> Vec<String> {
    for &css in selectors {
        let values: Vec<String> = select_all(doc, css)
            .iter()
            .map(text_of)
            .filter(|text| !text.is_empty())
            .collect();
        if !values.is_empty() {
            return values;
        }
    }
    Vec::new()
}

pub(super) fn texts_multi(doc: &Html, selectors: &[&'static str]) -> Vec<String> {
    let mut out = Vec::new();
    for &css in selectors {
        for element in select_all(doc, css) {
            let text = text_of(&element);
            if !text.is_empty() {
                out.push(text);
            }
        }
    }
    out
}

pub(super) fn first_text_in(
    element: &ElementRef<'_>,
    selectors: &[&'static str],
) -> Option<String> {
    for &css in selectors {
        let found = with_selector(css, |sel| {
            element
                .select(sel)
                .map(|node| text_of(&node))
                .find(|text| !text.is_empty())
        })
        .flatten();
        if found.is_some() {
            return found;
        }
    }
    None
}

pub(super) fn texts_in(element: &ElementRef<'_>, selectors: &[&'static str]) -> Vec<String> {
    for &css in selectors {
        let values = with_selector(css, |sel| {
            element
                .select(sel)
                .map(|found| text_of(&found))
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
        if !values.is_empty() {
            return values;
        }
    }
    Vec::new()
}

pub(super) fn first_element_html(doc: &Html, selectors: &[&'static str]) -> Option<String> {
    for &css in selectors {
        if let Some(element) = select_first(doc, css) {
            let html = element.html();
            if !html.trim().is_empty() {
                return Some(html);
            }
        }
    }
    None
}

pub(super) fn unique(values: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for value in values {
        if !out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&value))
        {
            out.push(value);
        }
    }
    out
}

pub(super) fn first_int(text: &str) -> Option<i64> {
    let mut started = false;
    let mut digits = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            started = true;
            digits.push(ch);
        } else if ch == ',' && started {
            continue;
        } else if started {
            break;
        }
    }
    if digits.is_empty() {
        None
    } else {
        digits.parse::<i64>().ok()
    }
}

pub(super) fn strip_leading_number(text: &str) -> String {
    let trimmed = text.trim();
    if let Some((prefix, rest)) = trimmed.split_once(". ")
        && !prefix.is_empty()
        && prefix.chars().all(|c| c.is_ascii_digit())
    {
        return rest.trim().to_owned();
    }
    trimmed.to_owned()
}

pub(super) fn strip_leading_label(text: &str, label: &str) -> String {
    let trimmed = text.trim();
    match trimmed.get(..label.len()) {
        Some(prefix) if prefix.eq_ignore_ascii_case(label) => {
            trimmed.get(label.len()..).unwrap_or("").trim().to_owned()
        }
        _ => trimmed.to_owned(),
    }
}

pub(super) fn strip_site_suffix(title: &str) -> String {
    let title = title.trim();
    for suffix in [" | Archive of Our Own", " - Archive of Our Own"] {
        if let Some(stripped) = title.strip_suffix(suffix) {
            return stripped.trim().to_owned();
        }
    }
    title.to_owned()
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let end = text
        .char_indices()
        .nth(max_chars)
        .map_or(text.len(), |(idx, _)| idx);
    format!("{}…", &text[..end])
}

const RATINGS: [&str; 5] = [
    "not rated",
    "general audiences",
    "teen and up audiences",
    "mature",
    "explicit",
];
const WARNINGS: [&str; 6] = [
    "no archive warnings apply",
    "graphic depictions of violence",
    "major character death",
    "rape/non-con",
    "underage",
    "creator chose not to use archive warnings",
];
const CATEGORIES: [&str; 6] = ["f/f", "f/m", "gen", "m/m", "multi", "other"];

/// Split AO3's flat tag list into freeform `tags` plus the dedicated rating /
/// warnings / category fields.
pub(super) fn split_tags(
    raw: Vec<String>,
) -> (Vec<String>, Option<String>, Vec<String>, Option<String>) {
    let mut tags = Vec::new();
    let mut rating: Option<String> = None;
    let mut warnings: Vec<String> = Vec::new();
    let mut category: Option<String> = None;
    for tag in raw {
        let lower = tag.to_ascii_lowercase();
        if RATINGS.contains(&lower.as_str()) {
            if rating.is_none() {
                rating = Some(tag);
            }
        } else if WARNINGS.contains(&lower.as_str()) {
            if !warnings.iter().any(|w| w.eq_ignore_ascii_case(&tag)) {
                warnings.push(tag);
            }
        } else if CATEGORIES.contains(&lower.as_str()) {
            if category.is_none() {
                category = Some(tag);
            }
        } else {
            tags.push(tag);
        }
    }
    (tags, rating, warnings, category)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_classification_splits_dedicated_fields() {
        let (tags, rating, warnings, category) = split_tags(vec![
            "Mature".into(),
            "Major Character Death".into(),
            "F/M".into(),
            "Slow Burn".into(),
        ]);
        assert_eq!(tags, vec!["Slow Burn"]);
        assert_eq!(rating.as_deref(), Some("Mature"));
        assert_eq!(warnings, vec!["Major Character Death"]);
        assert_eq!(category.as_deref(), Some("F/M"));
    }

    #[test]
    fn numeric_and_text_helpers() {
        assert_eq!(first_int("3/10"), Some(3));
        assert_eq!(first_int("1,234"), Some(1234));
        assert_eq!(first_int("none"), None);
        assert_eq!(strip_leading_number("12. Chapter Twelve"), "Chapter Twelve");
        assert_eq!(strip_leading_number("Chapter"), "Chapter");
        assert_eq!(strip_leading_label("Rating: Mature", "Rating:"), "Mature");
        assert_eq!(strip_leading_label("Teen", "Rating:"), "Teen");
        assert_eq!(strip_site_suffix("My Work | Archive of Our Own"), "My Work");
        assert_eq!(truncate_chars("abcdef", 3), "abc…");
        assert_eq!(truncate_chars("abc", 3), "abc");
    }
}
