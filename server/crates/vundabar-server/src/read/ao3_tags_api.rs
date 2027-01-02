//! AO3 live tag search, cache-first tag autocomplete, known-tags browser, and
//! clickable-tag works browsing (`/api/v1/read/ao3/{autocomplete,known-tags,tags/...}`).
//!
//! Caching strategy:
//! * `GET /autocomplete`: queries `media.db:ao3_known_tags` first (zero
//!   upstream requests when local matches exist and `live != true`). When
//!   `live=true` or local has no hits, checks `ao3_tag_query_cache` (30 min TTL)
//!   before calling AO3 `/autocomplete/{kind}.json`, harvests every returned tag
//!   into `ao3_known_tags`, and stores the query result.
//! * `GET /known-tags`: pure local read from `ao3_known_tags` (zero upstream).
//! * `GET /tags/search`: local-first unless `live=true` or empty; upstream
//!   `/tags/search` (with `/autocomplete` fallback) harvests canonical tags and
//!   work counts into `ao3_known_tags`.
//! * `GET /tags/{tag}/works`: checks `ao3_tag_query_cache` (10 min TTL,
//!   bypassed with `refresh=true`), fetches `/tags/{encoded}/works`, harvests
//!   all tags/fandoms from the returned works, and falls back to locally cached
//!   AO3 works if AO3 is unreachable.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use vundabar_ao3::{Ao3Query, SecretString, normalize_tag_kind};
use vundabar_types::{
    Ao3AutocompleteQuery, Ao3AutocompleteResponse, Ao3KnownTagsQuery, Ao3KnownTagsResponse,
    Ao3SearchQuery, Ao3TagEntry, Ao3TagSearchQuery, Ao3TagSearchResponse, Ao3TagWorksQuery,
    Ao3TagWorksResponse, Ao3WorkCard, ApiKeyScope,
};

use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiQuery;
use crate::read::ao3_api::{build_client, disabled_error, load_cookie_header};
use crate::read::ao3_store::{cached_search, local_work_ids_for_external};
use crate::read::ao3_tag_cache::{
    AUTOCOMPLETE_CACHE_TTL_MS, TAG_WORKS_CACHE_TTL_MS, get_cached_query, harvest_work_cards,
    local_autocomplete, put_cached_query, query_known_tags, upsert_known_tags,
};
use crate::settings::load_settings;
use crate::state::AppState;

/// Routes for AO3 tags, autocomplete and per-tag works browsing.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/read/ao3/autocomplete", get(autocomplete))
        .route("/api/v1/read/ao3/known-tags", get(known_tags))
        .route("/api/v1/read/ao3/tags/search", get(search_tags))
        .route("/api/v1/read/ao3/tags/works", get(tag_works_query))
        .route("/api/v1/read/ao3/tags/{tag}/works", get(tag_works))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedTagWorks {
    canonical_tag: Option<String>,
    total: Option<i64>,
    results: Vec<Ao3WorkCard>,
}

