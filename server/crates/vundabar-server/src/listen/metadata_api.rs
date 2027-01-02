//! Listen external metadata Identify, Apply, LRCLIB lyrics, and opt-in
//! batch auto-match routes:
//! * `GET  /api/v1/listen/albums/{id}/identify?q=...`
//! * `POST /api/v1/listen/albums/{id}/identify/apply`
//! * `GET  /api/v1/listen/artists/{id}/identify?q=...`
//! * `POST /api/v1/listen/artists/{id}/identify/apply`
//! * `GET  /api/v1/listen/tracks/{id}/lyrics`
//!
//! Queries enabled music metadata providers (MusicBrainz, Cover Art Archive,
//! LRCLIB, iTunes, TheAudioDB, Discogs, Last.fm) through `vundabar-metadata`
//! using the shared SSRF-safe HTTP client + encrypted `provider_secrets` keys.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sqlx::Row;
use vundabar_metadata::music_providers::{
    MusicProviderConfig, fetch_cover_art_url, fetch_lyrics, is_music_provider, search_album,
    search_artist,
};
use vundabar_types::{
    ApiKeyScope, IdentifyProviderStatus, JobStatus, ListenApplyIdentifyRequest,
    ListenApplyIdentifyResponse, ListenIdentifyCandidate, ListenIdentifySearchResponse,
    ListenLyricsDto, MetadataMatchAccepted, MetadataProviderId,
};

use crate::activity::log_activity;
use crate::auth::extractors::{AdminUser, AuthUser};
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::jobs::new_job;
use crate::read::cover_proxy::fetch_strict_cover;
use crate::settings::{load_provider_api_key, load_settings};
use crate::state::AppState;

use super::access::{
    album_cover_url, require_album_access, require_artist_access, require_track_access,
};
use super::artwork::{prepare_cover_bytes, save_covers};

#[derive(Debug, Default, Deserialize)]
struct IdentifyQuery {
    #[serde(default)]
    q: Option<String>,
}

/// Listen metadata routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/listen/albums/{id}/identify", get(identify_album))
        .route(
            "/api/v1/listen/albums/{id}/identify/apply",
            post(apply_album_identify),
        )
        .route("/api/v1/listen/artists/{id}/identify", get(identify_artist))
        .route(
            "/api/v1/listen/artists/{id}/identify/apply",
            post(apply_artist_identify),
        )
        .route("/api/v1/listen/tracks/{id}/lyrics", get(get_track_lyrics))
}

async fn load_music_configs(state: &AppState) -> AppResult<Vec<MusicProviderConfig>> {
    let settings = load_settings(&state.db, &state.config).await?;
    let mut out = Vec::new();
    for p in settings.metadata_providers {
        if !p.enabled || !is_music_provider(p.id) {
            continue;
        }
        let api_key = load_provider_api_key(&state.db, &state.config, p.id).await?;
        out.push(MusicProviderConfig::new(p.id, true, p.base_url).with_api_key(api_key));
    }
    Ok(out)
}

async fn album_artist_name(
    state: &AppState,
    album_artist_id: Option<i64>,
) -> AppResult<Option<String>> {
    let Some(artist_id) = album_artist_id else {
        return Ok(None);
    };
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM listen_artists WHERE id = ?1")
        .bind(artist_id)
        .fetch_optional(state.db.library_ro())
        .await?;
    Ok(name.filter(|n| !n.trim().is_empty() && n != "Unknown Artist"))
}

