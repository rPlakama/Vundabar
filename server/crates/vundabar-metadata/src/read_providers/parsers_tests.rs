//! Unit tests for the provider response parsers.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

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
        crate::strip_html_to_text("<p>Hello <b>world</b> &amp; friends</p>"),
        "Hello world & friends"
    );
    assert_eq!(truncate_chars("abcdef".to_owned(), 3), "abc…");
    assert_eq!(truncate_chars("abc".to_owned(), 3), "abc");
}
