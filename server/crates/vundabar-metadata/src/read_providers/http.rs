//! Provider HTTP request implementations and base-URL normalisation.
//!
//! Each provider function builds the real endpoint request through the shared
//! [`SafeHttpClient`] and hands the JSON payload to the tolerant parsers in
//! [`super::parsers`]. Direct lookups (`by_id`) and ISBN lookups live beside
//! the text searches; HTTP 404 on a by-id lookup means "no result", while
//! other non-2xx statuses surface as [`super::ProviderError::Status`].

use serde_json::{Value, json};
use vundabar_types::{IdentifyCandidate, MetadataProviderId, ReadWorkKind};

use super::parsers::{
    parse_anilist, parse_hardcover, parse_mangadex, parse_mangaupdates, parse_openlibrary,
    parse_openlibrary_work, parse_ranobedb,
};
use super::{ProviderConfig, ProviderError, ProviderSearchRequest};
use crate::http_safe::SafeHttpClient;

#[cfg(test)]
pub(super) fn join_url(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

/// RanobeDB API root normalisation: the public site is `https://ranobedb.org`
/// while the JSON API lives under `/api/v0`; operator settings may hold either
/// form.
pub(super) fn ranobedb_base(base: &str) -> String {
    let trimmed = base.trim().trim_end_matches('/');
    if trimmed.ends_with("/api/v0") {
        trimmed.to_owned()
    } else if trimmed.ends_with("/api") {
        format!("{trimmed}/v0")
    } else {
        format!("{trimmed}/api/v0")
    }
}

/// MangaUpdates API root normalisation (`https://api.mangaupdates.com` or
/// `…/v1`).
pub(super) fn mangaupdates_base(base: &str) -> String {
    let trimmed = base.trim().trim_end_matches('/');
    if trimmed.ends_with("/v1") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}/v1")
    }
}

pub(super) async fn search_text(
    client: &SafeHttpClient,
    cfg: &ProviderConfig,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    match cfg.id {
        MetadataProviderId::Openlibrary => openlibrary_search(client, base, req, limit).await,
        MetadataProviderId::Anilist => anilist_search(client, base, req, limit).await,
        MetadataProviderId::Mangadex => mangadex_search(client, base, req, limit).await,
        MetadataProviderId::Mangaupdates => mangaupdates_search(client, base, req, limit).await,
        MetadataProviderId::Ranobedb => ranobedb_search(client, base, req, limit).await,
        MetadataProviderId::Hardcover => hardcover_search(client, cfg, base, req, limit).await,
        MetadataProviderId::Tmdb
        | MetadataProviderId::Imdb
        | MetadataProviderId::Tvmaze
        | MetadataProviderId::Omdb
        | MetadataProviderId::Jikan
        | MetadataProviderId::Musicbrainz
        | MetadataProviderId::Coverartarchive
        | MetadataProviderId::Lrclib
        | MetadataProviderId::Itunes
        | MetadataProviderId::Theaudiodb
        | MetadataProviderId::Discogs
        | MetadataProviderId::Lastfm => Err(ProviderError::Config {
            provider: cfg.id.as_str(),
        }),
    }
}

pub(super) async fn by_id(
    client: &SafeHttpClient,
    cfg: &ProviderConfig,
    base: &str,
    id: &str,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    match cfg.id {
        MetadataProviderId::Openlibrary => openlibrary_by_id(client, base, id, limit).await,
        MetadataProviderId::Anilist => anilist_by_id(client, base, id, limit).await,
        MetadataProviderId::Mangadex => mangadex_by_id(client, base, id, limit).await,
        MetadataProviderId::Mangaupdates => mangaupdates_by_id(client, base, id, limit).await,
        MetadataProviderId::Ranobedb => ranobedb_by_id(client, base, id, limit).await,
        MetadataProviderId::Hardcover => hardcover_by_id(client, cfg, base, id, limit).await,
        MetadataProviderId::Tmdb
        | MetadataProviderId::Imdb
        | MetadataProviderId::Tvmaze
        | MetadataProviderId::Omdb
        | MetadataProviderId::Jikan
        | MetadataProviderId::Musicbrainz
        | MetadataProviderId::Coverartarchive
        | MetadataProviderId::Lrclib
        | MetadataProviderId::Itunes
        | MetadataProviderId::Theaudiodb
        | MetadataProviderId::Discogs
        | MetadataProviderId::Lastfm => Err(ProviderError::Config {
            provider: cfg.id.as_str(),
        }),
    }
}