async fn run_album_search(
    state: &AppState,
    query: &str,
    artist_hint: Option<&str>,
) -> AppResult<ListenIdentifySearchResponse> {
    let configs = load_music_configs(state).await?;
    let allow_private = state.config.allow_private_provider_endpoints;
    let ua = &state.config.user_agent;
    let mut candidates: Vec<ListenIdentifyCandidate> = Vec::new();
    let mut provider_status: Vec<IdentifyProviderStatus> = Vec::new();
    let mut any_search_provider = false;

    for cfg in &configs {
        if matches!(
            cfg.id,
            MetadataProviderId::Coverartarchive | MetadataProviderId::Lrclib
        ) {
            continue;
        }
        any_search_provider = true;
        match search_album(ua, cfg, query, artist_hint, 8, allow_private).await {
            Ok(mut items) => {
                let count = u32::try_from(items.len()).unwrap_or(u32::MAX);
                provider_status.push(IdentifyProviderStatus {
                    provider: cfg.id,
                    candidates: count,
                    ok: true,
                    error: None,
                });
                candidates.append(&mut items);
            }
            Err(err) => {
                tracing::warn!(provider = cfg.id.as_str(), error = %err, "listen album identify failed");
                provider_status.push(IdentifyProviderStatus {
                    provider: cfg.id,
                    candidates: 0,
                    ok: false,
                    error: Some(err.category()),
                });
            }
        }
    }

    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.provider.as_str().cmp(b.provider.as_str()))
    });

    Ok(ListenIdentifySearchResponse {
        query: query.to_owned(),
        candidates,
        providers_enabled: any_search_provider,
        provider_status,
    })
}

async fn identify_album(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(album_id): Path<i64>,
    ApiQuery(query): ApiQuery<IdentifyQuery>,
) -> AppResult<Json<ListenIdentifySearchResponse>> {
    auth.require_scope(ApiKeyScope::ReadListen)?;
    let (album, _library) = require_album_access(&state.db, &auth, album_id).await?;
    let user_q = query.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let q = user_q.unwrap_or(&album.title);
    let artist_hint = album_artist_name(&state, album.album_artist_id).await?;
    let res = run_album_search(&state, q, artist_hint.as_deref()).await?;
    Ok(Json(res))
}

async fn apply_album_cover_url(state: &Arc<AppState>, album_id: i64, url: &str) -> Option<String> {
    let (bytes, _mime) = fetch_strict_cover(&state.config.user_agent, url)
        .await
        .ok()?;
    let cache_dir = state.config.cache_dir.clone();
    let src = url.chars().take(1024).collect::<String>();
    let prepared =
        tokio::task::spawn_blocking(move || prepare_cover_bytes(&cache_dir, album_id, &bytes, src))
            .await
            .ok()
            .flatten()?;
    let content_hash = prepared.content_hash.clone();
    save_covers(state, &[prepared]).await.ok()?;
    Some(crate::read::cover_proxy::versioned_artwork_url(
        album_cover_url(album_id),
        &content_hash,
    ))
}

