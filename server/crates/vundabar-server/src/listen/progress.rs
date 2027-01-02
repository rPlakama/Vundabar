//! Listen user-state routes: playback progress, likes, likes list and play
//! history.
//!
//! Routes (mounted under `/api/v1`):
//! - `POST /listen/tracks/{id}/progress` — upsert `listen_progress`, record a
//!   `listen_play_history` row once a play is meaningful (>= 30 s or >= 60% of
//!   a short track) and finalize/increment `play_count` on completion.
//! - `POST /listen/tracks/{id}/like` — idempotent like/unlike toggle.
//! - `GET  /listen/likes` — liked tracks, newest like first.
//! - `GET  /listen/history` — play history entries, newest play first.
//!
//! Mutations require `write:progress` + CSRF for cookie sessions (Bearer API
//! keys are exempt through `AuthContext::require_csrf`) and resolve the track
//! through `listen::access` (`read:listen` + library ACL). Lists require
//! `read:listen` and filter by ACL inside SQL.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use sqlx::Row;
use vundabar_types::listen::{
    LISTEN_LIST_DEFAULT_LIMIT, LISTEN_LIST_MAX_LIMIT, ListenHistoryItemDto, ListenHistoryListDto,
    ListenLikeRequest, ListenProgressDto, ListenProgressUpdateRequest,
    ListenProgressUpdateResponse, ListenTrackListDto,
};
use vundabar_types::{ApiKeyScope, OkResponse, PageInfo};

use crate::auth::extractors::AuthUser;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::http::pagination::ListQuery;
use crate::progress_sync::set_like;
use crate::state::AppState;
use crate::watch::catalog_queries::{decode_cursor, encode_cursor};

use super::access::{ListenTrackRow, require_album_access, require_track_access};
use super::cards;

/// Minimum listened time before an in-progress play is written to history.
const HISTORY_MIN_MS: i64 = 30_000;
/// An open (`completed = 0`) history row is updated instead of inserting a new
/// row for this long after it was last touched.
const OPEN_PLAY_WINDOW_MS: i64 = 6 * 60 * 60 * 1000;
/// Repeated `completed = true` updates within this window are treated as one
/// completion (protects `play_count` from client retries).
const COMPLETED_DEDUPE_MS: i64 = 10_000;

/// User-state routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/listen/tracks/{id}/progress", post(update_progress))
        .route("/api/v1/listen/tracks/{id}/like", post(toggle_like))
        .route("/api/v1/listen/albums/{id}/like", post(toggle_album_like))
        .route("/api/v1/listen/likes", get(list_likes))
        .route("/api/v1/listen/history", get(list_history))
}

/// Check whether `account_id` has favorited `album_id`.
pub(crate) async fn album_is_liked(db: &Db, account_id: i64, album_id: i64) -> AppResult<bool> {
    let exists: i64 = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM listen_album_likes WHERE account_id = ?1 AND album_id = ?2)",
    )
    .bind(account_id)
    .bind(album_id)
    .fetch_one(db.library_ro())
    .await?;
    Ok(exists != 0)
}

/// Load one account's stored progress for a track.
pub(crate) async fn load_progress(
    db: &Db,
    account_id: i64,
    track_id: i64,
) -> AppResult<Option<ListenProgressDto>> {
    let row = sqlx::query(
        "SELECT position_ms, duration_ms, completed, updated_at
         FROM listen_progress WHERE account_id = ?1 AND track_id = ?2",
    )
    .bind(account_id)
    .bind(track_id)
    .fetch_optional(db.library_ro())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(ListenProgressDto {
        position_ms: row.try_get("position_ms")?,
        duration_ms: row.try_get("duration_ms")?,
        completed: row.try_get::<i64, _>("completed")? != 0,
        updated_at: row.try_get("updated_at")?,
    }))
}

/// Normalized progress payload shared by HTTP progress and Subsonic scrobble.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ProgressInput {
    pub position_ms: i64,
    pub duration_ms: Option<i64>,
    pub completed: bool,
}

fn normalize(input: ProgressInput, track_duration_ms: i64) -> AppResult<(i64, i64, bool)> {
    if input.position_ms < 0 {
        return Err(AppError::validation("position_ms must not be negative"));
    }
    if input.duration_ms.is_some_and(|duration| duration < 0) {
        return Err(AppError::validation("duration_ms must not be negative"));
    }
    let duration = input
        .duration_ms
        .filter(|duration| *duration > 0)
        .unwrap_or(track_duration_ms)
        .max(0);
    let position = if duration > 0 {
        input.position_ms.min(duration)
    } else {
        input.position_ms
    };
    Ok((position, duration, input.completed))
}

