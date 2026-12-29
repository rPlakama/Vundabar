//! Watch user-state routes: progress sync, mark played/unplayed, favorites
//! (items + series), likes/history/continue lists.
//!
//! All mutations require `write:progress` + CSRF (cookie sessions; Bearer API
//! keys are exempt via `AuthContext::require_csrf`) and resolve the item /
//! series through `watch::access` (scope + library ACL). List endpoints batch
//! cards (progress/favorite/artwork) through `watch::cards`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sqlx::Row;
use vundabar_types::watch::{
    FavoriteRequest, PlayedRequest, WatchListDto, WatchProgressDto, WatchProgressUpdate,
};
use vundabar_types::{ApiKeyScope, OkResponse, PageInfo};

use crate::auth::extractors::AuthUser;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::progress_sync::{ProgressSyncDecision, resolve_progress_timestamp};
use crate::state::AppState;
use crate::watch::access::{require_item_access, require_series_access};
use crate::watch::cards::{self, CARD_COLUMNS, CardSource, card_source_from_row};
use crate::watch::catalog_queries::{decode_cursor, encode_cursor};

/// Default page size for `/watch/likes` and `/watch/history`.
const LIST_DEFAULT_LIMIT: u32 = 50;
/// Maximum page size for `/watch/likes`, `/watch/history` and `/watch/continue`.
const LIST_MAX_LIMIT: u32 = 200;
/// Default / maximum page size for `/watch/continue`.
const CONTINUE_DEFAULT_LIMIT: u32 = 24;

/// Query params for user-list endpoints.
#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Progress/favorites/list routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/watch/items/{id}/progress", post(update_progress))
        .route("/api/v1/watch/items/{id}/played", post(mark_played))
        .route("/api/v1/watch/items/{id}/favorite", post(favorite_item))
        .route("/api/v1/watch/series/{id}/favorite", post(favorite_series))
        .route("/api/v1/watch/likes", get(list_likes))
        .route("/api/v1/watch/history", get(list_history))
        .route("/api/v1/watch/continue", get(list_continue))
}

// --- mutations -------------------------------------------------------------

async fn upsert_progress(
    state: &AppState,
    account_id: i64,
    item_id: i64,
    dto: WatchProgressDto,
    force_reset: bool,
) -> AppResult<WatchProgressDto> {
    let res = sqlx::query(
        "INSERT INTO watch_progress (account_id, item_id, position_ms, duration_ms, watched, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(account_id, item_id) DO UPDATE SET
            position_ms = excluded.position_ms,
            duration_ms = excluded.duration_ms,
            watched = excluded.watched,
            updated_at = excluded.updated_at
         WHERE ?7 = 1 OR excluded.updated_at >= watch_progress.updated_at",
    )
    .bind(account_id)
    .bind(item_id)
    .bind(dto.position_ms)
    .bind(dto.duration_ms)
    .bind(i64::from(dto.watched))
    .bind(dto.updated_at)
    .bind(i64::from(force_reset))
    .execute(state.db.library())
    .await?;
    if res.rows_affected() == 0
        && let Some(row) = sqlx::query(
            "SELECT position_ms, duration_ms, watched, updated_at
             FROM watch_progress WHERE account_id = ?1 AND item_id = ?2",
        )
        .bind(account_id)
        .bind(item_id)
        .fetch_optional(state.db.library())
        .await?
    {
        return Ok(WatchProgressDto {
            position_ms: row.try_get("position_ms")?,
            duration_ms: row.try_get("duration_ms")?,
            watched: row.try_get::<i64, _>("watched")? != 0,
            updated_at: row.try_get("updated_at")?,
        });
    }
    state.db.bump_write_epoch();
    Ok(dto)
}

