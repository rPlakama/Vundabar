//! Tolerant response parsers for Read metadata providers.
//!
//! Each provider maps its JSON payload into [`IdentifyCandidate`] records and
//! never fails the whole search on an unexpected shape: unparseable items are
//! skipped. Fields are normalized here (HTML stripped from overviews, cover
//! URLs returned as candidates only, provider ids as strings).

use serde_json::Value;
use vundabar_types::{IdentifyCandidate, MetadataProviderId};

const MAX_OVERVIEW_CHARS: usize = 4000;

// ---------------------------------------------------------------------------
// Response parsers (tolerant of minor shape variations; unit-tested)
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
        let year = doc
            .get("first_publish_year")
            .and_then(value_as_i64)
            .and_then(|y| i32::try_from(y).ok());
        let overview = text_value(doc.get("first_sentence"))
            .or_else(|| text_value(doc.get("subtitle")))
            .map(|s| truncate_chars(strip_html(&s), MAX_OVERVIEW_CHARS));
        let cover_url = doc
            .get("cover_i")
            .and_then(value_as_i64)
            .map(|id| format!("https://covers.openlibrary.org/b/id/{id}-M.jpg"));
        out.push(IdentifyCandidate {
            provider: MetadataProviderId::Openlibrary,
            provider_id,
            title,
            authors,
            year,
            overview,
            cover_url,
            score: 0.0,
        });
    }
    out
}