async fn resolve_album_cover(
    state: &Arc<AppState>,
    album_id: i64,
    req: &ListenApplyIdentifyRequest,
) -> Option<String> {
    if let Some(url) = req
        .cover_url
        .as_deref()
        .map(str::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        && let Some(local) = apply_album_cover_url(state, album_id, url).await
    {
        return Some(local);
    }
    if (req.mb_release_id.is_some() || req.mb_release_group_id.is_some())
        && let Ok(configs) = load_music_configs(state).await
        && let Some(caa) = configs
            .iter()
            .find(|c| c.id == MetadataProviderId::Coverartarchive)
        && let Ok(Some(caa_url)) = fetch_cover_art_url(
            &state.config.user_agent,
            caa,
            req.mb_release_id.as_deref(),
            req.mb_release_group_id.as_deref(),
            state.config.allow_private_provider_endpoints,
        )
        .await
    {
        return apply_album_cover_url(state, album_id, &caa_url).await;
    }
    None
}

async fn apply_album_identify(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    Path(album_id): Path<i64>,
    ApiJson(req): ApiJson<ListenApplyIdentifyRequest>,
) -> AppResult<Json<ListenApplyIdentifyResponse>> {
    auth.require_admin()?;
    auth.require_csrf(&headers)?;
    let (album, library) = require_album_access(&state.db, &auth, album_id).await?;
    let cover_url = resolve_album_cover(&state, album_id, &req).await;
    let now = now_ms();
    let title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    // Keep `sort_title` anchored to the scanner key so subsequent scans never
    // create duplicate album rows on `idx_listen_albums_identity`.
    sqlx::query(
        "UPDATE listen_albums SET
            title = COALESCE(?1, title),
            year = COALESCE(?2, year),
            release_date = COALESCE(?3, release_date),
            release_type = COALESCE(?4, release_type),
            label = COALESCE(?5, label),
            catalog_number = COALESCE(?6, catalog_number),
            overview = COALESCE(?7, overview),
            mb_release_id = COALESCE(?8, mb_release_id),
            mb_release_group_id = COALESCE(?9, mb_release_group_id),
            updated_at = ?10
         WHERE id = ?11",
    )
    .bind(title)
    .bind(req.year.map(i64::from))
    .bind(req.release_date.as_deref())
    .bind(req.release_type.as_deref())
    .bind(req.label.as_deref())
    .bind(req.catalog_number.as_deref())
    .bind(req.overview.as_deref())
    .bind(req.mb_release_id.as_deref())
    .bind(req.mb_release_group_id.as_deref())
    .bind(now)
    .bind(album_id)
    .execute(state.db.library())
    .await?;
    state.db.bump_write_epoch();
    let _ = log_activity(
        &state.db,
        "metadata.apply",
        "info",
        &format!(
            "applied {} metadata to album '{}' (#{})",
            req.provider.as_str(),
            album.title,
            album_id
        ),
        Some(auth.account.id),
        Some(library.id),
    )
    .await;
    Ok(Json(ListenApplyIdentifyResponse {
        updated: true,
        cover_url,
    }))
}

async fn identify_artist(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(artist_id): Path<i64>,
    ApiQuery(query): ApiQuery<IdentifyQuery>,
) -> AppResult<Json<ListenIdentifySearchResponse>> {
    auth.require_scope(ApiKeyScope::ReadListen)?;
    let (artist, _library) = require_artist_access(&state.db, &auth, artist_id).await?;
    let q = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&artist.name);
    let configs = load_music_configs(&state).await?;
    let allow_private = state.config.allow_private_provider_endpoints;
    let ua = &state.config.user_agent;
    let mut candidates = Vec::new();
    let mut provider_status = Vec::new();
    let mut any_provider = false;

    for cfg in &configs {
        if !matches!(
            cfg.id,
            MetadataProviderId::Musicbrainz
                | MetadataProviderId::Theaudiodb
                | MetadataProviderId::Lastfm
        ) {
            continue;
        }
        any_provider = true;
        match search_artist(ua, cfg, q, 8, allow_private).await {
            Ok(mut items) => {
                provider_status.push(IdentifyProviderStatus {
                    provider: cfg.id,
                    candidates: u32::try_from(items.len()).unwrap_or(u32::MAX),
                    ok: true,
                    error: None,
                });
                candidates.append(&mut items);
            }
            Err(err) => {
                tracing::warn!(provider = cfg.id.as_str(), error = %err, "listen artist identify failed");
                provider_status.push(IdentifyProviderStatus {
                    provider: cfg.id,
                    candidates: 0,
                    ok: false,
                    error: Some(err.category()),
                });
            }
        }
    }
    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(Json(ListenIdentifySearchResponse {
        query: q.to_owned(),
        candidates,
        providers_enabled: any_provider,
        provider_status,
    }))
}

async fn apply_artist_identify(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    Path(artist_id): Path<i64>,
    ApiJson(req): ApiJson<ListenApplyIdentifyRequest>,
) -> AppResult<Json<ListenApplyIdentifyResponse>> {
    auth.require_admin()?;
    auth.require_csrf(&headers)?;
    let (artist, library) = require_artist_access(&state.db, &auth, artist_id).await?;
    let now = now_ms();
    // Keep `sort_title` anchored to the scanner key so subsequent scans never
    // create duplicate album rows on `idx_listen_albums_identity`.
    sqlx::query(
        "UPDATE listen_artists SET
            mb_artist_id = COALESCE(?1, mb_artist_id),
            disambiguation = COALESCE(?2, disambiguation),
            bio = COALESCE(?3, bio),
            updated_at = ?4
         WHERE id = ?5",
    )
    .bind(req.mb_artist_id.as_deref())
    .bind(req.disambiguation.as_deref())
    .bind(req.overview.as_deref())
    .bind(now)
    .bind(artist_id)
    .execute(state.db.library())
    .await?;
    state.db.bump_write_epoch();
    let _ = log_activity(
        &state.db,
        "metadata.apply",
        "info",
        &format!(
            "applied {} metadata to artist '{}' (#{})",
            req.provider.as_str(),
            artist.name,
            artist_id
        ),
        Some(auth.account.id),
        Some(library.id),
    )
    .await;
    Ok(Json(ListenApplyIdentifyResponse {
        updated: true,
        cover_url: None,
    }))
}