/// Threshold after which an in-progress play is recorded in history.
fn history_threshold_ms(duration_ms: i64) -> i64 {
    if duration_ms > 0 {
        (duration_ms.saturating_mul(3) / 5).min(HISTORY_MIN_MS)
    } else {
        HISTORY_MIN_MS
    }
}

async fn fetch_play_count(db: &Db, track_id: i64) -> AppResult<i64> {
    let count: Option<i64> =
        sqlx::query_scalar("SELECT play_count FROM listen_tracks WHERE id = ?1")
            .bind(track_id)
            .fetch_optional(db.library_ro())
            .await?;
    Ok(count.unwrap_or(0))
}

/// Apply one progress update: upsert `listen_progress`, then create/advance a
/// `listen_play_history` row and `play_count` when appropriate.
///
/// Returns `(progress, history_recorded, play_count)`.
pub(crate) async fn apply_progress(
    db: &Db,
    account_id: i64,
    track: &ListenTrackRow,
    input: ProgressInput,
) -> AppResult<(ListenProgressDto, bool, i64)> {
    let (position, duration, completed) = normalize(input, track.duration_ms)?;
    let now = now_ms();
    let mut tx = db.library().begin().await?;

    sqlx::query(
        "INSERT INTO listen_progress (account_id, track_id, position_ms, duration_ms, completed, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(account_id, track_id) DO UPDATE SET
            position_ms = excluded.position_ms,
            duration_ms = excluded.duration_ms,
            completed = excluded.completed,
            updated_at = excluded.updated_at",
    )
    .bind(account_id)
    .bind(track.id)
    .bind(position)
    .bind(duration)
    .bind(i64::from(completed))
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let latest = sqlx::query(
        "SELECT id, played_at, completed FROM listen_play_history
         WHERE account_id = ?1 AND track_id = ?2
         ORDER BY played_at DESC, id DESC LIMIT 1",
    )
    .bind(account_id)
    .bind(track.id)
    .fetch_optional(&mut *tx)
    .await?;
    let latest: Option<(i64, i64, bool)> = match latest {
        Some(row) => Some((
            row.try_get("id")?,
            row.try_get("played_at")?,
            row.try_get::<i64, _>("completed")? != 0,
        )),
        None => None,
    };

    let should_record = completed || position >= history_threshold_ms(duration);
    let mut history_recorded = false;
    let mut increment_play_count = false;

    if should_record {
        let open_id = latest
            .filter(|(_, played_at, done)| {
                !done && now.saturating_sub(*played_at) <= OPEN_PLAY_WINDOW_MS
            })
            .map(|(id, _, _)| id);
        let duplicate_completion = completed
            && latest.is_some_and(|(_, played_at, done)| {
                done && now.saturating_sub(played_at) <= COMPLETED_DEDUPE_MS
            });
        if let Some(id) = open_id {
            sqlx::query(
                "UPDATE listen_play_history SET position_ms = ?1, duration_ms = ?2, completed = ?3, played_at = ?4 WHERE id = ?5",
            )
            .bind(position)
            .bind(duration)
            .bind(i64::from(completed))
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
            history_recorded = true;
            increment_play_count = completed;
        } else if duplicate_completion {
            if let Some((id, _, _)) = latest {
                sqlx::query(
                    "UPDATE listen_play_history SET position_ms = ?1, duration_ms = ?2, completed = 1, played_at = ?3 WHERE id = ?4",
                )
                .bind(position)
                .bind(duration)
                .bind(now)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            }
            history_recorded = true;
        } else {
            sqlx::query(
                "INSERT INTO listen_play_history (account_id, track_id, played_at, position_ms, duration_ms, completed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .bind(account_id)
            .bind(track.id)
            .bind(now)
            .bind(position)
            .bind(duration)
            .bind(i64::from(completed))
            .execute(&mut *tx)
            .await?;
            history_recorded = true;
            increment_play_count = completed;
        }
    }

    if increment_play_count {
        sqlx::query(
            "UPDATE listen_tracks SET play_count = play_count + 1, last_played_at = ?1 WHERE id = ?2",
        )
        .bind(now)
        .bind(track.id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    db.bump_write_epoch();
    let play_count = fetch_play_count(db, track.id).await?;
    Ok((
        ListenProgressDto {
            position_ms: position,
            duration_ms: duration,
            completed,
            updated_at: now,
        },
        history_recorded,
        play_count,
    ))
}

/// Record a completed Subsonic scrobble (`submission=true`): mark progress
/// completed and write/advance history at `played_at_ms` (defaults to now,
/// clamped to the present).
pub(crate) async fn record_scrobble(
    db: &Db,
    account_id: i64,
    track: &ListenTrackRow,
    played_at_ms: Option<i64>,
) -> AppResult<()> {
    let now = now_ms();
    let played_at = played_at_ms
        .filter(|value| *value > 0)
        .map(|value| value.min(now))
        .unwrap_or(now);
    let duration = track.duration_ms.max(0);
    let mut tx = db.library().begin().await?;
    sqlx::query(
        "INSERT INTO listen_progress (account_id, track_id, position_ms, duration_ms, completed, updated_at)
         VALUES (?1, ?2, ?3, ?4, 1, ?5)
         ON CONFLICT(account_id, track_id) DO UPDATE SET
            position_ms = excluded.position_ms,
            duration_ms = excluded.duration_ms,
            completed = 1,
            updated_at = excluded.updated_at",
    )
    .bind(account_id)
    .bind(track.id)
    .bind(duration)
    .bind(duration)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let latest = sqlx::query(
        "SELECT id, played_at, completed FROM listen_play_history
         WHERE account_id = ?1 AND track_id = ?2
           AND ABS(played_at - ?3) <= ?4
         ORDER BY played_at DESC, id DESC LIMIT 1",
    )
    .bind(account_id)
    .bind(track.id)
    .bind(played_at)
    .bind(COMPLETED_DEDUPE_MS)
    .fetch_optional(&mut *tx)
    .await?;
    let duplicate = match latest {
        Some(row) => {
            let done: i64 = row.try_get("completed")?;
            let last_id: i64 = row.try_get("id")?;
            if done != 0 {
                sqlx::query(
                    "UPDATE listen_play_history SET position_ms = ?1, duration_ms = ?2, completed = 1 WHERE id = ?3",
                )
                .bind(duration)
                .bind(duration)
                .bind(last_id)
                .execute(&mut *tx)
                .await?;
                true
            } else {
                false
            }
        }
        None => false,
    };
    if !duplicate {
        sqlx::query(
            "INSERT INTO listen_play_history (account_id, track_id, played_at, position_ms, duration_ms, completed)
             VALUES (?1, ?2, ?3, ?4, ?5, 1)",
        )
        .bind(account_id)
        .bind(track.id)
        .bind(played_at)
        .bind(duration)
        .bind(duration)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE listen_tracks SET play_count = play_count + 1, last_played_at = MAX(COALESCE(last_played_at, 0), ?1) WHERE id = ?2",
        )
        .bind(played_at)
        .bind(track.id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    db.bump_write_epoch();
    Ok(())
}

// ---------------------------------------------------------------------------
// HTTP handlers
// ---------------------------------------------------------------------------

/// `POST /api/v1/listen/tracks/{id}/progress`
///
/// Body: `{ "position_ms": 42000, "duration_ms": 180000, "completed": false }`.
/// `duration_ms` may be omitted (probed duration is used); `completed` defaults
/// to `false`.
pub async fn update_progress(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(track_id): Path<i64>,
    ApiJson(body): ApiJson<ListenProgressUpdateRequest>,
) -> AppResult<Json<ListenProgressUpdateResponse>> {
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    let (track, _library) = require_track_access(&state.db, &auth, track_id).await?;
    let (progress, history_recorded, play_count) = apply_progress(
        &state.db,
        auth.account.id,
        &track,
        ProgressInput {
            position_ms: body.position_ms,
            duration_ms: body.duration_ms,
            completed: body.completed,
        },
    )
    .await?;
    Ok(Json(ListenProgressUpdateResponse {
        progress,
        history_recorded,
        play_count,
    }))
}

/// `POST /api/v1/listen/albums/{id}/like` — idempotent album favorite toggle.
pub async fn toggle_album_like(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(album_id): Path<i64>,
    ApiJson(body): ApiJson<ListenLikeRequest>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    let (album, _library) = require_album_access(&state.db, &auth, album_id).await?;
    if body.liked {
        sqlx::query(
            "INSERT INTO listen_album_likes (account_id, album_id, created_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(account_id, album_id) DO NOTHING",
        )
        .bind(auth.account.id)
        .bind(album.id)
        .bind(now_ms())
        .execute(state.db.library())
        .await?;
    } else {
        sqlx::query("DELETE FROM listen_album_likes WHERE account_id = ?1 AND album_id = ?2")
            .bind(auth.account.id)
            .bind(album.id)
            .execute(state.db.library())
            .await?;
    }
    state.db.bump_write_epoch();
    Ok(Json(OkResponse::ok()))
}

/// `POST /api/v1/listen/tracks/{id}/like` — idempotent like/unlike toggle.
pub async fn toggle_like(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(track_id): Path<i64>,
    ApiJson(body): ApiJson<ListenLikeRequest>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    let (track, _library) = require_track_access(&state.db, &auth, track_id).await?;
    set_like(
        &state.db,
        auth.account.id,
        vundabar_types::MediaSpace::Listen,
        track.id,
        body.liked,
    )
    .await?;
    Ok(Json(OkResponse::ok()))
}

fn parse_list_cursor(raw: Option<&str>) -> AppResult<Option<(i64, i64)>> {
    match raw.map(str::trim).filter(|value| !value.is_empty()) {
        None => Ok(None),
        Some(raw) => {
            let Some(cursor) = decode_cursor(raw) else {
                return Err(AppError::validation("invalid cursor"));
            };
            let key = cursor
                .key
                .parse::<i64>()
                .map_err(|_| AppError::validation("invalid cursor"))?;
            Ok(Some((key, cursor.id)))
        }
    }
}

/// `GET /api/v1/listen/likes` — liked tracks, newest like first.
pub async fn list_likes(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> AppResult<Json<ListenTrackListDto>> {
    auth.require_scope(ApiKeyScope::ReadListen)?;
    let limit = crate::http::pagination::clamp_limit(
        query.limit,
        LISTEN_LIST_DEFAULT_LIMIT,
        LISTEN_LIST_MAX_LIMIT,
    );
    let cursor = parse_list_cursor(query.cursor.as_deref())?;
    let admin = i64::from(auth.bypasses_library_acl());
    let mut sql = String::from(
        "SELECT k.entry_id AS track_id, k.created_at AS cursor_at
         FROM likes k JOIN listen_tracks t ON t.id = k.entry_id
         WHERE k.account_id = ?1 AND k.space = 'listen'
           AND (?2 = 1 OR EXISTS (SELECT 1 FROM account_library_access a WHERE a.account_id = ?1 AND a.library_id = t.library_id))",
    );
    if cursor.is_some() {
        sql.push_str(" AND (k.created_at < ?3 OR (k.created_at = ?3 AND k.entry_id < ?4))");
    }
    sql.push_str(&format!(
        " ORDER BY k.created_at DESC, k.entry_id DESC LIMIT ?{}",
        if cursor.is_some() { 5 } else { 3 }
    ));
    let mut builder = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(auth.account.id)
        .bind(admin);
    if let Some((key, id)) = cursor {
        builder = builder.bind(key).bind(id);
    }
    let rows = builder
        .bind(i64::from(limit) + 1)
        .fetch_all(state.db.library_ro())
        .await?;
    let has_more = rows.len() > limit as usize;
    let mut ids: Vec<i64> = Vec::with_capacity(rows.len().min(limit as usize));
    let mut next_cursor = None;
    for row in rows.iter().take(limit as usize) {
        let track_id: i64 = row.try_get("track_id")?;
        let created_at: i64 = row.try_get("cursor_at")?;
        ids.push(track_id);
        next_cursor = Some(encode_cursor(&created_at.to_string(), track_id));
    }
    if !has_more {
        next_cursor = None;
    }
    let items = cards::track_cards(&state, auth.account.id, &ids).await?;
    Ok(Json(ListenTrackListDto {
        items,
        page: PageInfo {
            limit,
            next_cursor,
            total: None,
        },
    }))
}

/// `GET /api/v1/listen/history` — play history entries, newest play first.
pub async fn list_history(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> AppResult<Json<ListenHistoryListDto>> {
    auth.require_scope(ApiKeyScope::ReadListen)?;
    let limit = crate::http::pagination::clamp_limit(
        query.limit,
        LISTEN_LIST_DEFAULT_LIMIT,
        LISTEN_LIST_MAX_LIMIT,
    );
    let cursor = parse_list_cursor(query.cursor.as_deref())?;
    let admin = i64::from(auth.bypasses_library_acl());
    let mut sql = String::from(
        "SELECT h.id AS history_id, h.track_id, h.played_at, h.position_ms, h.duration_ms, h.completed
         FROM listen_play_history h JOIN listen_tracks t ON t.id = h.track_id
         WHERE h.account_id = ?1
           AND (?2 = 1 OR EXISTS (SELECT 1 FROM account_library_access a WHERE a.account_id = ?1 AND a.library_id = t.library_id))",
    );
    if cursor.is_some() {
        sql.push_str(" AND (h.played_at < ?3 OR (h.played_at = ?3 AND h.id < ?4))");
    }
    sql.push_str(&format!(
        " ORDER BY h.played_at DESC, h.id DESC LIMIT ?{}",
        if cursor.is_some() { 5 } else { 3 }
    ));
    let mut builder = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(auth.account.id)
        .bind(admin);
    if let Some((key, id)) = cursor {
        builder = builder.bind(key).bind(id);
    }
    let rows = builder
        .bind(i64::from(limit) + 1)
        .fetch_all(state.db.library_ro())
        .await?;
    let has_more = rows.len() > limit as usize;
    let mut track_ids: Vec<i64> = Vec::with_capacity(rows.len().min(limit as usize));
    let mut next_cursor = None;
    for row in rows.iter().take(limit as usize) {
        let track_id: i64 = row.try_get("track_id")?;
        let played_at: i64 = row.try_get("played_at")?;
        let history_id: i64 = row.try_get("history_id")?;
        track_ids.push(track_id);
        next_cursor = Some(encode_cursor(&played_at.to_string(), history_id));
    }
    if !has_more {
        next_cursor = None;
    }
    let mut unique: Vec<i64> = track_ids.clone();
    unique.sort_unstable();
    unique.dedup();
    let cards_by_id: HashMap<i64, vundabar_types::ListenTrackCard> =
        cards::track_cards(&state, auth.account.id, &unique)
            .await?
            .into_iter()
            .map(|card| (card.id, card))
            .collect();
    let mut items = Vec::with_capacity(track_ids.len());
    for row in rows.iter().take(limit as usize) {
        let track_id: i64 = row.try_get("track_id")?;
        let Some(track) = cards_by_id.get(&track_id).cloned() else {
            continue;
        };
        items.push(ListenHistoryItemDto {
            track,
            played_at: row.try_get("played_at")?,
            position_ms: row.try_get("position_ms")?,
            duration_ms: row.try_get("duration_ms")?,
            completed: row.try_get::<i64, _>("completed")? != 0,
        });
    }
    Ok(Json(ListenHistoryListDto {
        items,
        page: PageInfo {
            limit,
            next_cursor,
            total: None,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_threshold_uses_30s_or_60_percent() {
        assert_eq!(history_threshold_ms(180_000), 30_000);
        assert_eq!(history_threshold_ms(60_000), 30_000);
        assert_eq!(history_threshold_ms(30_000), 18_000);
        assert_eq!(history_threshold_ms(10_000), 6_000);
        assert_eq!(history_threshold_ms(0), 30_000);
    }

    #[test]
    fn normalize_clamps_position_and_rejects_negative_values() {
        let track_duration = 120_000;
        assert_eq!(
            normalize(
                ProgressInput {
                    position_ms: 500_000,
                    duration_ms: None,
                    completed: false,
                },
                track_duration
            )
            .ok(),
            Some((120_000, 120_000, false))
        );
        assert_eq!(
            normalize(
                ProgressInput {
                    position_ms: 10,
                    duration_ms: Some(0),
                    completed: false,
                },
                track_duration
            )
            .ok(),
            Some((10, 120_000, false))
        );
        assert!(
            normalize(
                ProgressInput {
                    position_ms: -1,
                    duration_ms: None,
                    completed: false,
                },
                track_duration
            )
            .is_err()
        );
        assert!(
            normalize(
                ProgressInput {
                    position_ms: 0,
                    duration_ms: Some(-5),
                    completed: false,
                },
                track_duration
            )
            .is_err()
        );
    }
}
