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
use vundabar_metadata::watch_hygiene::{
    clean_watch_query, extract_embedded_ids, is_valid_imdb_id, rank_and_merge_watch_candidates,
    score_watch_candidate,
};
use vundabar_metadata::watch_providers::{
    ProviderError, WatchProvider, WatchProviderClient, WatchProviderConfig,
};
use vundabar_types::{
    ApiKeyScope, IdentifyProviderStatus, JobStatus, MetadataMatchAccepted, MetadataProviderId,
    WatchApplyIdentifyRequest, WatchApplyIdentifyResponse, WatchIdentifyCandidate,
    WatchIdentifySearchResponse,
};

use crate::activity::log_activity;
use crate::auth::extractors::AuthUser;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::jobs::new_job;
use crate::read::cover_proxy::fetch_strict_cover;
use crate::settings::{load_provider_api_key, load_settings};
use crate::state::AppState;
use crate::watch::access::{require_item_access, require_series_access};
use crate::watch::artwork_store::{
    ArtworkKind, ITEM_KIND, SERIES_KIND, store_remote_artwork, watch_artwork_url_versioned,
    watch_series_artwork_url_versioned,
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
    let path_hint: Option<String> = sqlx::query_scalar(
        "SELECT fs_path FROM watch_media_files WHERE item_id = ?1 ORDER BY id ASC LIMIT 1",
    )
    .bind(item_id)
    .fetch_optional(state.db.library())
    .await?;
    let user_q = query.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let q = user_q.unwrap_or(&item.title);
    let is_series = item.series_id.is_some();
    let res = run_watch_search(
        &state,
        library.kind.as_str(),
        q,
        item.year,
        is_series,
        if user_q.is_some() {
            None
        } else {
            path_hint.as_deref()
        },
    )
    .await?;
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
    let path_hint: Option<String> = sqlx::query_scalar(
        "SELECT mf.fs_path FROM watch_media_files mf
         JOIN watch_items wi ON wi.id = mf.item_id
         WHERE wi.series_id = ?1 ORDER BY wi.id ASC LIMIT 1",
    )
    .bind(series_id)
    .fetch_optional(state.db.library())
    .await?;
    let user_q = query.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let q = user_q.unwrap_or(&series.title);
    let res = run_watch_search(
        &state,
        library.kind.as_str(),
        q,
        series.year,
        true,
        if user_q.is_some() {
            None
        } else {
            path_hint.as_deref()
        },
    )
    .await?;
    Ok(Json(res))
}