pub(super) async fn by_isbn(
    client: &SafeHttpClient,
    cfg: &ProviderConfig,
    base: &str,
    isbn: &str,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    match cfg.id {
        MetadataProviderId::Openlibrary => {
            let url = format!(
                "{}/search.json?q=isbn%3A{}&limit={limit}",
                base.trim_end_matches('/'),
                encode_query(isbn)
            );
            let value = get_json(client, "openlibrary", &url).await?;
            Ok(parse_openlibrary(&value, limit))
        }
        MetadataProviderId::Ranobedb => {
            let root = ranobedb_base(base);
            let url = format!("{root}/books?q={}&limit={limit}&page=1", encode_query(isbn));
            let value = get_json(client, "ranobedb", &url).await?;
            Ok(parse_ranobedb(&value, limit))
        }
        MetadataProviderId::Hardcover => hardcover_by_isbn(client, cfg, base, isbn, limit).await,
        // AniList / MangaDex / MangaUpdates have no ISBN lookup.
        _ => Ok(Vec::new()),
    }
}

// ---------------------------------------------------------------------------
// HTTP helpers
// ---------------------------------------------------------------------------

pub(super) async fn get_json(
    client: &SafeHttpClient,
    provider: &'static str,
    url: &str,
) -> Result<Value, ProviderError> {
    let response = client
        .get(url, &[("accept", "application/json")])
        .await
        .map_err(|source| ProviderError::Http { provider, source })?;
    if !response.is_success() {
        return Err(ProviderError::Status {
            provider,
            status: response.status,
        });
    }
    response
        .json::<Value>()
        .map_err(|_| ProviderError::Parse { provider })
}

pub(super) async fn post_json(
    client: &SafeHttpClient,
    provider: &'static str,
    url: &str,
    body: &Value,
) -> Result<Value, ProviderError> {
    post_json_with_token(client, provider, url, body, None).await
}

pub(super) async fn post_json_with_token(
    client: &SafeHttpClient,
    provider: &'static str,
    url: &str,
    body: &Value,
    token: Option<&str>,
) -> Result<Value, ProviderError> {
    let auth_value = token.map(|token| {
        if token.to_ascii_lowercase().starts_with("bearer ") {
            token.to_owned()
        } else {
            format!("Bearer {token}")
        }
    });
    let mut headers: Vec<(&str, &str)> = vec![("accept", "application/json")];
    if let Some(value) = auth_value.as_deref() {
        headers.push(("authorization", value));
    }
    let response = client
        .post_json(url, &headers, body)
        .await
        .map_err(|source| ProviderError::Http { provider, source })?;
    if !response.is_success() {
        return Err(ProviderError::Status {
            provider,
            status: response.status,
        });
    }
    response
        .json::<Value>()
        .map_err(|_| ProviderError::Parse { provider })
}

/// `GET` a URL and treat HTTP 404 as "no result" (by-id lookups).
pub(super) async fn get_json_optional(
    client: &SafeHttpClient,
    provider: &'static str,
    url: &str,
) -> Result<Option<Value>, ProviderError> {
    let response = client
        .get(url, &[("accept", "application/json")])
        .await
        .map_err(|source| ProviderError::Http { provider, source })?;
    if response.status == 404 {
        return Ok(None);
    }
    if !response.is_success() {
        return Err(ProviderError::Status {
            provider,
            status: response.status,
        });
    }
    response
        .json::<Value>()
        .map(Some)
        .map_err(|_| ProviderError::Parse { provider })
}