/// `POST /api/v1/watch/items/{id}/progress`
///
/// `duration_ms` omitted → the item's probed duration. Position is clamped to
/// `[0, duration]`. An explicit `watched` wins; otherwise the item is marked
/// watched when `position / duration >= 0.9` (and `watched: true` with
/// `position_ms: 0` fast-forwards the position to the end).
pub async fn update_progress(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(item_id): Path<i64>,
    headers: HeaderMap,
    ApiJson(update): ApiJson<WatchProgressUpdate>,
) -> AppResult<Json<WatchProgressDto>> {
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    let (item, _library) = require_item_access(&state.db, &auth, item_id).await?;
    let force_reset = update.force_reset.unwrap_or(false);
    let existing = if !force_reset && update.client_updated_at.is_some_and(|ts| ts > 0) {
        sqlx::query(
            "SELECT position_ms, duration_ms, watched, updated_at
             FROM watch_progress WHERE account_id = ?1 AND item_id = ?2",
        )
        .bind(auth.account.id)
        .bind(item.id)
        .fetch_optional(state.db.library())
        .await?
        .map(|row| -> AppResult<WatchProgressDto> {
            Ok(WatchProgressDto {
                position_ms: row.try_get("position_ms")?,
                duration_ms: row.try_get("duration_ms")?,
                watched: row.try_get::<i64, _>("watched")? != 0,
                updated_at: row.try_get("updated_at")?,
            })
        })
        .transpose()?
    } else {
        None
    };
    let server_now = now_ms();
    let updated_at = match resolve_progress_timestamp(
        update.client_updated_at,
        force_reset,
        existing.as_ref().map(|p| p.updated_at),
        server_now,
    ) {
        ProgressSyncDecision::KeepServer => {
            if let Some(dto) = existing {
                return Ok(Json(dto));
            }
            server_now
        }
        ProgressSyncDecision::Accept { updated_at } => updated_at,
    };
    let duration = update
        .duration_ms
        .filter(|d| *d > 0)
        .unwrap_or(item.duration_ms)
        .max(0);
    let mut position = update.position_ms.max(0);
    if duration > 0 {
        position = position.min(duration);
    }
    let auto_watched = duration > 0 && position.saturating_mul(10) >= duration.saturating_mul(9);
    let watched = update.watched.unwrap_or(auto_watched);
    if watched && duration > 0 && position == 0 {
        position = duration;
    }
    let dto = upsert_progress(
        &state,
        auth.account.id,
        item.id,
        WatchProgressDto {
            position_ms: position,
            duration_ms: duration,
            watched,
            updated_at,
        },
        force_reset,
    )
    .await?;
    Ok(Json(dto))
}

/// `POST /api/v1/watch/items/{id}/played` — `{watched: true}` marks the item
/// watched (position = duration); `{watched: false}` resets it (position 0).
pub async fn mark_played(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(item_id): Path<i64>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<PlayedRequest>,
) -> AppResult<Json<WatchProgressDto>> {
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    let (item, _library) = require_item_access(&state.db, &auth, item_id).await?;
    let duration = item.duration_ms.max(0);
    let (position, watched) = if body.watched {
        (duration, true)
    } else {
        (0, false)
    };
    let dto = upsert_progress(
        &state,
        auth.account.id,
        item.id,
        WatchProgressDto {
            position_ms: position,
            duration_ms: duration,
            watched,
            updated_at: now_ms(),
        },
        true,
    )
    .await?;
    Ok(Json(dto))
}

async fn set_like(
    state: &AppState,
    account_id: i64,
    entry_id: i64,
    favorite: bool,
) -> AppResult<()> {
    if favorite {
        sqlx::query(
            "INSERT OR IGNORE INTO likes (account_id, space, entry_id, created_at)
             VALUES (?1, 'watch', ?2, ?3)",
        )
        .bind(account_id)
        .bind(entry_id)
        .bind(now_ms())
        .execute(state.db.library())
        .await?;
    } else {
        sqlx::query(
            "DELETE FROM likes WHERE account_id = ?1 AND space = 'watch' AND entry_id = ?2",
        )
        .bind(account_id)
        .bind(entry_id)
        .execute(state.db.library())
        .await?;
    }
    state.db.bump_write_epoch();
    Ok(())
}

