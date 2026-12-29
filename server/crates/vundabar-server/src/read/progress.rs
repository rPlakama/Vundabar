//! Read progress, likes and user lists: content-anchored progress upsert,
//! like toggles and ACL-filtered `/likes`, `/history`, `/continue` listings
//! with keyset pagination.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sqlx::Row;
use vundabar_types::{
    ApiKeyScope, LikeRequest, MediaSpace, OkResponse, PageInfo, ReadListDto, ReadProgressDto,
    ReadProgressUpdate,
};

use crate::auth::acl::accessible_library_ids;
use crate::auth::extractors::AuthUser;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::progress_sync::{ProgressSyncDecision, resolve_progress_timestamp};
use crate::read::access::require_work_access;
use crate::read::catalog_queries::{
    CONTINUE_MAX_PCT, build_cards, clamp_limit, decode_cursor, encode_cursor, placeholders,
    work_from_row,
};
use crate::state::AppState;

/// Routes for progress/likes/lists.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/read/works/{id}/progress",
            post(post_progress).delete(delete_progress),
        )
        .route("/api/v1/read/works/{id}/like", post(post_like))
        .route("/api/v1/read/likes", get(get_likes))
        .route("/api/v1/read/history", get(get_history))
        .route("/api/v1/read/continue", get(get_continue))
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ListQuery {
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    cursor: Option<String>,
}

fn validate_pct(raw: f64) -> AppResult<f64> {
    if !raw.is_finite() {
        return Err(AppError::validation("pct must be a finite number"));
    }
    Ok(raw.clamp(0.0, 1.0))
}

/// `POST /api/v1/read/works/:id/progress` — missing fields keep their previous
/// value (or the defaults for a first write); `pct` is clamped into `0..=1`.
pub(crate) async fn post_progress(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(work_id): Path<i64>,
    ApiJson(body): ApiJson<ReadProgressUpdate>,
) -> AppResult<Json<ReadProgressDto>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let (work, _library) = require_work_access(&state.db, &auth, work_id).await?;
    let account_id = auth.account.id;

    let existing = sqlx::query(
        "SELECT chapter_idx, block_idx, char_offset, pct, page_idx, updated_at
         FROM read_progress WHERE account_id = ?1 AND work_id = ?2",
    )
    .bind(account_id)
    .bind(work.id)
    .fetch_optional(state.db.library())
    .await?
    .map(|row| -> AppResult<ReadProgressDto> {
        Ok(ReadProgressDto {
            work_id: work.id,
            chapter_idx: row.try_get("chapter_idx")?,
            block_idx: row.try_get("block_idx")?,
            char_offset: row.try_get("char_offset")?,
            pct: row.try_get("pct")?,
            page_idx: row.try_get("page_idx")?,
            updated_at: row.try_get("updated_at")?,
        })
    })
    .transpose()?;
    let force_reset = body.force_reset.unwrap_or(false);
    let server_now = now_ms();
    let updated_at = match resolve_progress_timestamp(
        body.client_updated_at,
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
    let (mut chapter_idx, mut block_idx, mut char_offset, mut pct, mut page_idx) = match existing {
        Some(prev) => (
            prev.chapter_idx,
            prev.block_idx,
            prev.char_offset,
            prev.pct,
            prev.page_idx,
        ),
        None => (0, 0, 0, 0.0, 0),
    };
    if let Some(value) = body.chapter_idx {
        chapter_idx = value.max(0);
    }
    if let Some(value) = body.block_idx {
        block_idx = value.max(0);
    }
    if let Some(value) = body.char_offset {
        char_offset = value.max(0);
    }
    if let Some(value) = body.page_idx {
        page_idx = value.max(0);
    }
    if let Some(value) = body.pct {
        pct = validate_pct(value)?;
    }
    let pct = pct.clamp(0.0, 1.0);
    let res = sqlx::query(
        "INSERT INTO read_progress (account_id, work_id, chapter_idx, block_idx, char_offset, pct, page_idx, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(account_id, work_id) DO UPDATE SET
            chapter_idx = excluded.chapter_idx,
            block_idx = excluded.block_idx,
            char_offset = excluded.char_offset,
            pct = excluded.pct,
            page_idx = excluded.page_idx,
            updated_at = excluded.updated_at
         WHERE ?9 = 1 OR excluded.updated_at >= read_progress.updated_at",
    )
    .bind(account_id)
    .bind(work.id)
    .bind(chapter_idx)
    .bind(block_idx)
    .bind(char_offset)
    .bind(pct)
    .bind(page_idx)
    .bind(updated_at)
    .bind(i64::from(force_reset))
    .execute(state.db.library())
    .await?;
    if res.rows_affected() == 0
        && let Some(row) = sqlx::query(
            "SELECT chapter_idx, block_idx, char_offset, pct, page_idx, updated_at
             FROM read_progress WHERE account_id = ?1 AND work_id = ?2",
        )
        .bind(account_id)
        .bind(work.id)
        .fetch_optional(state.db.library())
        .await?
    {
        return Ok(Json(ReadProgressDto {
            work_id: work.id,
            chapter_idx: row.try_get("chapter_idx")?,
            block_idx: row.try_get("block_idx")?,
            char_offset: row.try_get("char_offset")?,
            pct: row.try_get("pct")?,
            page_idx: row.try_get("page_idx")?,
            updated_at: row.try_get("updated_at")?,
        }));
    }
    state.db.bump_write_epoch();
    Ok(Json(ReadProgressDto {
        work_id: work.id,
        chapter_idx,
        block_idx,
        char_offset,
        pct,
        page_idx,
        updated_at,
    }))
}