pub(super) fn parse_anilist(value: &Value, limit: usize) -> Vec<IdentifyCandidate> {
    let Some(media) = value.pointer("/data/Page/media").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in media {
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
            .or_else(|| {
                item.get("authors").and_then(Value::as_array).map(|nodes| {
                    nodes
                        .iter()
                        .filter_map(|node| {
                            node.pointer("/name/full")
                                .and_then(Value::as_str)
                                .and_then(|s| nonempty(Some(s)))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .unwrap_or_default();
        let year = item
            .pointer("/startDate/year")
            .and_then(value_as_i64)
            .and_then(|y| i32::try_from(y).ok());
        let overview = item
            .get("description")
            .and_then(Value::as_str)
            .and_then(|s| nonempty(Some(s)))
            .map(|s| truncate_chars(strip_html(&s), MAX_OVERVIEW_CHARS));
        let cover_url = item.get("coverImage").and_then(|cover| {
            ["large", "medium"]
                .iter()
                .find_map(|key| nonempty(cover.get(*key).and_then(Value::as_str)))
        });
        out.push(IdentifyCandidate {
            provider: MetadataProviderId::Anilist,
            provider_id,
            title,
            authors,
            year,
            overview,
            cover_url,
            score: 0.0,
        });
    }
    out
}

pub(super) fn parse_mangadex(value: &Value, limit: usize) -> Vec<IdentifyCandidate> {
    let Some(data) = value.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in data {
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
        let year = attrs
            .get("year")
            .and_then(value_as_i64)
            .and_then(|y| i32::try_from(y).ok());
        let overview = language_map_text(attrs.get("description"))
            .map(|s| truncate_chars(strip_html(&s), MAX_OVERVIEW_CHARS));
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
        out.push(IdentifyCandidate {
            provider: MetadataProviderId::Mangadex,
            provider_id: provider_id.to_owned(),
            title,
            authors,
            year,
            overview,
            cover_url,
            score: 0.0,
        });
    }
    out
}

pub(super) fn parse_mangaupdates(value: &Value, limit: usize) -> Vec<IdentifyCandidate> {
    let Some(results) = value.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in results {
        if out.len() >= limit {
            break;
        }
        let record = item.get("record").unwrap_or(item);
        let Some(provider_id) = record.get("series_id").and_then(value_as_string) else {
            continue;
        };
        let Some(title) = nonempty(record.get("title").and_then(Value::as_str)) else {
            continue;
        };
        let authors = record
            .get("authors")
            .and_then(Value::as_array)
            .map(|authors| {
                authors
                    .iter()
                    .filter_map(|author| {
                        author
                            .get("name")
                            .and_then(Value::as_str)
                            .or_else(|| author.as_str())
                            .and_then(|s| nonempty(Some(s)))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let year = record
            .get("year")
            .and_then(value_as_i64)
            .and_then(|y| i32::try_from(y).ok());
        let overview = nonempty(record.get("description").and_then(Value::as_str))
            .map(|s| truncate_chars(strip_html(&s), MAX_OVERVIEW_CHARS));
        let cover_url = record
            .pointer("/image/url")
            .and_then(|url| language_map_text(Some(url)))
            .or_else(|| nonempty(record.get("image").and_then(Value::as_str)));
        out.push(IdentifyCandidate {
            provider: MetadataProviderId::Mangaupdates,
            provider_id,
            title,
            authors,
            year,
            overview,
            cover_url,
            score: 0.0,
        });
    }
    out
}

pub(super) fn parse_ranobedb(value: &Value, limit: usize) -> Vec<IdentifyCandidate> {
    let items = value
        .get("books")
        .or_else(|| value.get("data"))
        .or_else(|| value.get("results"))
        .and_then(Value::as_array);
    let Some(items) = items else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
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
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .or_else(|| item.get("romanized_title").and_then(Value::as_str))
            .and_then(|s| nonempty(Some(s)));
        let Some(title) = title else {
            continue;
        };
        let authors = string_list(item.get("authors"));
        let year = item
            .get("year")
            .or_else(|| item.get("release_year"))
            .and_then(value_as_i64)
            .and_then(|y| i32::try_from(y).ok());
        let overview = item
            .get("description")
            .or_else(|| item.get("summary"))
            .and_then(Value::as_str)
            .and_then(|s| nonempty(Some(s)))
            .map(|s| truncate_chars(strip_html(&s), MAX_OVERVIEW_CHARS));
        let cover_url = item
            .get("cover_url")
            .or_else(|| item.get("cover"))
            .or_else(|| item.get("image"))
            .and_then(value_as_string)
            .and_then(|s| nonempty(Some(&s)));
        out.push(IdentifyCandidate {
            provider: MetadataProviderId::Ranobedb,
            provider_id,
            title,
            authors,
            year,
            overview,
            cover_url,
            score: 0.0,
        });
    }
    out
}

pub(super) fn parse_hardcover(value: &Value, limit: usize) -> Vec<IdentifyCandidate> {
    let hits = value
        .pointer("/data/search/results/hits")
        .and_then(Value::as_array)
        .or_else(|| value.pointer("/data/search/hits").and_then(Value::as_array));
    let Some(hits) = hits else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for hit in hits {
        if out.len() >= limit {
            break;
        }
        let document = hit.get("document").unwrap_or(hit);
        let Some(provider_id) = document.get("id").and_then(value_as_string) else {
            continue;
        };
        let Some(title) = nonempty(document.get("title").and_then(Value::as_str)) else {
            continue;
        };
        let authors = document
            .get("contributions")
            .and_then(Value::as_array)
            .map(|contributions| {
                contributions
                    .iter()
                    .filter_map(|contribution| {
                        contribution
                            .pointer("/author/name")
                            .and_then(Value::as_str)
                            .and_then(|s| nonempty(Some(s)))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let year = document
            .get("release_year")
            .and_then(value_as_i64)
            .and_then(|y| i32::try_from(y).ok());
        let overview = nonempty(document.get("description").and_then(Value::as_str))
            .map(|s| truncate_chars(strip_html(&s), MAX_OVERVIEW_CHARS));
        let cover_url = document
            .pointer("/image/url")
            .and_then(Value::as_str)
            .and_then(|s| nonempty(Some(s)));
        out.push(IdentifyCandidate {
            provider: MetadataProviderId::Hardcover,
            provider_id,
            title,
            authors,
            year,
            overview,
            cover_url,
            score: 0.0,
        });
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
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn openlibrary_shape_parses() {
        let value = json!({
            "docs": [
                {
                    "key": "/works/OL45804W",
                    "title": "Dune",
                    "author_name": ["Frank Herbert"],
                    "first_publish_year": 1965,
                    "cover_i": 12345,
                    "first_sentence": ["A beginning is the time for taking the most delicate care."]
                },
                { "key": "/works/OL1W", "title": "" }
            ]
        });
        let parsed = parse_openlibrary(&value, 10);
        assert_eq!(parsed.len(), 1);
        let c = &parsed[0];
        assert_eq!(c.provider, MetadataProviderId::Openlibrary);
        assert_eq!(c.provider_id, "OL45804W");
        assert_eq!(c.title, "Dune");
        assert_eq!(c.authors, vec!["Frank Herbert"]);
        assert_eq!(c.year, Some(1965));
        assert_eq!(
            c.cover_url.as_deref(),
            Some("https://covers.openlibrary.org/b/id/12345-M.jpg")
        );
        assert!(
            c.overview
                .as_deref()
                .unwrap_or("")
                .starts_with("A beginning")
        );
        assert_eq!(parse_openlibrary(&json!({}), 10).len(), 0);
    }

    #[test]
    fn anilist_shape_parses() {
        let value = json!({
            "data": { "Page": { "media": [
                {
                    "id": 30002,
                    "title": { "romaji": "Berserk", "english": "Berserk", "native": "ベルセルク" },
                    "description": "<p>A <b>dark</b> fantasy &amp; more</p>",
                    "startDate": { "year": 1989 },
                    "coverImage": { "large": "https://img.example/berserk.jpg", "medium": "https://img.example/b.jpg" },
                    "staff": { "nodes": [ { "name": { "full": "Kentaro Miura" } } ] }
                },
                { "id": 1, "title": { "romaji": "" } }
            ] } }
        });
        let parsed = parse_anilist(&value, 10);
        assert_eq!(parsed.len(), 1);
        let c = &parsed[0];
        assert_eq!(c.provider, MetadataProviderId::Anilist);
        assert_eq!(c.provider_id, "30002");
        assert_eq!(c.title, "Berserk");
        assert_eq!(c.year, Some(1989));
        assert_eq!(c.authors, vec!["Kentaro Miura"]);
        assert_eq!(c.overview.as_deref(), Some("A dark fantasy & more"));
        assert_eq!(
            c.cover_url.as_deref(),
            Some("https://img.example/berserk.jpg")
        );
        assert_eq!(parse_anilist(&json!({ "data": {} }), 10).len(), 0);
    }

    #[test]
    fn mangadex_shape_parses() {
        let value = json!({
            "data": [{
                "id": "manga-uuid",
                "attributes": {
                    "title": { "en": "Vinland Saga" },
                    "description": { "en": "Vikings." },
                    "year": 2005
                },
                "relationships": [
                    { "type": "author", "attributes": { "name": "Makoto Yukimura" } },
                    { "type": "cover_art", "attributes": { "fileName": "cover.jpg" } }
                ]
            }]
        });
        let parsed = parse_mangadex(&value, 10);
        assert_eq!(parsed.len(), 1);
        let c = &parsed[0];
        assert_eq!(c.provider, MetadataProviderId::Mangadex);
        assert_eq!(c.provider_id, "manga-uuid");
        assert_eq!(c.title, "Vinland Saga");
        assert_eq!(c.authors, vec!["Makoto Yukimura"]);
        assert_eq!(c.year, Some(2005));
        assert_eq!(
            c.cover_url.as_deref(),
            Some("https://uploads.mangadex.org/covers/manga-uuid/cover.jpg")
        );
    }

    #[test]
    fn other_provider_shapes_parse() {
        let updates = json!({ "results": [ { "record": {
            "series_id": 42, "title": "Vagabond", "year": 1998, "description": "Samurai.",
            "image": { "url": { "original": "https://img.example/v.jpg" } },
            "authors": [ { "name": "Takehiko Inoue" } ]
        } } ] });
        let parsed = parse_mangaupdates(&updates, 10);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].provider_id, "42");
        assert_eq!(parsed[0].title, "Vagabond");
        assert_eq!(
            parsed[0].cover_url.as_deref(),
            Some("https://img.example/v.jpg")
        );

        let ranobe = json!({ "books": [ {
            "id": 7, "title": "Spice and Wolf", "year": 2006,
            "description": "Merchant and wolf.", "cover_url": "https://img.example/s.jpg",
            "authors": [ { "name": "Isuna Hasekura" } ]
        } ] });
        let parsed = parse_ranobedb(&ranobe, 10);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].provider, MetadataProviderId::Ranobedb);
        assert_eq!(parsed[0].authors, vec!["Isuna Hasekura"]);

        let hardcover = json!({ "data": { "search": { "results": { "hits": [ {
            "document": {
                "id": "123", "title": "The Hobbit", "description": "There and back again.",
                "release_year": 1937, "image": { "url": "https://img.example/h.jpg" },
                "contributions": [ { "author": { "name": "J. R. R. Tolkien" } } ]
            }
        } ] } } } });
        let parsed = parse_hardcover(&hardcover, 10);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].provider, MetadataProviderId::Hardcover);
        assert_eq!(parsed[0].provider_id, "123");
        assert_eq!(parsed[0].authors, vec!["J. R. R. Tolkien"]);
    }

    #[test]
    fn strip_html_and_truncate() {
        assert_eq!(
            strip_html("<p>Hello <b>world</b> &amp; friends</p>"),
            "Hello world & friends"
        );
        assert_eq!(truncate_chars("abcdef".to_owned(), 3), "abc…");
        assert_eq!(truncate_chars("abc".to_owned(), 3), "abc");
    }
}