/// `POST /api/v1/watch/items/{id}/favorite` — `{favorite: bool}` → `{ok:true}`.
pub async fn favorite_item(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(item_id): Path<i64>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<FavoriteRequest>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    let (item, _library) = require_item_access(&state.db, &auth, item_id).await?;
    set_like(&state, auth.account.id, item.id, body.favorite).await?;
    Ok(Json(OkResponse::ok()))
}

/// `POST /api/v1/watch/series/{id}/favorite` — `{favorite: bool}` → `{ok:true}`.
/// Series favorites live in the same `likes` table under a negative entry key
/// so they never collide with positive item ids.
pub async fn favorite_series(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(series_id): Path<i64>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<FavoriteRequest>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    let (series, _library) = require_series_access(&state.db, &auth, series_id).await?;
    let key = cards::series_favorite_key(series.id);
    set_like(&state, auth.account.id, key, body.favorite).await?;
    Ok(Json(OkResponse::ok()))
}

// --- lists -----------------------------------------------------------------

fn clamp_limit(limit: Option<u32>, default: u32) -> u32 {
    limit.unwrap_or(default).clamp(1, LIST_MAX_LIMIT)
}

fn parse_list_cursor(raw: Option<&str>) -> AppResult<Option<(i64, i64)>> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let cursor = decode_cursor(raw).ok_or_else(|| AppError::validation("invalid cursor"))?;
    let key = cursor
        .key
        .parse::<i64>()
        .map_err(|_| AppError::validation("invalid cursor"))?;
    Ok(Some((key, cursor.id)))
}

/// Build a `WatchListDto` page from fetched card sources.
async fn list_page(
    state: &AppState,
    account_id: i64,
    sources: &[CardSource],
    limit: u32,
    next_cursor: Option<String>,
) -> AppResult<WatchListDto> {
    let items = cards::cards_for_sources(state, account_id, sources).await?;
    Ok(WatchListDto {
        items,
        page: PageInfo {
            limit,
            next_cursor,
            total: None,
        },
    })
}

/// `GET /api/v1/watch/likes` — favorited items, newest like first.
pub async fn list_likes(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> AppResult<Json<WatchListDto>> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    Ok(Json(
        likes_page(&state, auth.account.id, auth.is_admin(), &query).await?,
    ))
}

/// `GET /api/v1/watch/history` — every item with progress (watched or
/// in-progress), most recently updated first.
pub async fn list_history(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> AppResult<Json<WatchListDto>> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    Ok(Json(
        history_page(&state, auth.account.id, auth.is_admin(), &query).await?,
    ))
}