/// `DELETE /api/v1/read/works/:id/progress` — clears the caller's reading
/// progress row for the work (marks unread / removes from Continue & History).
async fn delete_progress(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(work_id): Path<i64>,
) -> AppResult<Json<OkResponse>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let (work, _library) = require_work_access(&state.db, &auth, work_id).await?;
    sqlx::query("DELETE FROM read_progress WHERE account_id = ?1 AND work_id = ?2")
        .bind(auth.account.id)
        .bind(work.id)
        .execute(state.db.library())
        .await?;
    state.db.bump_write_epoch();
    Ok(Json(OkResponse::ok()))
}

/// `POST /api/v1/read/works/:id/like` — idempotent like/unlike toggle.
pub(crate) async fn post_like(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(work_id): Path<i64>,
    ApiJson(body): ApiJson<LikeRequest>,
) -> AppResult<Json<OkResponse>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let (work, _library) = require_work_access(&state.db, &auth, work_id).await?;
    let account_id = auth.account.id;
    if body.liked {
        sqlx::query(
            "INSERT OR IGNORE INTO likes (account_id, space, entry_id, created_at) VALUES (?1, 'read', ?2, ?3)",
        )
        .bind(account_id)
        .bind(work.id)
        .bind(now_ms())
        .execute(state.db.library())
        .await?;
    } else {
        sqlx::query("DELETE FROM likes WHERE account_id = ?1 AND space = 'read' AND entry_id = ?2")
            .bind(account_id)
            .bind(work.id)
            .execute(state.db.library())
            .await?;
    }
    state.db.bump_write_epoch();
    Ok(Json(OkResponse::ok()))
}

#[derive(Debug, Clone, Copy)]
enum ListKind {
    Likes,
    History,
    Continue,
}