async fn run_watch_search(
    state: &AppState,
    library_kind: &str,
    query: &str,
    year: Option<i32>,
    is_series: bool,
    path_hint: Option<&str>,
) -> AppResult<WatchIdentifySearchResponse> {
    let settings = load_settings(&state.db, &state.config).await?;
    let mut cleaned = clean_watch_query(query);
    if let Some(hint) = path_hint {
        cleaned.embedded_ids.merge_from(&extract_embedded_ids(hint));
    }
    let effective_query = if cleaned.search_query.is_empty() {
        query.trim().to_owned()
    } else {
        cleaned.search_query.clone()
    };
    let effective_year = year.or(cleaned.year);
    let mut chained_ids = cleaned.embedded_ids.clone();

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

        // Direct external-ID shortcut when an embedded or chained ID exists.
        let result = if !chained_ids.is_empty() {
            match client.lookup_by_ids(&chained_ids, is_series).await {
                Ok(list) if !list.is_empty() => Ok(list),
                _ => {
                    client
                        .search_kind(&effective_query, effective_year, is_series)
                        .await
                }
            }
        } else {
            client
                .search_kind(&effective_query, effective_year, is_series)
                .await
        };

        match result {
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
                    // Chain valid external IDs from high-scoring hits to downstream providers.
                    let hit_score = score_watch_candidate(
                        &cleaned.comparable,
                        effective_year,
                        &item.title,
                        item.original_title.as_deref(),
                        item.year,
                    );
                    if hit_score >= 8 || !chained_ids.is_empty() {
                        if chained_ids.imdb.is_none() && is_valid_imdb_id(&item.external_id) {
                            chained_ids.imdb = Some(item.external_id.to_ascii_lowercase());
                        } else if pid == MetadataProviderId::Tmdb && chained_ids.tmdb.is_none() {
                            chained_ids.tmdb = Some(item.external_id.clone());
                        }
                    }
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

    let ranked = rank_and_merge_watch_candidates(candidates, &cleaned.comparable, effective_year);

    Ok(WatchIdentifySearchResponse {
        query: effective_query,
        candidates: ranked,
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

    // Keep `sort_title` anchored to the library folder key so subsequent scans
    // conflict on `(library_id, sort_title)` and never create a duplicate series.
    sqlx::query(
        "UPDATE watch_series
         SET title = ?1,
             year = COALESCE(?2, year),
             overview = COALESCE(?3, overview),
             rating = COALESCE(?4, rating),
             palette_seed = COALESCE(?5, palette_seed),
             updated_at = ?6
         WHERE id = ?7",
    )
    .bind(title)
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

    if let Some(url) = poster_src.map(str::trim).filter(|u| !u.is_empty()) {
        match fetch_strict_cover(&state.config.user_agent, url).await {
            Ok((bytes, _mime)) => {
                if let Some((stored_seed, hash)) =
                    store_remote_artwork(state, entry_kind, entry_id, ArtworkKind::Poster, bytes)
                        .await?
                {
                    seed = stored_seed;
                    poster_url = Some(if is_series {
                        watch_series_artwork_url_versioned(entry_id, ArtworkKind::Poster, &hash)
                    } else {
                        watch_artwork_url_versioned(entry_id, ArtworkKind::Poster, &hash)
                    });
                }
            }
            Err(err) => {
                tracing::warn!(
                    entry_kind,
                    entry_id,
                    warning = %err.warning_message(),
                    "watch poster fetch skipped"
                );
            }
        }
    }
    if let Some(url) = backdrop_src.map(str::trim).filter(|u| !u.is_empty()) {
        match fetch_strict_cover(&state.config.user_agent, url).await {
            Ok((bytes, _mime)) => {
                if let Some((_seed, hash)) =
                    store_remote_artwork(state, entry_kind, entry_id, ArtworkKind::Backdrop, bytes)
                        .await?
                {
                    backdrop_url = Some(if is_series {
                        watch_series_artwork_url_versioned(entry_id, ArtworkKind::Backdrop, &hash)
                    } else {
                        watch_artwork_url_versioned(entry_id, ArtworkKind::Backdrop, &hash)
                    });
                }
            }
            Err(err) => {
                tracing::warn!(
                    entry_kind,
                    entry_id,
                    warning = %err.warning_message(),
                    "watch backdrop fetch skipped"
                );
            }
        }
    }
    Ok((poster_url, backdrop_url, seed))
}

async fn replace_watch_genres(
    state: &AppState,
    entry_kind: &str,
    entry_id: i64,
    genres: &[String],
) -> AppResult<()> {
    if genres.is_empty() || entry_kind != "watch_item" {
        return Ok(());
    }
    let mut tx = state.db.library().begin().await?;
    sqlx::query("DELETE FROM watch_item_genres WHERE item_id = ?1")
        .bind(entry_id)
        .execute(&mut *tx)
        .await?;
    for g in genres.iter().take(12) {
        let trimmed = g.trim();
        if trimmed.is_empty() {
            continue;
        }
        let genre_id: i64 = sqlx::query_scalar(
            "INSERT INTO watch_genres (name) VALUES (?1)
             ON CONFLICT(name) DO UPDATE SET name = excluded.name
             RETURNING id",
        )
        .bind(trimmed)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("INSERT OR IGNORE INTO watch_item_genres (item_id, genre_id) VALUES (?1, ?2)")
            .bind(entry_id)
            .bind(genre_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

struct WatchBatchTarget {
    id: i64,
    title: String,
    year: Option<i32>,
    is_series: bool,
    path_hint: Option<String>,
}

async fn apply_watch_candidate(
    state: &AppState,
    target: &WatchBatchTarget,
    cand: &WatchIdentifyCandidate,
) -> AppResult<()> {
    let title = cand.title.trim();
    if title.is_empty() {
        return Ok(());
    }
    let entry_kind = if target.is_series {
        SERIES_KIND
    } else {
        ITEM_KIND
    };
    let (_poster, _backdrop, seed) = fetch_and_store_artwork(
        state,
        entry_kind,
        target.id,
        cand.poster_url.as_deref(),
        cand.backdrop_url.as_deref(),
        target.is_series,
    )
    .await?;
    if target.is_series {
        sqlx::query(
            "UPDATE watch_series
             SET title = ?1,
                 year = COALESCE(?2, year),
                 overview = COALESCE(?3, overview),
                 rating = COALESCE(?4, rating),
                 palette_seed = COALESCE(?5, palette_seed),
                 updated_at = ?6
             WHERE id = ?7",
        )
        .bind(title)
        .bind(cand.year)
        .bind(cand.overview.as_deref())
        .bind(cand.rating.map(f64::from))
        .bind(seed.map(i64::from))
        .bind(now_ms())
        .bind(target.id)
        .execute(state.db.library())
        .await?;
    } else {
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
        .bind(cand.year)
        .bind(cand.overview.as_deref())
        .bind(cand.rating.map(f64::from))
        .bind(seed.map(i64::from))
        .bind(now_ms())
        .bind(target.id)
        .execute(state.db.library())
        .await?;
    }
    let genre_kind = if target.is_series {
        "watch_series"
    } else {
        "watch_item"
    };
    replace_watch_genres(state, genre_kind, target.id, &cand.genres).await?;
    state.db.bump_write_epoch();
    Ok(())
}

/// Start a background metadata auto-match (or rematch) sweep for a Watch library.
pub async fn batch_match_watch_library(
    state: Arc<AppState>,
    library_id: i64,
    library_kind: &str,
    rematch: bool,
    limit: u32,
    actor: Option<i64>,
) -> AppResult<MetadataMatchAccepted> {
    let limit_i64 = i64::from(limit.clamp(1, 100));
    let mut targets: Vec<WatchBatchTarget> = Vec::new();
    let series_first = matches!(library_kind, "series" | "anime");
    if series_first {
        let sql = if rematch {
            "SELECT s.id, s.title, s.year,
                    (SELECT mf.fs_path FROM watch_media_files mf
                     JOIN watch_items wi ON wi.id = mf.item_id
                     WHERE wi.series_id = s.id ORDER BY wi.id ASC LIMIT 1) AS path_hint
             FROM watch_series s WHERE s.library_id = ?1 ORDER BY s.id ASC LIMIT ?2"
        } else {
            "SELECT s.id, s.title, s.year,
                    (SELECT mf.fs_path FROM watch_media_files mf
                     JOIN watch_items wi ON wi.id = mf.item_id
                     WHERE wi.series_id = s.id ORDER BY wi.id ASC LIMIT 1) AS path_hint
             FROM watch_series s WHERE s.library_id = ?1 AND (s.overview IS NULL OR trim(s.overview) = '') ORDER BY s.id DESC LIMIT ?2"
        };
        let rows = sqlx::query(sql)
            .bind(library_id)
            .bind(limit_i64)
            .fetch_all(state.db.library())
            .await?;
        for row in rows {
            targets.push(WatchBatchTarget {
                id: row.try_get("id")?,
                title: row.try_get("title")?,
                year: row.try_get("year")?,
                is_series: true,
                path_hint: row.try_get("path_hint")?,
            });
        }
    }
    if targets.is_empty() {
        let sql = if rematch {
            "SELECT wi.id, wi.title, wi.year,
                    (SELECT mf.fs_path FROM watch_media_files mf WHERE mf.item_id = wi.id ORDER BY mf.id ASC LIMIT 1) AS path_hint
             FROM watch_items wi WHERE wi.library_id = ?1 AND wi.series_id IS NULL ORDER BY wi.id ASC LIMIT ?2"
        } else {
            "SELECT wi.id, wi.title, wi.year,
                    (SELECT mf.fs_path FROM watch_media_files mf WHERE mf.item_id = wi.id ORDER BY mf.id ASC LIMIT 1) AS path_hint
             FROM watch_items wi WHERE wi.library_id = ?1 AND wi.series_id IS NULL AND (wi.overview IS NULL OR trim(wi.overview) = '') ORDER BY wi.id DESC LIMIT ?2"
        };
        let rows = sqlx::query(sql)
            .bind(library_id)
            .bind(limit_i64)
            .fetch_all(state.db.library())
            .await?;
        for row in rows {
            targets.push(WatchBatchTarget {
                id: row.try_get("id")?,
                title: row.try_get("title")?,
                year: row.try_get("year")?,
                is_series: false,
                path_hint: row.try_get("path_hint")?,
            });
        }
    }
    if targets.is_empty() {
        return Err(AppError::conflict(if rematch {
            "no watch items found to rematch"
        } else {
            "no unmatched watch items to auto-match"
        }));
    }
    let selected = targets.len();
    let job_id = format!("metadata-match-{}", uuid::Uuid::now_v7());
    let label = if rematch {
        "Metadata rematch"
    } else {
        "Metadata auto-match"
    };
    let mut job = new_job(&job_id, "metadata_match", label);
    job.pct = Some(0);
    job.message = Some(format!("matching {selected} watch item(s)"));
    state.jobs.upsert_job(&state.events, job);

    let state_clone = Arc::clone(&state);
    let job_id_clone = job_id.clone();
    let kind_owned = library_kind.to_owned();
    tokio::spawn(async move {
        let total = targets.len().max(1);
        let mut applied = 0usize;
        for (idx, target) in targets.iter().enumerate() {
            if let Ok(search) = run_watch_search(
                &state_clone,
                &kind_owned,
                &target.title,
                target.year,
                target.is_series,
                target.path_hint.as_deref(),
            )
            .await
                && let Some(best) = search.candidates.first()
                && apply_watch_candidate(&state_clone, target, best)
                    .await
                    .is_ok()
            {
                applied += 1;
            }
            let pct = u32::try_from(((idx + 1) * 100) / total).unwrap_or(100);
            let mut progress = state_clone
                .jobs
                .job(&job_id_clone)
                .unwrap_or_else(|| new_job(&job_id_clone, "metadata_match", label));
            progress.status = JobStatus::Running;
            progress.pct = Some(pct.min(99));
            progress.message = Some(format!(
                "processed {}/{total} watch item(s) ({applied} matched)",
                idx + 1
            ));
            state_clone.jobs.upsert_job(&state_clone.events, progress);
        }
        let mut done_job = state_clone
            .jobs
            .job(&job_id_clone)
            .unwrap_or_else(|| new_job(&job_id_clone, "metadata_match", label));
        done_job.status = JobStatus::Completed;
        done_job.pct = Some(100);
        done_job.done = true;
        done_job.finished_at = Some(now_ms());
        done_job.message = Some(format!("matched {applied}/{total} watch item(s)"));
        state_clone.jobs.upsert_job(&state_clone.events, done_job);
    });

    if let Err(err) = log_activity(
        &state.db,
        if rematch {
            "metadata.rematch"
        } else {
            "metadata.auto_match"
        },
        "info",
        &format!("started watch metadata match for {selected} item(s) (job {job_id})"),
        actor,
        Some(library_id),
    )
    .await
    {
        tracing::warn!(error = %err, "activity log write failed");
    }
    Ok(Json(MetadataMatchAccepted {
        job_id,
        works: u32::try_from(selected).unwrap_or(u32::MAX),
    })
    .0)
}

/// Trigger a post-scan Watch metadata auto-match sweep if any unmatched entries
/// exist. Returns `Ok(None)` when nothing needs matching.
pub async fn trigger_watch_library_auto_match(
    state: Arc<AppState>,
    library_id: i64,
    library_kind: &str,
    limit: u32,
    actor: Option<i64>,
) -> AppResult<Option<MetadataMatchAccepted>> {
    match batch_match_watch_library(state, library_id, library_kind, false, limit, actor).await {
        Ok(accepted) => Ok(Some(accepted)),
        Err(err) if matches!(err.status(), axum::http::StatusCode::CONFLICT) => Ok(None),
        Err(err) => Err(err),
    }
}
