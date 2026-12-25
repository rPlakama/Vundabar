//! Watch external metadata Identify & Apply routes:
//! * `GET /api/v1/watch/items/{id}/identify?q=...`
//! * `POST /api/v1/watch/items/{id}/identify/apply`
//! * `GET /api/v1/watch/series/{id}/identify?q=...`
//! * `POST /api/v1/watch/series/{id}/identify/apply`
//!
//! Queries enabled Watch providers (TMDB, TVMaze, OMDb, Jikan, AniList) using
//! SSRF-safe `WatchProviderClient` + encrypted `provider_secrets` API keys.
//! Applying updates title, year, description (`overview`), rating, genres,
//! poster (cover), backdrop (banner), and dynamic HCT palette.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sqlx::Row;
use vundabar_metadata::watch_providers::{
    ProviderError, WatchProvider, WatchProviderClient, WatchProviderConfig, fetch_cover,
};
use vundabar_types::{
    ApiKeyScope, IdentifyProviderStatus, MetadataProviderId, WatchApplyIdentifyRequest,
    WatchApplyIdentifyResponse, WatchIdentifyCandidate, WatchIdentifySearchResponse,
};

use crate::auth::extractors::AuthUser;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::settings::{load_provider_api_key, load_settings};
use crate::state::AppState;
use crate::watch::access::{require_item_access, require_series_access};
use crate::watch::artwork_store::{
    ArtworkKind, ITEM_KIND, SERIES_KIND, store_remote_artwork, watch_artwork_url,
    watch_series_artwork_url,
};

#[derive(Debug, Default, Deserialize)]
struct IdentifyQuery {
    #[serde(default)]
    q: Option<String>,
}

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/watch/items/{id}/identify", get(identify_item))
        .route(
            "/api/v1/watch/items/{id}/identify/apply",
            post(apply_item_identify),
        )
        .route("/api/v1/watch/series/{id}/identify", get(identify_series))
        .route(
            "/api/v1/watch/series/{id}/identify/apply",
            post(apply_series_identify),
        )
}

async fn identify_item(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(item_id): Path<i64>,
    ApiQuery(query): ApiQuery<IdentifyQuery>,
) -> AppResult<Json<WatchIdentifySearchResponse>> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let (item, library) = require_item_access(&state.db, &auth, item_id).await?;
    let q = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&item.title);
    let is_series = item.series_id.is_some();
    let res = run_watch_search(&state, library.kind.as_str(), q, item.year, is_series).await?;
    Ok(Json(res))
}

async fn identify_series(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(series_id): Path<i64>,
    ApiQuery(query): ApiQuery<IdentifyQuery>,
) -> AppResult<Json<WatchIdentifySearchResponse>> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let (series, library) = require_series_access(&state.db, &auth, series_id).await?;
    let q = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&series.title);
    let res = run_watch_search(&state, library.kind.as_str(), q, series.year, true).await?;
    Ok(Json(res))
}