// ---------------------------------------------------------------------------
// OpenLibrary
// ---------------------------------------------------------------------------

async fn openlibrary_search(
    client: &SafeHttpClient,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let url = format!(
        "{}/search.json?q={}&limit={limit}",
        base.trim_end_matches('/'),
        encode_query(&req.query)
    );
    let value = get_json(client, "openlibrary", &url).await?;
    Ok(parse_openlibrary(&value, limit))
}

async fn openlibrary_by_id(
    client: &SafeHttpClient,
    base: &str,
    id: &str,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let key = id
        .trim()
        .trim_start_matches('/')
        .trim_start_matches("works/")
        .trim_start_matches("books/");
    if key.is_empty() || key.len() > 64 || !key.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(Vec::new());
    }
    // An edition OLID (`OL…M`) resolves through the works endpoint too when a
    // `/books/` URL was pasted; try works first, then books.
    let mut work = get_json_optional(
        client,
        "openlibrary",
        &format!("{}/works/{key}.json", base.trim_end_matches('/')),
    )
    .await?;
    if work.is_none() {
        work = get_json_optional(
            client,
            "openlibrary",
            &format!("{}/books/{key}.json", base.trim_end_matches('/')),
        )
        .await?;
    }
    let Some(work) = work else {
        return Ok(Vec::new());
    };
    let mut authors = Vec::new();
    if let Some(entries) = work.get("authors").and_then(Value::as_array) {
        for entry in entries.iter().take(3) {
            let key = entry
                .get("author")
                .and_then(|author| author.get("key"))
                .or_else(|| entry.get("key"))
                .and_then(Value::as_str);
            if let Some(key) = key
                && key.starts_with("/authors/")
                && let Some(author) = get_json_optional(
                    client,
                    "openlibrary",
                    &format!("{}{key}.json", base.trim_end_matches('/')),
                )
                .await?
                && let Some(name) = author.get("name").and_then(Value::as_str)
                && !name.trim().is_empty()
            {
                authors.push(name.trim().to_owned());
            }
        }
    }
    if authors.is_empty() {
        // Edition payloads may carry `authors: [{name}]` directly.
        if let Some(entries) = work.get("authors").and_then(Value::as_array) {
            for entry in entries {
                if let Some(name) = entry.get("name").and_then(Value::as_str)
                    && !name.trim().is_empty()
                {
                    authors.push(name.trim().to_owned());
                }
            }
        }
    }
    Ok(parse_openlibrary_work(&work, authors)
        .into_iter()
        .take(limit)
        .collect())
}

// ---------------------------------------------------------------------------
// AniList (GraphQL)
// ---------------------------------------------------------------------------

const ANILIST_SEARCH_QUERY: &str = "query ($search: String, $formats: [MediaFormat], $page: Int, $perPage: Int) { Page(page: $page, perPage: $perPage) { media(search: $search, type: MANGA, format_in: $formats, sort: SEARCH_MATCH) { id format title { romaji english native } description(asHtml: false) startDate { year } coverImage { large medium } staff(perPage: 2) { nodes { name { full } } } } } }";

const ANILIST_BY_ID_QUERY: &str = "query ($id: Int) { Media(id: $id, type: MANGA) { id format title { romaji english native } description(asHtml: false) startDate { year } coverImage { large medium } staff(perPage: 2) { nodes { name { full } } } } }";

fn anilist_formats(kind: Option<ReadWorkKind>) -> &'static [&'static str] {
    match kind {
        Some(ReadWorkKind::Novel) => &["NOVEL"],
        Some(ReadWorkKind::Manga | ReadWorkKind::Comic) => &["MANGA", "ONE_SHOT"],
        Some(ReadWorkKind::Book) | None => &["MANGA", "ONE_SHOT", "NOVEL"],
        Some(ReadWorkKind::Ao3) => &["MANGA", "ONE_SHOT", "NOVEL"],
    }
}