pub(crate) async fn get_likes(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> AppResult<Json<ReadListDto>> {
    list_handler(&state, &auth, query, ListKind::Likes).await
}

pub(crate) async fn get_history(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> AppResult<Json<ReadListDto>> {
    list_handler(&state, &auth, query, ListKind::History).await
}

pub(crate) async fn get_continue(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> AppResult<Json<ReadListDto>> {
    list_handler(&state, &auth, query, ListKind::Continue).await
}

async fn list_handler(
    state: &AppState,
    auth: &AuthUser,
    query: ListQuery,
    kind: ListKind,
) -> AppResult<Json<ReadListDto>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let limit = clamp_limit(query.limit, 24);
    let library_ids = accessible_library_ids(&state.db, auth, MediaSpace::Read).await?;
    let cursor = match query.cursor.as_deref().filter(|raw| !raw.trim().is_empty()) {
        Some(raw) => Some(decode_cursor(raw)?),
        None => None,
    };
    let (rows, next_cursor) = query_list_page(
        &state.db,
        auth.account.id,
        &library_ids,
        kind,
        cursor,
        limit,
    )
    .await?;
    let works = build_cards(&state.db, auth.account.id, &rows).await?;
    let page = PageInfo {
        limit,
        next_cursor,
        total: None,
    };
    Ok(Json(ReadListDto { works, page }))
}

async fn query_list_page(
    db: &Db,
    account_id: i64,
    library_ids: &[i64],
    kind: ListKind,
    cursor: Option<(serde_json::Value, i64)>,
    limit: u32,
) -> AppResult<(Vec<crate::read::access::ReadWorkRow>, Option<String>)> {
    let (from, where_clause, cursor_expr) = match kind {
        ListKind::Likes => (
            "FROM likes l JOIN read_works w ON w.id = l.entry_id",
            "l.account_id = ?1 AND l.space = 'read'",
            "l.created_at",
        ),
        ListKind::History => (
            "FROM read_progress p JOIN read_works w ON w.id = p.work_id",
            "p.account_id = ?1 AND p.pct > 0.0",
            "p.updated_at",
        ),
        ListKind::Continue => (
            "FROM read_progress p JOIN read_works w ON w.id = p.work_id",
            "p.account_id = ?1 AND p.pct > 0.0 AND p.pct < ?2",
            "p.updated_at",
        ),
    };
    let mut sql = format!("SELECT w.*, {cursor_expr} AS sort_ts {from} WHERE {where_clause}");
    let mut next_index = match kind {
        ListKind::Continue => 3usize,
        ListKind::Likes | ListKind::History => 2usize,
    };
    if library_ids.is_empty() {
        sql.push_str(" AND w.library_id IS NULL");
    } else {
        sql.push_str(&format!(
            " AND (w.library_id IS NULL OR w.library_id IN ({}))",
            placeholders(next_index, library_ids.len())
        ));
        next_index += library_ids.len();
    }
    if cursor.is_some() {
        sql.push_str(&format!(
            " AND ({cursor_expr}, w.id) < (?{next_index}, ?{})",
            next_index + 1
        ));
        next_index += 2;
    }
    sql.push_str(&format!(
        " ORDER BY {cursor_expr} DESC, w.id DESC LIMIT ?{next_index}"
    ));

    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(account_id);
    if matches!(kind, ListKind::Continue) {
        query = query.bind(CONTINUE_MAX_PCT);
    }
    for library_id in library_ids {
        query = query.bind(*library_id);
    }
    if let Some((key, id)) = &cursor {
        query = query.bind(key.as_i64().unwrap_or(0)).bind(*id);
    }
    query = query.bind(i64::from(limit) + 1);

    let fetched = query.fetch_all(db.library()).await?;
    let has_more = fetched.len() > limit as usize;
    let take = limit as usize;
    let mut rows = Vec::with_capacity(take);
    let mut last_ts: Option<i64> = None;
    for row in fetched.iter().take(take) {
        rows.push(work_from_row(row)?);
        last_ts = Some(row.try_get("sort_ts")?);
    }
    let next_cursor = if has_more {
        match (rows.last(), last_ts) {
            (Some(last), Some(ts)) => Some(encode_cursor(serde_json::json!(ts), last.id)),
            _ => None,
        }
    } else {
        None
    };
    Ok((rows, next_cursor))
}