async fn run_watch_search(
    state: &AppState,
    library_kind: &str,
    query: &str,
    year: Option<i32>,
    is_series: bool,
) -> AppResult<WatchIdentifySearchResponse> {
    let settings = load_settings(&state.db, &state.config).await?;
    let mut candidates = Vec::new();
    let mut providers = Vec::new();

    for cfg in &settings.metadata_providers {
        if !cfg.enabled {
            continue;
        }
        let Some(watch_provider) = WatchProvider::parse(cfg.id.as_str()) else {
            continue;
        };
        let matches_kind = cfg
            .supported_kinds
            .iter()
            .any(|k| k.eq_ignore_ascii_case(library_kind));
        if !matches_kind {
            continue;
        }
        let api_key = load_provider_api_key(&state.db, &state.config, cfg.id).await?;
        if cfg.id.requires_api_key() && api_key.is_none() {
            providers.push(IdentifyProviderStatus {
                provider: cfg.id,
                candidates: 0,
                ok: false,
                error: Some("missing_api_key".to_owned()),
            });
            continue;
        }
        let provider_cfg = WatchProviderConfig {
            provider: watch_provider,
            base_url: cfg.base_url.clone(),
            api_key,
            enabled: true,
        };
        let client = match WatchProviderClient::from_config(
            &state.config.user_agent,
            &provider_cfg,
            state.config.allow_private_provider_endpoints,
        ) {
            Ok(c) => c,
            Err(_) => {
                providers.push(IdentifyProviderStatus {
                    provider: cfg.id,
                    candidates: 0,
                    ok: false,
                    error: Some("invalid_config".to_owned()),
                });
                continue;
            }
        };
        match client.search_kind(query, year, is_series).await {
            Ok(list) => {
                let count = u32::try_from(list.len()).unwrap_or(u32::MAX);
                providers.push(IdentifyProviderStatus {
                    provider: cfg.id,
                    candidates: count,
                    ok: true,
                    error: None,
                });
                for item in list {
                    let pid = MetadataProviderId::parse(&item.provider).unwrap_or(cfg.id);
                    candidates.push(WatchIdentifyCandidate {
                        provider: pid,
                        provider_id: item.external_id,
                        title: item.title,
                        original_title: item.original_title,
                        year: item.year,
                        overview: item.overview,
                        poster_url: item.poster_url,
                        backdrop_url: item.backdrop_url,
                        rating: item.rating,
                        genres: item.genres,
                    });
                }
            }
            Err(err) => {
                providers.push(IdentifyProviderStatus {
                    provider: cfg.id,
                    candidates: 0,
                    ok: false,
                    error: Some(provider_error_code(&err)),
                });
            }
        }
    }

    Ok(WatchIdentifySearchResponse {
        query: query.to_owned(),
        candidates,
        providers,
    })
}

fn provider_error_code(err: &ProviderError) -> String {
    match err {
        ProviderError::Status(code) => format!("http_status_{code}"),
        ProviderError::Blocked => "ssrf_blocked".to_owned(),
        ProviderError::Parse(_) => "parse".to_owned(),
        ProviderError::InvalidConfig(msg) if msg.contains("missing_api_key") => {
            "missing_api_key".to_owned()
        }
        _ => "request_failed".to_owned(),
    }
}

async fn apply_item_identify(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(item_id): Path<i64>,
    ApiJson(body): ApiJson<WatchApplyIdentifyRequest>,
) -> AppResult<Json<WatchApplyIdentifyResponse>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let _ = require_item_access(&state.db, &auth, item_id).await?;
    let title = body.title.trim();
    if title.is_empty() {
        return Err(AppError::validation("title is required"));
    }

    let (poster_url, backdrop_url, seed) = fetch_and_store_artwork(
        &state,
        ITEM_KIND,
        item_id,
        body.poster_url.as_deref(),
        body.backdrop_url.as_deref(),
        false,
    )
    .await?;

    sqlx::query(
        "UPDATE watch_items
         SET title = ?1,
             sort_title = ?2,
             year = COALESCE(?3, year),
             overview = COALESCE(?4, overview),
             rating = COALESCE(?5, rating),
             palette_seed = COALESCE(?6, palette_seed),
             updated_at = ?7
         WHERE id = ?8",
    )
    .bind(title)
    .bind(title.to_lowercase())
    .bind(body.year)
    .bind(body.overview.as_deref())
    .bind(body.rating.map(f64::from))
    .bind(seed.map(i64::from))
    .bind(now_ms())
    .bind(item_id)
    .execute(state.db.library())
    .await?;

    replace_watch_genres(&state, "watch_item", item_id, &body.genres).await?;
    state.db.bump_write_epoch();
    Ok(Json(WatchApplyIdentifyResponse {
        updated: true,
        poster_url,
        backdrop_url,
    }))
}