async fn anilist_search(
    client: &SafeHttpClient,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let url = format!("{}/", base.trim_end_matches('/'));
    let query_for = |formats: &[&str]| {
        json!({
            "query": ANILIST_SEARCH_QUERY,
            "variables": {
                "search": req.query,
                "formats": formats,
                "page": 1,
                "perPage": limit,
            }
        })
    };
    let formats = anilist_formats(req.kind);
    let value = post_json(client, "anilist", &url, &query_for(formats)).await?;
    let mut candidates = parse_anilist(&value, limit);
    // Novel/Book libraries can hold webtoon/light-novel entries that AniList
    // catalogues as MANGA/ONE_SHOT (e.g. image-only web novels like GED). When
    // the NOVEL query finds nothing, retry once with manga formats; candidates
    // carry the real `format_hint="manga"` plus `media_fallback=true` so the
    // kind-mismatch penalty is waived only for this provider-owned fallback.
    if candidates.is_empty() && req.kind == Some(ReadWorkKind::Novel) && formats == ["NOVEL"] {
        let fallback =
            post_json(client, "anilist", &url, &query_for(&["MANGA", "ONE_SHOT"])).await?;
        candidates = parse_anilist(&fallback, limit);
        for candidate in &mut candidates {
            candidate.media_fallback = true;
        }
    }
    Ok(candidates)
}

async fn anilist_by_id(
    client: &SafeHttpClient,
    base: &str,
    id: &str,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let Ok(numeric_id) = id.trim().parse::<i64>() else {
        return Ok(Vec::new());
    };
    let url = format!("{}/", base.trim_end_matches('/'));
    let body = json!({
        "query": ANILIST_BY_ID_QUERY,
        "variables": { "id": numeric_id }
    });
    let value = post_json(client, "anilist", &url, &body).await?;
    Ok(parse_anilist(&value, limit))
}

// ---------------------------------------------------------------------------
// MangaDex
// ---------------------------------------------------------------------------

const MANGADEX_INCLUDES: &str = "includes%5B%5D=author&includes%5B%5D=cover_art";

async fn mangadex_search(
    client: &SafeHttpClient,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let url = format!(
        "{}/manga?title={}&limit={limit}&{MANGADEX_INCLUDES}",
        base.trim_end_matches('/'),
        encode_query(&req.query)
    );
    let value = get_json(client, "mangadex", &url).await?;
    Ok(parse_mangadex(&value, limit))
}

async fn mangadex_by_id(
    client: &SafeHttpClient,
    base: &str,
    id: &str,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let id = id.trim();
    if id.is_empty() || id.len() > 80 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Ok(Vec::new());
    }
    let url = format!(
        "{}/manga/{id}?{MANGADEX_INCLUDES}",
        base.trim_end_matches('/')
    );
    let Some(value) = get_json_optional(client, "mangadex", &url).await? else {
        return Ok(Vec::new());
    };
    Ok(parse_mangadex(&value, limit))
}

// ---------------------------------------------------------------------------
// MangaUpdates
// ---------------------------------------------------------------------------

async fn mangaupdates_search(
    client: &SafeHttpClient,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let root = mangaupdates_base(base);
    let url = format!("{root}/series/search");
    let mut body = json!({
        "search": req.query,
        "stype": "title",
        "page": 1,
        "perpage": limit,
    });
    if matches!(req.kind, Some(ReadWorkKind::Novel)) {
        body["type"] = json!(["Novel"]);
    }
    let value = post_json(client, "mangaupdates", &url, &body).await?;
    Ok(parse_mangaupdates(&value, limit))
}

async fn mangaupdates_by_id(
    client: &SafeHttpClient,
    base: &str,
    id: &str,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let id = id.trim();
    if id.is_empty() || id.len() > 40 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Ok(Vec::new());
    }
    let root = mangaupdates_base(base);
    let url = format!("{root}/series/{id}");
    let Some(value) = get_json_optional(client, "mangaupdates", &url).await? else {
        return Ok(Vec::new());
    };
    Ok(parse_mangaupdates(&value, limit))
}