/// `GET /api/v1/read/ao3/autocomplete?kind=...&term=...&live=0|1`
async fn autocomplete(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<Ao3AutocompleteQuery>,
) -> AppResult<Json<Ao3AutocompleteResponse>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let kind_raw = query.kind.as_deref().unwrap_or("tag");
    let Some(kind) = normalize_tag_kind(kind_raw) else {
        return Err(AppError::validation(format!(
            "unsupported autocomplete kind: {kind_raw}"
        )));
    };
    let term = query.term.trim().to_owned();
    let limit = query.limit.unwrap_or(15).clamp(1, 50);
    if term.is_empty() {
        return Ok(Json(Ao3AutocompleteResponse {
            term,
            kind: kind.to_owned(),
            source: "cache".to_owned(),
            hits: Vec::new(),
            warning: None,
        }));
    }

    let force_live = query.live.unwrap_or(false);
    if !force_live {
        let local_hits = local_autocomplete(&state.db, kind, &term, limit).await?;
        if !local_hits.is_empty() {
            return Ok(Json(Ao3AutocompleteResponse {
                term,
                kind: kind.to_owned(),
                source: "cache".to_owned(),
                hits: local_hits,
                warning: None,
            }));
        }
    }

    let cache_key = format!("ac:{kind}:{}", term.to_lowercase());
    if !force_live
        && let Some(mut cached_hits) =
            get_cached_query::<Vec<Ao3TagEntry>>(&state.db, &cache_key).await?
    {
        cached_hits.truncate(limit as usize);
        return Ok(Json(Ao3AutocompleteResponse {
            term,
            kind: kind.to_owned(),
            source: "cache".to_owned(),
            hits: cached_hits,
            warning: None,
        }));
    }

    let settings = load_settings(&state.db, &state.config).await?;
    if !settings.ao3.enabled {
        let fallback = local_autocomplete(&state.db, kind, &term, limit).await?;
        return Ok(Json(Ao3AutocompleteResponse {
            term,
            kind: kind.to_owned(),
            source: "cache".to_owned(),
            hits: fallback,
            warning: Some("AO3 integration is disabled; showing cached tags".to_owned()),
        }));
    }

    let client = build_client(&state, &settings);
    let cookie = load_cookie_header(&state, auth.account.id).await?;
    match client
        .autocomplete(kind, &term, cookie.as_ref().map(SecretString::expose))
        .await
    {
        Ok(mut hits) => {
            if let Err(err) = upsert_known_tags(&state.db, &hits).await {
                tracing::warn!(error = %err, "failed to harvest AO3 autocomplete tags");
            }
            if let Err(err) =
                put_cached_query(&state.db, &cache_key, &hits, AUTOCOMPLETE_CACHE_TTL_MS).await
            {
                tracing::warn!(error = %err, "failed to cache AO3 autocomplete response");
            }
            hits.truncate(limit as usize);
            Ok(Json(Ao3AutocompleteResponse {
                term,
                kind: kind.to_owned(),
                source: "remote".to_owned(),
                hits,
                warning: None,
            }))
        }
        Err(err) => {
            tracing::warn!(error = %err, "AO3 autocomplete failed; falling back to local cache");
            let fallback = local_autocomplete(&state.db, kind, &term, limit).await?;
            Ok(Json(Ao3AutocompleteResponse {
                term,
                kind: kind.to_owned(),
                source: "cache".to_owned(),
                hits: fallback,
                warning: Some("AO3 is unreachable; showing locally cached tags".to_owned()),
            }))
        }
    }
}

/// `GET /api/v1/read/ao3/known-tags?q=...&kind=...&limit=...`
async fn known_tags(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<Ao3KnownTagsQuery>,
) -> AppResult<Json<Ao3KnownTagsResponse>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let limit = query.limit.unwrap_or(100).clamp(1, 200);
    let response =
        query_known_tags(&state.db, query.q.as_deref(), query.kind.as_deref(), limit).await?;
    Ok(Json(response))
}