async fn apply_series_identify(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(series_id): Path<i64>,
    ApiJson(body): ApiJson<WatchApplyIdentifyRequest>,
) -> AppResult<Json<WatchApplyIdentifyResponse>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let _ = require_series_access(&state.db, &auth, series_id).await?;
    let title = body.title.trim();
    if title.is_empty() {
        return Err(AppError::validation("title is required"));
    }

    let (poster_url, backdrop_url, seed) = fetch_and_store_artwork(
        &state,
        SERIES_KIND,
        series_id,
        body.poster_url.as_deref(),
        body.backdrop_url.as_deref(),
        true,
    )
    .await?;

    sqlx::query(
        "UPDATE watch_series
         SET title = ?1,
             sort_title = ?2,
             year = COALESCE(?3, year),
             overview = COALESCE(?4, overview),
             rating = COALESCE(?5, rating),
             palette_seed = COALESCE(?6, palette_seed),
             updated_at = ?7
         WHERE id = ?8",
    )
    .bind(title)
    .bind(title.to_lowercase())
    .bind(body.year)
    .bind(body.overview.as_deref())
    .bind(body.rating.map(f64::from))
    .bind(seed.map(i64::from))
    .bind(now_ms())
    .bind(series_id)
    .execute(state.db.library())
    .await?;

    replace_watch_genres(&state, "watch_series", series_id, &body.genres).await?;
    state.db.bump_write_epoch();
    Ok(Json(WatchApplyIdentifyResponse {
        updated: true,
        poster_url,
        backdrop_url,
    }))
}

async fn fetch_and_store_artwork(
    state: &AppState,
    entry_kind: &str,
    entry_id: i64,
    poster_src: Option<&str>,
    backdrop_src: Option<&str>,
    is_series: bool,
) -> AppResult<(Option<String>, Option<String>, Option<u32>)> {
    let mut poster_url = None;
    let mut backdrop_url = None;
    let mut seed = None;

    if let Some(url) = poster_src.map(str::trim).filter(|u| !u.is_empty())
        && let Ok(cover) = fetch_cover(&state.http, url).await
    {
        seed = store_remote_artwork(
            state,
            entry_kind,
            entry_id,
            ArtworkKind::Poster,
            cover.bytes,
        )
        .await?;
        poster_url = Some(if is_series {
            watch_series_artwork_url(entry_id, ArtworkKind::Poster)
        } else {
            watch_artwork_url(entry_id, ArtworkKind::Poster)
        });
    }
    if let Some(url) = backdrop_src.map(str::trim).filter(|u| !u.is_empty())
        && let Ok(cover) = fetch_cover(&state.http, url).await
    {
        let _ = store_remote_artwork(
            state,
            entry_kind,
            entry_id,
            ArtworkKind::Backdrop,
            cover.bytes,
        )
        .await?;
        backdrop_url = Some(if is_series {
            watch_series_artwork_url(entry_id, ArtworkKind::Backdrop)
        } else {
            watch_artwork_url(entry_id, ArtworkKind::Backdrop)
        });
    }
    Ok((poster_url, backdrop_url, seed))
}

async fn replace_watch_genres(
    state: &AppState,
    entry_kind: &str,
    entry_id: i64,
    genres: &[String],
) -> AppResult<()> {
    if genres.is_empty() {
        return Ok(());
    }
    let table_exists: Option<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'watch_genres'",
    )
    .fetch_optional(state.db.library())
    .await?;
    if table_exists.is_none() {
        return Ok(());
    }
    let cols = sqlx::query("PRAGMA table_info(watch_genres)")
        .fetch_all(state.db.library())
        .await?;
    let has_entry_kind = cols.iter().any(|r| {
        r.try_get::<String, _>("name")
            .is_ok_and(|n| n == "entry_kind")
    });
    if has_entry_kind {
        sqlx::query("DELETE FROM watch_genres WHERE entry_kind = ?1 AND entry_id = ?2")
            .bind(entry_kind)
            .bind(entry_id)
            .execute(state.db.library())
            .await?;
        for g in genres.iter().take(12) {
            let trimmed = g.trim();
            if trimmed.is_empty() {
                continue;
            }
            sqlx::query(
                "INSERT OR IGNORE INTO watch_genres (entry_kind, entry_id, genre) VALUES (?1, ?2, ?3)",
            )
            .bind(entry_kind)
            .bind(entry_id)
            .bind(trimmed)
            .execute(state.db.library())
            .await?;
        }
    }
    Ok(())
}