// ---------------------------------------------------------------------------
// RanobeDB
// ---------------------------------------------------------------------------

async fn ranobedb_search(
    client: &SafeHttpClient,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let root = ranobedb_base(base);
    let url = format!(
        "{root}/books?q={}&limit={limit}&page=1",
        encode_query(&req.query)
    );
    let value = get_json(client, "ranobedb", &url).await?;
    Ok(parse_ranobedb(&value, limit))
}

async fn ranobedb_by_id(
    client: &SafeHttpClient,
    base: &str,
    id: &str,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let id = id.trim();
    if id.is_empty() || id.len() > 40 || !id.chars().all(|c| c.is_ascii_digit()) {
        return Ok(Vec::new());
    }
    let root = ranobedb_base(base);
    let url = format!("{root}/series/{id}");
    let Some(value) = get_json_optional(client, "ranobedb", &url).await? else {
        return Ok(Vec::new());
    };
    Ok(parse_ranobedb(&value, limit))
}

// ---------------------------------------------------------------------------
// Hardcover (GraphQL, personal API token required)
// ---------------------------------------------------------------------------

const HARDCOVER_SEARCH_QUERY: &str = "query ($q: String!, $limit: Int!) { search(query: $q, query_type: \"Book\", per_page: $limit, page: 1) { results { hits { document { id title description release_year image { url } contributions { author { name } } } } } } }";

const HARDCOVER_BY_ID_QUERY: &str = "query ($id: Int!) { books_by_pk(id: $id) { id title description release_year image { url } contributions { author { name } } } }";

const HARDCOVER_BY_ISBN_QUERY: &str = "query ($isbn: String!) { editions(where: { _or: [{ isbn_13: { _eq: $isbn } }, { isbn_10: { _eq: $isbn } }] }, limit: 1) { book { id title description release_year image { url } contributions { author { name } } } } }";

pub(super) fn hardcover_token(cfg: &ProviderConfig) -> Result<&str, ProviderError> {
    cfg.api_key
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .ok_or(ProviderError::Config {
            provider: "hardcover",
        })
}

pub(super) fn hardcover_url(base: &str) -> String {
    let trimmed = base.trim().trim_end_matches('/');
    if trimmed.ends_with("/v1/graphql") {
        trimmed.to_owned()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/graphql")
    } else {
        format!("{trimmed}/v1/graphql")
    }
}

async fn hardcover_search(
    client: &SafeHttpClient,
    cfg: &ProviderConfig,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let token = hardcover_token(cfg)?;
    let body = json!({
        "query": HARDCOVER_SEARCH_QUERY,
        "variables": { "q": req.query, "limit": limit }
    });
    let value = post_json_with_token(
        client,
        "hardcover",
        &hardcover_url(base),
        &body,
        Some(token),
    )
    .await?;
    Ok(parse_hardcover(&value, limit))
}

async fn hardcover_by_id(
    client: &SafeHttpClient,
    cfg: &ProviderConfig,
    base: &str,
    id: &str,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let token = hardcover_token(cfg)?;
    let Ok(numeric_id) = id.trim().parse::<i64>() else {
        return Ok(Vec::new());
    };
    let body = json!({
        "query": HARDCOVER_BY_ID_QUERY,
        "variables": { "id": numeric_id }
    });
    let value = post_json_with_token(
        client,
        "hardcover",
        &hardcover_url(base),
        &body,
        Some(token),
    )
    .await?;
    Ok(parse_hardcover(&value, limit))
}

async fn hardcover_by_isbn(
    client: &SafeHttpClient,
    cfg: &ProviderConfig,
    base: &str,
    isbn: &str,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let token = hardcover_token(cfg)?;
    let body = json!({
        "query": HARDCOVER_BY_ISBN_QUERY,
        "variables": { "isbn": isbn }
    });
    let value = post_json_with_token(
        client,
        "hardcover",
        &hardcover_url(base),
        &body,
        Some(token),
    )
    .await?;
    Ok(parse_hardcover(&value, limit))
}

pub(super) use crate::encode_query;