async fn get_track_lyrics(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(track_id): Path<i64>,
) -> AppResult<Json<ListenLyricsDto>> {
    auth.require_scope(ApiKeyScope::ReadListen)?;
    let (track, library) = require_track_access(&state.db, &auth, track_id).await?;
    // 1. Check local `.lrc` sidecar in the track's album directory first.
    if let Ok(Some(audio)) = super::access::primary_audio_file(&state.db, track.id).await {
        let root = std::path::PathBuf::from(library.root_path);
        let audio_path = std::path::PathBuf::from(audio.fs_path);
        let title = track.title.clone();
        let local = tokio::task::spawn_blocking(move || {
            super::lyrics_local::load_local_lrc(&root, &audio_path, &title)
        })
        .await
        .ok()
        .flatten();
        if let Some(local) = local {
            return Ok(Json(ListenLyricsDto {
                track_id,
                provider: None,
                source: Some("local".to_owned()),
                instrumental: false,
                plain_lyrics: local.plain_lyrics,
                synced_lyrics: local.synced_lyrics,
            }));
        }
    }
    // 2. Fall back to enabled remote lyrics provider (LRCLIB).
    let configs = load_music_configs(&state).await?;
    let Some(lrclib) = configs.iter().find(|c| c.id == MetadataProviderId::Lrclib) else {
        return Err(AppError::not_found(
            "no local .lrc found and LRCLIB lyrics provider is not enabled",
        ));
    };
    let result = fetch_lyrics(
        &state.config.user_agent,
        lrclib,
        &track.artist_name,
        &track.title,
        track.album_title.as_deref(),
        track.duration_ms,
        state.config.allow_private_provider_endpoints,
    )
    .await
    .map_err(|err| {
        tracing::warn!(track_id, error = %err, "lrclib lyrics lookup failed");
        AppError::not_found("lyrics unavailable")
    })?
    .ok_or_else(|| AppError::not_found("lyrics not found"))?;
    Ok(Json(ListenLyricsDto {
        track_id,
        provider: Some(MetadataProviderId::Lrclib),
        source: Some("lrclib".to_owned()),
        instrumental: result.instrumental,
        plain_lyrics: result.plain_lyrics,
        synced_lyrics: result.synced_lyrics,
    }))
}

/// Queue a background metadata auto-match sweep for albums in a Listen library.
pub async fn batch_match_listen_library(
    state: Arc<AppState>,
    library_id: i64,
    rematch: bool,
    limit: u32,
    actor_account_id: Option<i64>,
) -> AppResult<MetadataMatchAccepted> {
    let accepted =
        trigger_listen_library_auto_match(state, library_id, rematch, limit, actor_account_id)
            .await?;
    accepted.ok_or_else(|| AppError::conflict("no eligible albums to auto-match"))
}

