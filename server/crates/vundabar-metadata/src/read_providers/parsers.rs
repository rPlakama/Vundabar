//! Tolerant response parsers for Read metadata providers.
//!
//! Each provider maps its JSON payload into [`IdentifyCandidate`] records and
//! never fails the whole search on an unexpected shape: unparseable items are
//! skipped. Fields are normalized here (HTML stripped from overviews, cover
//! URLs returned as candidates only, provider ids as strings) and every
//! provider tags its media-format hint (`manga`, `novel`, `book`, ...) so the
//! matcher can align kind and avoid e.g. a manga entry winning a novel query.
//! Search, by-id (provider URL / `provider:id`) and ISBN payload shapes are
//! all accepted by the same tolerant parsers.

use serde_json::Value;
use vundabar_types::{IdentifyCandidate, MetadataProviderId};

const MAX_OVERVIEW_CHARS: usize = 4000;
const RANOBEDB_IMAGE_BASE: &str = "https://images.ranobedb.org";

#[allow(
    clippy::too_many_arguments,
    reason = "candidate field mapping helper mirrors the DTO fields"
)]
fn make_candidate(
    provider: MetadataProviderId,
    provider_id: String,
    title: String,
    authors: Vec<String>,
    year: Option<i32>,
    overview: Option<String>,
    cover_url: Option<String>,
    format_hint: Option<&str>,
) -> IdentifyCandidate {
    IdentifyCandidate {
        provider,
        provider_id,
        title,
        authors,
        year,
        overview: overview.map(|text| truncate_chars(strip_html(&text), MAX_OVERVIEW_CHARS)),
        cover_url,
        score: 0.0,
        format_hint: format_hint.map(|hint| hint.trim().to_ascii_lowercase()),
        media_fallback: false,
    }
}

fn as_year(value: Option<&Value>) -> Option<i32> {
    let raw = value.and_then(value_as_i64)?;
    let year = if raw > 9999 { raw / 10_000 } else { raw };
    i32::try_from(year)
        .ok()
        .filter(|year| (1000..=2999).contains(year))
}

// ---------------------------------------------------------------------------
// OpenLibrary
// ---------------------------------------------------------------------------

pub(super) fn parse_openlibrary(value: &Value, limit: usize) -> Vec<IdentifyCandidate> {
    let Some(docs) = value.get("docs").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for doc in docs {
        if out.len() >= limit {
            break;
        }
        let Some(key) = doc.get("key").and_then(Value::as_str) else {
            continue;
        };
        let provider_id = key
            .trim_start_matches('/')
            .trim_start_matches("works/")
            .trim_start_matches("books/")
            .to_owned();
        let Some(title) = nonempty(doc.get("title").and_then(Value::as_str)) else {
            continue;
        };
        if provider_id.is_empty() {
            continue;
        }
        let authors = string_list(doc.get("author_name"));
        let year = as_year(doc.get("first_publish_year"));
        let overview =
            text_value(doc.get("first_sentence")).or_else(|| text_value(doc.get("subtitle")));
        let cover_url = doc
            .get("cover_i")
            .and_then(value_as_i64)
            .filter(|id| *id > 0)
            .map(|id| format!("https://covers.openlibrary.org/b/id/{id}-M.jpg"));
        out.push(make_candidate(
            MetadataProviderId::Openlibrary,
            provider_id,
            title,
            authors,
            year,
            overview,
            cover_url,
            Some("book"),
        ));
    }
    out
}

/// Parse a `/works/{id}.json` payload (direct provider URL / `provider:id`).
pub(super) fn parse_openlibrary_work(
    value: &Value,
    authors: Vec<String>,
) -> Option<IdentifyCandidate> {
    let key = value.get("key").and_then(Value::as_str).unwrap_or("");
    let provider_id = key
        .trim_start_matches('/')
        .trim_start_matches("works/")
        .trim_start_matches("books/")
        .to_owned();
    let title = nonempty(value.get("title").and_then(Value::as_str))?;
    if provider_id.is_empty() {
        return None;
    }
    let year = as_year(value.get("first_publish_year")).or_else(|| {
        value
            .get("first_publish_date")
            .and_then(Value::as_str)
            .and_then(|date| date.get(..4))
            .and_then(|year| year.parse::<i32>().ok())
            .filter(|year| (1000..=2999).contains(year))
    });
    let overview = match value.get("description") {
        Some(Value::String(text)) => nonempty(Some(text)),
        Some(Value::Object(map)) => map
            .get("value")
            .and_then(Value::as_str)
            .and_then(|text| nonempty(Some(text))),
        _ => None,
    };
    let cover_url = value
        .get("covers")
        .and_then(Value::as_array)
        .and_then(|covers| covers.iter().filter_map(value_as_i64).find(|id| *id > 0))
        .map(|id| format!("https://covers.openlibrary.org/b/id/{id}-M.jpg"));
    Some(make_candidate(
        MetadataProviderId::Openlibrary,
        provider_id,
        title,
        authors,
        year,
        overview,
        cover_url,
        Some("book"),
    ))
}