/// `GET /api/v1/watch/continue` — in-progress items, most recent first.
pub async fn list_continue(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> AppResult<Json<WatchListDto>> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let limit = clamp_limit(query.limit, CONTINUE_DEFAULT_LIMIT);
    let sql = format!(
        "SELECT {CARD_COLUMNS} FROM watch_progress p
         JOIN watch_items i ON i.id = p.item_id
         LEFT JOIN watch_series s ON s.id = i.series_id
         WHERE p.account_id = ?1 AND p.position_ms > 0 AND p.watched = 0
           AND i.kind IN ('film', 'episode')
           AND (?2 = 1 OR EXISTS (SELECT 1 FROM account_library_access a WHERE a.account_id = ?1 AND a.library_id = i.library_id))
         ORDER BY p.updated_at DESC, p.item_id DESC LIMIT ?3"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(auth.account.id)
        .bind(i64::from(auth.is_admin()))
        .bind(i64::from(limit))
        .fetch_all(state.db.library())
        .await?;
    let sources: Vec<CardSource> = rows
        .iter()
        .map(card_source_from_row)
        .collect::<AppResult<Vec<_>>>()?;
    Ok(Json(
        list_page(&state, auth.account.id, &sources, limit, None).await?,
    ))
}

async fn likes_page(
    state: &AppState,
    account_id: i64,
    admin: bool,
    query: &ListQuery,
) -> AppResult<WatchListDto> {
    let limit = clamp_limit(query.limit, LIST_DEFAULT_LIMIT);
    let cursor = parse_list_cursor(query.cursor.as_deref())?;
    let mut sql = format!(
        "SELECT {CARD_COLUMNS}, l.created_at AS cursor_at FROM likes l
         JOIN watch_items i ON i.id = l.entry_id
         LEFT JOIN watch_series s ON s.id = i.series_id
         WHERE l.account_id = ?1 AND l.space = 'watch' AND l.entry_id > 0
           AND i.kind IN ('film', 'episode')
           AND (?2 = 1 OR EXISTS (SELECT 1 FROM account_library_access a WHERE a.account_id = ?1 AND a.library_id = i.library_id))"
    );
    if cursor.is_some() {
        sql.push_str(" AND (l.created_at < ?3 OR (l.created_at = ?3 AND l.entry_id < ?4))");
    }
    sql.push_str(&format!(
        " ORDER BY l.created_at DESC, l.entry_id DESC LIMIT ?{}",
        if cursor.is_some() { 5 } else { 3 }
    ));
    let mut query_builder = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(account_id)
        .bind(i64::from(admin));
    if let Some((key, id)) = cursor {
        query_builder = query_builder.bind(key).bind(id);
    }
    let rows = query_builder
        .bind(i64::from(limit) + 1)
        .fetch_all(state.db.library())
        .await?;
    let has_more = rows.len() > limit as usize;
    let mut sources = Vec::with_capacity(rows.len().min(limit as usize));
    let mut last_key: Option<(i64, i64)> = None;
    for (index, row) in rows.iter().enumerate() {
        if index >= limit as usize {
            break;
        }
        let source = card_source_from_row(row)?;
        last_key = Some((row.try_get("cursor_at")?, source.id));
        sources.push(source);
    }
    let next_cursor = if has_more {
        last_key.map(|(ts, id)| encode_cursor(&ts.to_string(), id))
    } else {
        None
    };
    list_page(state, account_id, &sources, limit, next_cursor).await
}

async fn history_page(
    state: &AppState,
    account_id: i64,
    admin: bool,
    query: &ListQuery,
) -> AppResult<WatchListDto> {
    let limit = clamp_limit(query.limit, LIST_DEFAULT_LIMIT);
    let cursor = parse_list_cursor(query.cursor.as_deref())?;
    let mut sql = format!(
        "SELECT {CARD_COLUMNS}, p.updated_at AS cursor_at FROM watch_progress p
         JOIN watch_items i ON i.id = p.item_id
         LEFT JOIN watch_series s ON s.id = i.series_id
         WHERE p.account_id = ?1 AND (p.watched = 1 OR p.position_ms > 0)
           AND i.kind IN ('film', 'episode')
           AND (?2 = 1 OR EXISTS (SELECT 1 FROM account_library_access a WHERE a.account_id = ?1 AND a.library_id = i.library_id))"
    );
    if cursor.is_some() {
        sql.push_str(" AND (p.updated_at < ?3 OR (p.updated_at = ?3 AND p.item_id < ?4))");
    }
    sql.push_str(&format!(
        " ORDER BY p.updated_at DESC, p.item_id DESC LIMIT ?{}",
        if cursor.is_some() { 5 } else { 3 }
    ));
    let mut query_builder = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(account_id)
        .bind(i64::from(admin));
    if let Some((key, id)) = cursor {
        query_builder = query_builder.bind(key).bind(id);
    }
    let rows = query_builder
        .bind(i64::from(limit) + 1)
        .fetch_all(state.db.library())
        .await?;
    let has_more = rows.len() > limit as usize;
    let mut sources = Vec::with_capacity(rows.len().min(limit as usize));
    let mut last_key: Option<(i64, i64)> = None;
    for (index, row) in rows.iter().enumerate() {
        if index >= limit as usize {
            break;
        }
        let source = card_source_from_row(row)?;
        last_key = Some((row.try_get("cursor_at")?, source.id));
        sources.push(source);
    }
    let next_cursor = if has_more {
        last_key.map(|(ts, id)| encode_cursor(&ts.to_string(), id))
    } else {
        None
    };
    list_page(state, account_id, &sources, limit, next_cursor).await
}