/// Trigger an opt-in Listen album metadata match sweep (returns `None` when no
/// albums need matching or no music metadata providers are enabled).
pub async fn trigger_listen_library_auto_match(
    state: Arc<AppState>,
    library_id: i64,
    rematch: bool,
    limit: u32,
    actor_account_id: Option<i64>,
) -> AppResult<Option<MetadataMatchAccepted>> {
    let configs = load_music_configs(&state).await?;
    if !configs.iter().any(|c| {
        !matches!(
            c.id,
            MetadataProviderId::Coverartarchive | MetadataProviderId::Lrclib
        )
    }) {
        return Ok(None);
    }
    let sql = if rematch {
        "SELECT id, title, album_artist_id FROM listen_albums WHERE library_id = ?1 ORDER BY id ASC LIMIT ?2"
    } else {
        "SELECT id, title, album_artist_id FROM listen_albums
         WHERE library_id = ?1 AND mb_release_id IS NULL AND overview IS NULL
         ORDER BY id ASC LIMIT ?2"
    };
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(library_id)
        .bind(i64::from(limit.clamp(1, 100)))
        .fetch_all(state.db.library_ro())
        .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let mut targets: Vec<(i64, String, Option<i64>)> = Vec::with_capacity(rows.len());
    for row in rows {
        targets.push((
            row.try_get("id")?,
            row.try_get("title")?,
            row.try_get("album_artist_id")?,
        ));
    }
    let count = u32::try_from(targets.len()).unwrap_or(u32::MAX);
    let job_id = format!("metadata-match-{}", uuid::Uuid::now_v7());
    let mut job = new_job(&job_id, "metadata_match", "Music metadata auto-match");
    job.pct = Some(0);
    job.message = Some(format!("matching {count} album(s)"));
    state.jobs.upsert_job(&state.events, job);

    let task_state = Arc::clone(&state);
    let task_job_id = job_id.clone();
    tokio::spawn(async move {
        let mut matched = 0u32;
        let mut done = 0u32;
        for (album_id, title, artist_id) in targets {
            let artist_hint = album_artist_name(&task_state, artist_id)
                .await
                .ok()
                .flatten();
            if let Ok(res) = run_album_search(&task_state, &title, artist_hint.as_deref()).await
                && let Some(best) = res.candidates.into_iter().next()
                && best.score >= 0.85
            {
                let req = ListenApplyIdentifyRequest {
                    provider: best.provider,
                    provider_id: best.provider_id,
                    title: None, // keep local album title on auto-match
                    year: best.year,
                    release_date: best.release_date,
                    release_type: best.release_type,
                    label: best.label,
                    catalog_number: best.catalog_number,
                    disambiguation: best.disambiguation,
                    overview: best.overview,
                    cover_url: best.cover_url,
                    mb_release_id: best.mb_release_id,
                    mb_release_group_id: best.mb_release_group_id,
                    mb_artist_id: best.mb_artist_id,
                    genres: best.genres,
                };
                // Preserve existing local `cover.*` / embedded covers during auto-match;
                // fall back to metadata provider artwork only when no cover is cached yet.
                let has_existing_cover =
                    super::access::cover_album_ids(&task_state.db, &[album_id])
                        .await
                        .is_ok_and(|set| set.contains(&album_id));
                if !has_existing_cover {
                    let _ = resolve_album_cover(&task_state, album_id, &req).await;
                }
                let now = now_ms();
                let updated = sqlx::query(
                    "UPDATE listen_albums SET
                        year = COALESCE(year, ?1),
                        release_date = COALESCE(release_date, ?2),
                        release_type = COALESCE(release_type, ?3),
                        label = COALESCE(label, ?4),
                        catalog_number = COALESCE(catalog_number, ?5),
                        overview = COALESCE(overview, ?6),
                        mb_release_id = COALESCE(mb_release_id, ?7),
                        mb_release_group_id = COALESCE(mb_release_group_id, ?8),
                        updated_at = ?9
                     WHERE id = ?10",
                )
                .bind(req.year.map(i64::from))
                .bind(req.release_date.as_deref())
                .bind(req.release_type.as_deref())
                .bind(req.label.as_deref())
                .bind(req.catalog_number.as_deref())
                .bind(req.overview.as_deref())
                .bind(req.mb_release_id.as_deref())
                .bind(req.mb_release_group_id.as_deref())
                .bind(now)
                .bind(album_id)
                .execute(task_state.db.library())
                .await;
                if updated.is_ok() {
                    matched += 1;
                }
            }
            done += 1;
            let pct = (done.saturating_mul(100)) / count.max(1);
            let mut progress = new_job(&task_job_id, "metadata_match", "Music metadata auto-match");
            progress.status = JobStatus::Running;
            progress.pct = Some(pct);
            progress.message = Some(format!("matched {matched}/{done} album(s)"));
            task_state.jobs.upsert_job(&task_state.events, progress);
        }
        task_state.db.bump_write_epoch();
        let mut final_job = new_job(&task_job_id, "metadata_match", "Music metadata auto-match");
        final_job.status = JobStatus::Completed;
        final_job.done = true;
        final_job.pct = Some(100);
        final_job.finished_at = Some(now_ms());
        final_job.message = Some(format!("matched {matched}/{count} album(s)"));
        task_state.jobs.upsert_job(&task_state.events, final_job);
        let _ = log_activity(
            &task_state.db,
            "metadata.auto_match",
            "info",
            &format!("listen auto-match finished: {matched}/{count} album(s) matched"),
            actor_account_id,
            Some(library_id),
        )
        .await;
    });

    Ok(Some(MetadataMatchAccepted {
        job_id,
        works: count,
    }))
}