// ---------------------------------------------------------------------------
// AniList (GraphQL search + by-id)
// ---------------------------------------------------------------------------

fn anilist_items(value: &Value) -> Vec<&Value> {
    if let Some(media) = value.pointer("/data/Page/media").and_then(Value::as_array) {
        return media.iter().collect();
    }
    match value.pointer("/data/Media") {
        Some(single @ Value::Object(_)) => vec![single],
        _ => Vec::new(),
    }
}

pub(super) fn parse_anilist(value: &Value, limit: usize) -> Vec<IdentifyCandidate> {
    let mut out = Vec::new();
    for item in anilist_items(value) {
        if out.len() >= limit {
            break;
        }
        let Some(provider_id) = item.get("id").and_then(value_as_string) else {
            continue;
        };
        let title = item
            .get("title")
            .and_then(|title| {
                ["english", "romaji", "native"]
                    .iter()
                    .find_map(|key| nonempty(title.get(*key).and_then(Value::as_str)))
            })
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let authors = item
            .pointer("/staff/nodes")
            .and_then(Value::as_array)
            .map(|nodes| {
                nodes
                    .iter()
                    .filter_map(|node| {
                        node.pointer("/name/full")
                            .and_then(Value::as_str)
                            .and_then(|s| nonempty(Some(s)))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let year = as_year(item.pointer("/startDate/year"));
        let overview = item
            .get("description")
            .and_then(Value::as_str)
            .and_then(|s| nonempty(Some(s)));
        let cover_url = item.get("coverImage").and_then(|cover| {
            ["large", "medium"]
                .iter()
                .find_map(|key| nonempty(cover.get(*key).and_then(Value::as_str)))
        });
        let format_hint = item
            .get("format")
            .and_then(Value::as_str)
            .and_then(|format| nonempty(Some(format)));
        out.push(make_candidate(
            MetadataProviderId::Anilist,
            provider_id,
            title,
            authors,
            year,
            overview,
            cover_url,
            format_hint.as_deref(),
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// MangaDex (search list + single-manga by-id)
// ---------------------------------------------------------------------------

fn mangadex_items(value: &Value) -> Vec<&Value> {
    match value.get("data") {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(single @ Value::Object(_)) => vec![single],
        _ => Vec::new(),
    }
}

pub(super) fn parse_mangadex(value: &Value, limit: usize) -> Vec<IdentifyCandidate> {
    let mut out = Vec::new();
    for item in mangadex_items(value) {
        if out.len() >= limit {
            break;
        }
        let Some(provider_id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(attrs) = item.get("attributes") else {
            continue;
        };
        let title = language_map_text(attrs.get("title")).unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let authors = item
            .get("relationships")
            .and_then(Value::as_array)
            .map(|rels| {
                rels.iter()
                    .filter(|rel| rel.get("type").and_then(Value::as_str) == Some("author"))
                    .filter_map(|rel| {
                        rel.pointer("/attributes/name")
                            .and_then(Value::as_str)
                            .and_then(|s| nonempty(Some(s)))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let year = as_year(attrs.get("year"));
        let overview = language_map_text(attrs.get("description"));
        let cover_file = item
            .get("relationships")
            .and_then(Value::as_array)
            .and_then(|rels| {
                rels.iter()
                    .find(|rel| rel.get("type").and_then(Value::as_str) == Some("cover_art"))
                    .and_then(|rel| rel.pointer("/attributes/fileName"))
                    .and_then(Value::as_str)
            });
        let cover_url = cover_file
            .map(|file| format!("https://uploads.mangadex.org/covers/{provider_id}/{file}"));
        out.push(make_candidate(
            MetadataProviderId::Mangadex,
            provider_id.to_owned(),
            title,
            authors,
            year,
            overview,
            cover_url,
            Some("manga"),
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// MangaUpdates (search results + single series by-id)
// ---------------------------------------------------------------------------

fn mangaupdates_records(value: &Value) -> Vec<&Value> {
    if let Some(results) = value.get("results").and_then(Value::as_array) {
        return results
            .iter()
            .map(|item| item.get("record").unwrap_or(item))
            .collect();
    }
    if let Some(record) = value.get("record") {
        return vec![record];
    }
    if value.get("series_id").is_some() {
        return vec![value];
    }
    Vec::new()
}

fn mangaupdates_authors(record: &Value) -> Vec<String> {
    let Some(authors) = record.get("authors").and_then(Value::as_array) else {
        return Vec::new();
    };
    authors
        .iter()
        .filter_map(|author| match author {
            Value::String(name) => nonempty(Some(name)),
            Value::Object(_) => author
                .get("name")
                .or_else(|| author.get("author"))
                .and_then(Value::as_str)
                .and_then(|name| nonempty(Some(name))),
            _ => None,
        })
        .collect()
}

pub(super) fn parse_mangaupdates(value: &Value, limit: usize) -> Vec<IdentifyCandidate> {
    let mut out = Vec::new();
    for record in mangaupdates_records(value) {
        if out.len() >= limit {
            break;
        }
        let Some(provider_id) = record.get("series_id").and_then(value_as_string) else {
            continue;
        };
        let Some(title) = nonempty(record.get("title").and_then(Value::as_str)) else {
            continue;
        };
        let authors = mangaupdates_authors(record);
        let year = as_year(record.get("year"));
        let overview = nonempty(record.get("description").and_then(Value::as_str));
        let cover_url = record
            .pointer("/image/url/original")
            .and_then(Value::as_str)
            .or_else(|| record.pointer("/image/url/thumb").and_then(Value::as_str))
            .and_then(|url| nonempty(Some(url)))
            .or_else(|| {
                record
                    .get("image")
                    .and_then(Value::as_str)
                    .and_then(|url| nonempty(Some(url)))
            });
        let format_hint = record
            .get("type")
            .and_then(Value::as_str)
            .and_then(|kind| nonempty(Some(kind)));
        out.push(make_candidate(
            MetadataProviderId::Mangaupdates,
            provider_id,
            title,
            authors,
            year,
            overview,
            cover_url,
            format_hint.as_deref(),
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// RanobeDB (books search + series by-id + ISBN lookup)
// ---------------------------------------------------------------------------

fn ranobedb_items(value: &Value) -> Vec<&Value> {
    if let Some(books) = value.get("books").and_then(Value::as_array) {
        return books.iter().collect();
    }
    if let Some(series @ Value::Object(_)) = value.get("series") {
        return vec![series];
    }
    if let Some(book @ Value::Object(_)) = value.get("book") {
        return vec![book];
    }
    if value.get("id").is_some() {
        return vec![value];
    }
    Vec::new()
}

fn ranobedb_authors(item: &Value) -> Vec<String> {
    let direct = string_list(item.get("authors"));
    if !direct.is_empty() {
        return direct;
    }
    let Some(staff) = item.get("staff").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for member in staff {
        let role = member
            .get("role_type")
            .and_then(Value::as_str)
            .unwrap_or("author");
        if !matches!(role, "author" | "original_creator" | "writer") {
            continue;
        }
        let name = member
            .get("romaji")
            .and_then(Value::as_str)
            .and_then(|s| nonempty(Some(s)))
            .or_else(|| {
                member
                    .get("name")
                    .and_then(Value::as_str)
                    .and_then(|s| nonempty(Some(s)))
            });
        if let Some(name) = name
            && !out.iter().any(|existing| existing == &name)
        {
            out.push(name);
        }
    }
    out
}

fn ranobedb_image(value: &Value) -> Option<String> {
    if let Some(filename) = value
        .pointer("/image/filename")
        .and_then(Value::as_str)
        .and_then(|name| nonempty(Some(name)))
    {
        return Some(format!("{RANOBEDB_IMAGE_BASE}/{filename}"));
    }
    value
        .get("cover_url")
        .or_else(|| value.get("cover"))
        .or_else(|| value.get("image"))
        .and_then(Value::as_str)
        .and_then(|url| nonempty(Some(url)))
}

fn ranobedb_cover(item: &Value) -> Option<String> {
    if let Some(cover) = ranobedb_image(item) {
        return Some(cover);
    }
    item.get("books")
        .and_then(Value::as_array)
        .and_then(|books| books.iter().find_map(ranobedb_image))
}

pub(super) fn parse_ranobedb(value: &Value, limit: usize) -> Vec<IdentifyCandidate> {
    let mut out = Vec::new();
    for item in ranobedb_items(value) {
        if out.len() >= limit {
            break;
        }
        let Some(provider_id) = item
            .get("id")
            .or_else(|| item.get("book_id"))
            .and_then(value_as_string)
        else {
            continue;
        };
        let title = ["romaji", "title", "romanized_title"]
            .iter()
            .find_map(|key| nonempty(item.get(*key).and_then(Value::as_str)));
        let Some(title) = title else {
            continue;
        };
        let authors = ranobedb_authors(item);
        let year = as_year(item.get("year"))
            .or_else(|| as_year(item.get("release_year")))
            .or_else(|| as_year(item.get("c_release_date")))
            .or_else(|| as_year(item.get("start_date")));
        let overview = ["description", "summary", "book_description"]
            .iter()
            .find_map(|key| nonempty(item.get(*key).and_then(Value::as_str)));
        let cover_url = ranobedb_cover(item);
        out.push(make_candidate(
            MetadataProviderId::Ranobedb,
            provider_id,
            title,
            authors,
            year,
            overview,
            cover_url,
            Some("novel"),
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// Hardcover (GraphQL search + books_by_pk by-id + editions ISBN lookup)
// ---------------------------------------------------------------------------

fn hardcover_documents(value: &Value) -> Vec<&Value> {
    let mut out: Vec<&Value> = Vec::new();
    if let Some(hits) = value
        .pointer("/data/search/results/hits")
        .and_then(Value::as_array)
    {
        out.extend(hits.iter().map(|hit| hit.get("document").unwrap_or(hit)));
    }
    if let Some(book @ Value::Object(_)) = value.pointer("/data/books_by_pk") {
        out.push(book);
    }
    if let Some(book @ Value::Object(_)) = value.pointer("/data/editions/0/book") {
        out.push(book);
    }
    out
}

fn hardcover_authors(document: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(contributions) = document.get("contributions").and_then(Value::as_array) {
        for contribution in contributions {
            if let Some(name) = contribution
                .pointer("/author/name")
                .and_then(Value::as_str)
                .and_then(|s| nonempty(Some(s)))
                && !out.contains(&name)
            {
                out.push(name);
            }
        }
    }
    if out.is_empty()
        && let Some(contributors) = document
            .get("cached_contributors")
            .and_then(Value::as_array)
    {
        for contributor in contributors {
            let name = match contributor {
                Value::String(name) => nonempty(Some(name)),
                Value::Object(_) => contributor
                    .get("name")
                    .or_else(|| contributor.get("author"))
                    .and_then(Value::as_str)
                    .and_then(|s| nonempty(Some(s))),
                _ => None,
            };
            if let Some(name) = name
                && !out.contains(&name)
            {
                out.push(name);
            }
        }
    }
    out
}

pub(super) fn parse_hardcover(value: &Value, limit: usize) -> Vec<IdentifyCandidate> {
    let mut out = Vec::new();
    for document in hardcover_documents(value) {
        if out.len() >= limit {
            break;
        }
        let Some(provider_id) = document.get("id").and_then(value_as_string) else {
            continue;
        };
        let Some(title) = nonempty(document.get("title").and_then(Value::as_str)) else {
            continue;
        };
        let authors = hardcover_authors(document);
        let year = as_year(document.get("release_year"));
        let overview = nonempty(document.get("description").and_then(Value::as_str));
        let cover_url = document
            .pointer("/image/url")
            .and_then(Value::as_str)
            .and_then(|s| nonempty(Some(s)));
        out.push(make_candidate(
            MetadataProviderId::Hardcover,
            provider_id,
            title,
            authors,
            year,
            overview,
            cover_url,
            Some("book"),
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// Small tolerant JSON/text helpers
// ---------------------------------------------------------------------------

fn nonempty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn value_as_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn value_as_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => nonempty(Some(s)),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(s) => nonempty(Some(s)),
                Value::Object(_) => item
                    .get("name")
                    .and_then(Value::as_str)
                    .and_then(|s| nonempty(Some(s))),
                _ => None,
            })
            .collect(),
        Some(Value::String(s)) => nonempty(Some(s)).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// First textual representation from a string or an array of strings.
fn text_value(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(s)) => nonempty(Some(s)),
        Some(Value::Array(items)) => items
            .iter()
            .find_map(|item| item.as_str().and_then(|s| nonempty(Some(s)))),
        _ => None,
    }
}

/// Pick `en` (or the first available language) from a `{lang: text}` map.
fn language_map_text(value: Option<&Value>) -> Option<String> {
    let map = value?.as_object()?;
    if let Some(en) = map
        .get("en")
        .and_then(Value::as_str)
        .and_then(|s| nonempty(Some(s)))
    {
        return Some(en);
    }
    map.values()
        .filter_map(Value::as_str)
        .find_map(|s| nonempty(Some(s)))
}

fn truncate_chars(mut text: String, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text;
    }
    let end = text
        .char_indices()
        .nth(max_chars)
        .map_or(text.len(), |(idx, _)| idx);
    text.truncate(end);
    text.push('…');
    text
}

/// Remove HTML tags, decode common entities and collapse whitespace.
fn strip_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
#[path = "parsers_tests.rs"]
mod tests;