/// `GET /api/v1/read/ao3/tags/search?q=...&kind=...&live=0|1`
async fn search_tags(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<Ao3TagSearchQuery>,
) -> AppResult<Json<Ao3TagSearchResponse>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let trimmed = query.q.trim().to_owned();
    let kind_norm = query
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        .map(|raw| {
            normalize_tag_kind(raw)
                .ok_or_else(|| AppError::validation(format!("unsupported tag kind: {raw}")))
        })
        .transpose()?;
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    if trimmed.is_empty() {
        let local = query_known_tags(&state.db, None, kind_norm, limit).await?;
        return Ok(Json(Ao3TagSearchResponse {
            query: trimmed,
            kind: kind_norm.map(str::to_owned),
            source: "cache".to_owned(),
            tags: local.tags,
            warning: None,
        }));
    }

    let force_live = query.live.unwrap_or(false);
    let cache_key = format!(
        "ts:{}:{}",
        kind_norm.unwrap_or("all"),
        trimmed.to_lowercase()
    );
    if !force_live {
        let local = query_known_tags(&state.db, Some(&trimmed), kind_norm, limit).await?;
        if !local.tags.is_empty() {
            return Ok(Json(Ao3TagSearchResponse {
                query: trimmed,
                kind: kind_norm.map(str::to_owned),
                source: "cache".to_owned(),
                tags: local.tags,
                warning: None,
            }));
        }
        if let Some(mut cached) =
            get_cached_query::<Vec<Ao3TagEntry>>(&state.db, &cache_key).await?
        {
            cached.truncate(limit as usize);
            return Ok(Json(Ao3TagSearchResponse {
                query: trimmed,
                kind: kind_norm.map(str::to_owned),
                source: "cache".to_owned(),
                tags: cached,
                warning: None,
            }));
        }
    }

    let settings = load_settings(&state.db, &state.config).await?;
    if !settings.ao3.enabled {
        return Err(disabled_error());
    }
    let client = build_client(&state, &settings);
    let cookie = load_cookie_header(&state, auth.account.id).await?;
    let cookie_ref = cookie.as_ref().map(SecretString::expose);

    match client.search_tags(&trimmed, kind_norm, cookie_ref).await {
        Ok(mut tags) => {
            // If AO3's HTML tag search returns nothing, also try autocomplete so
            // partial/synonym queries still populate canonical tags.
            if tags.is_empty()
                && let Ok(ac_hits) = client
                    .autocomplete(kind_norm.unwrap_or("tag"), &trimmed, cookie_ref)
                    .await
            {
                tags = ac_hits;
            }
            if let Err(err) = upsert_known_tags(&state.db, &tags).await {
                tracing::warn!(error = %err, "failed to harvest AO3 tag search results");
            }
            if let Err(err) =
                put_cached_query(&state.db, &cache_key, &tags, AUTOCOMPLETE_CACHE_TTL_MS).await
            {
                tracing::warn!(error = %err, "failed to cache AO3 tag search response");
            }
            tags.truncate(limit as usize);
            Ok(Json(Ao3TagSearchResponse {
                query: trimmed,
                kind: kind_norm.map(str::to_owned),
                source: "remote".to_owned(),
                tags,
                warning: None,
            }))
        }
        Err(err) => {
            tracing::warn!(error = %err, "AO3 live tag search failed; falling back to local cache");
            let local = query_known_tags(&state.db, Some(&trimmed), kind_norm, limit).await?;
            Ok(Json(Ao3TagSearchResponse {
                query: trimmed,
                kind: kind_norm.map(str::to_owned),
                source: "cache".to_owned(),
                tags: local.tags,
                warning: Some("AO3 is unreachable; showing locally cached tags".to_owned()),
            }))
        }
    }
}

/// `GET /api/v1/read/ao3/tags/works?name=<tag>&...` — proxy- and slash-safe
/// query-parameter route for AO3 tags containing `/`, `.`, `?`, `#`, `&`, `*`.
async fn tag_works_query(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<Ao3TagWorksQuery>,
) -> AppResult<Json<Ao3TagWorksResponse>> {
    let raw_tag = query.name.clone().unwrap_or_default();
    tag_works_inner(state, auth, raw_tag, query).await
}

/// `GET /api/v1/read/ao3/tags/{tag}/works` — live works listing for a clicked
/// AO3 tag, cached for 10 min unless `?refresh=true`, with local-work fallback.
async fn tag_works(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(raw_tag): Path<String>,
    ApiQuery(query): ApiQuery<Ao3TagWorksQuery>,
) -> AppResult<Json<Ao3TagWorksResponse>> {
    tag_works_inner(state, auth, raw_tag, query).await
}

async fn tag_works_inner(
    state: Arc<AppState>,
    auth: AuthUser,
    raw_tag: String,
    query: Ao3TagWorksQuery,
) -> AppResult<Json<Ao3TagWorksResponse>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let tag = raw_tag.trim().to_owned();
    if tag.is_empty() || tag.chars().count() > 200 {
        return Err(AppError::bad_request("invalid AO3 tag name"));
    }
    let settings = load_settings(&state.db, &state.config).await?;
    if !settings.ao3.enabled {
        return Err(disabled_error());
    }
    let page = query.page.unwrap_or(1).clamp(1, 1000);
    let limit = query.limit.unwrap_or(20).clamp(1, 50);
    let refresh = query.refresh.unwrap_or(false);
    let non_empty = |v: &Option<String>| -> Option<String> {
        v.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let ao3_query = Ao3Query {
        q: non_empty(&query.q),
        tag: non_empty(&query.tag),
        rating: non_empty(&query.rating),
        sort: non_empty(&query.sort),
        page,
        ..Ao3Query::default()
    };

    let cache_key = format!(
        "tw:{}:q={}:t={}:r={}:s={}:p={}",
        tag.to_lowercase(),
        ao3_query.q.as_deref().unwrap_or("").to_lowercase(),
        ao3_query.tag.as_deref().unwrap_or("").to_lowercase(),
        ao3_query.rating.as_deref().unwrap_or("").to_lowercase(),
        ao3_query.sort.as_deref().unwrap_or("").to_lowercase(),
        page
    );

    if !refresh
        && let Some(mut cached) = get_cached_query::<CachedTagWorks>(&state.db, &cache_key).await?
    {
        attach_local_ids(&state, &mut cached.results).await?;
        cached.results.truncate(limit as usize);
        return Ok(Json(Ao3TagWorksResponse {
            tag,
            canonical_tag: cached.canonical_tag,
            results: cached.results,
            page,
            total: cached.total,
            source: "cache".to_owned(),
            warning: None,
        }));
    }

    let client = build_client(&state, &settings);
    let cookie = load_cookie_header(&state, auth.account.id).await?;
    match client
        .fetch_tag_works(&tag, &ao3_query, cookie.as_ref().map(SecretString::expose))
        .await
    {
        Ok(mut fetched) => {
            let mut tag_entries = vec![Ao3TagEntry {
                name: fetched.canonical_tag.clone().unwrap_or_else(|| tag.clone()),
                kind: "tag".to_owned(),
                canonical: fetched.canonical_tag.is_some(),
                canonical_name: fetched.canonical_tag.clone(),
                work_count: fetched.total,
                use_count: 1,
                source: "tag_works".to_owned(),
            }];
            if let Some(canon) = &fetched.canonical_tag
                && !canon.eq_ignore_ascii_case(&tag)
            {
                tag_entries.push(Ao3TagEntry {
                    name: tag.clone(),
                    kind: "tag".to_owned(),
                    canonical: false,
                    canonical_name: Some(canon.clone()),
                    work_count: fetched.total,
                    use_count: 1,
                    source: "tag_works".to_owned(),
                });
            }
            if let Err(err) = upsert_known_tags(&state.db, &tag_entries).await {
                tracing::warn!(error = %err, "failed to record browsed AO3 tag");
            }
            if let Err(err) = harvest_work_cards(&state.db, &fetched.works, "tag_works").await {
                tracing::warn!(error = %err, "failed to harvest AO3 tag-works cards");
            }
            let to_cache = CachedTagWorks {
                canonical_tag: fetched.canonical_tag.clone(),
                total: fetched.total,
                results: fetched.works.clone(),
            };
            if let Err(err) =
                put_cached_query(&state.db, &cache_key, &to_cache, TAG_WORKS_CACHE_TTL_MS).await
            {
                tracing::warn!(error = %err, "failed to cache AO3 tag works response");
            }
            attach_local_ids(&state, &mut fetched.works).await?;
            fetched.works.truncate(limit as usize);
            Ok(Json(Ao3TagWorksResponse {
                tag,
                canonical_tag: fetched.canonical_tag,
                results: fetched.works,
                page,
                total: fetched.total,
                source: "remote".to_owned(),
                warning: None,
            }))
        }
        Err(err) => {
            tracing::warn!(tag = %tag, error = %err, "AO3 tag works fetch failed; falling back to cached works");
            let mut fallback_tags = vec![tag.clone()];
            if let Some(extra) = ao3_query
                .tag
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                fallback_tags.push(extra.to_owned());
            }
            let fallback_query = Ao3SearchQuery {
                q: ao3_query.q,
                fandom: None,
                tag: Some(fallback_tags.join(", ")),
                rating: ao3_query.rating,
                sort: ao3_query.sort,
                page: Some(page),
                limit: Some(limit),
                ..Ao3SearchQuery::default()
            };
            let cached = cached_search(&state.db, &fallback_query, limit).await?;
            let total = i64::try_from(cached.len()).unwrap_or(i64::MAX);
            Ok(Json(Ao3TagWorksResponse {
                tag,
                canonical_tag: None,
                results: cached,
                page,
                total: Some(total),
                source: "cache".to_owned(),
                warning: Some("AO3 is unreachable; showing cached works for this tag".to_owned()),
            }))
        }
    }
}

async fn attach_local_ids(state: &AppState, cards: &mut [Ao3WorkCard]) -> AppResult<()> {
    let ids: Vec<String> = cards.iter().map(|card| card.ao3_id.clone()).collect();
    let local_ids = local_work_ids_for_external(&state.db, &ids).await?;
    for card in cards {
        card.local_work_id = local_ids.get(&card.ao3_id).copied();
    }
    Ok(())
}
