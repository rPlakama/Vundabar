//! Bookmarks and annotations CRUD. All reads require `read:read` + work ACL;
//! all mutations require `write:progress` + CSRF and operate on the caller's
//! own rows only (another account's row is reported as `404`).

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{delete, get, patch};
use axum::{Json, Router};
use sqlx::Row;
use vundabar_types::{
    AnnotationDto, ApiKeyScope, BookmarkDto, CreateAnnotationRequest, CreateBookmarkRequest,
    OkResponse, UpdateAnnotationRequest,
};

use crate::auth::extractors::AuthUser;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiJson;
use crate::read::access::require_work_access;
use crate::read::catalog_queries::{annotation_from_row, load_annotations, load_bookmarks};
use crate::state::AppState;

const MAX_LABEL_CHARS: usize = 200;
const MAX_QUOTE_CHARS: usize = 4000;
const MAX_NOTE_CHARS: usize = 4000;
const MAX_COLOR_CHARS: usize = 32;

/// Routes for bookmarks and annotations.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/read/works/{id}/bookmarks",
            get(get_bookmarks).post(create_bookmark),
        )
        .route("/api/v1/read/bookmarks/{id}", delete(delete_bookmark))
        .route(
            "/api/v1/read/works/{id}/annotations",
            get(get_annotations).post(create_annotation),
        )
        .route(
            "/api/v1/read/annotations/{id}",
            patch(update_annotation).delete(delete_annotation),
        )
}

fn normalize_pct(raw: Option<f64>) -> AppResult<f64> {
    let value = raw.unwrap_or(0.0);
    if !value.is_finite() {
        return Err(AppError::validation("pct must be a finite number"));
    }
    Ok(value.clamp(0.0, 1.0))
}

fn normalize_color(raw: Option<&str>, fallback: &str) -> AppResult<String> {
    let trimmed = raw.map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return Ok(fallback.to_owned());
    }
    if trimmed.chars().count() > MAX_COLOR_CHARS
        || !trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '#' | '-' | '_'))
    {
        return Err(AppError::validation(
            "color must be a palette role or #RRGGBB value",
        ));
    }
    Ok(trimmed.to_owned())
}

fn normalize_note(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.chars().count() > MAX_NOTE_CHARS {
        return Err(AppError::validation(format!(
            "note must be at most {MAX_NOTE_CHARS} characters"
        )));
    }
    Ok(trimmed.to_owned())
}

// ---------------------------------------------------------------------------
// Bookmarks
// ---------------------------------------------------------------------------

async fn get_bookmarks(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(work_id): Path<i64>,
) -> AppResult<Json<Vec<BookmarkDto>>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let (work, _library) = require_work_access(&state.db, &auth, work_id).await?;
    let rows = load_bookmarks(&state.db, auth.account.id, work.id).await?;
    Ok(Json(rows))
}

pub(crate) async fn create_bookmark(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(work_id): Path<i64>,
    ApiJson(body): ApiJson<CreateBookmarkRequest>,
) -> AppResult<Json<BookmarkDto>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let (work, _library) = require_work_access(&state.db, &auth, work_id).await?;
    let chapter_idx = body.chapter_idx.unwrap_or(0).max(0);
    let block_idx = body.block_idx.unwrap_or(0).max(0);
    let char_offset = body.char_offset.unwrap_or(0).max(0);
    let pct = normalize_pct(body.pct)?;
    let label = body
        .label
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .chars()
        .take(MAX_LABEL_CHARS)
        .collect::<String>();
    let created_at = now_ms();
    let result = sqlx::query(
        "INSERT INTO read_bookmarks (account_id, work_id, chapter_idx, block_idx, char_offset, pct, label, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .bind(auth.account.id)
    .bind(work.id)
    .bind(chapter_idx)
    .bind(block_idx)
    .bind(char_offset)
    .bind(pct)
    .bind(&label)
    .bind(created_at)
    .execute(state.db.library())
    .await?;
    state.db.bump_write_epoch();
    Ok(Json(BookmarkDto {
        id: result.last_insert_rowid(),
        work_id: work.id,
        chapter_idx,
        block_idx,
        char_offset,
        pct,
        label,
        created_at,
    }))
}

async fn load_owned_bookmark(
    state: &AppState,
    auth: &AuthUser,
    bookmark_id: i64,
) -> AppResult<i64> {
    let row = sqlx::query("SELECT account_id, work_id FROM read_bookmarks WHERE id = ?1")
        .bind(bookmark_id)
        .fetch_optional(state.db.library())
        .await?;
    let Some(row) = row else {
        return Err(AppError::not_found("bookmark not found"));
    };
    let account_id: i64 = row.try_get("account_id")?;
    let work_id: i64 = row.try_get("work_id")?;
    if account_id != auth.account.id {
        // Never disclose another account's bookmark.
        return Err(AppError::not_found("bookmark not found"));
    }
    // Re-check library ACL on the anchor's work.
    require_work_access(&state.db, auth, work_id).await?;
    Ok(work_id)
}

pub(crate) async fn delete_bookmark(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(bookmark_id): Path<i64>,
) -> AppResult<Json<OkResponse>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let work_id = load_owned_bookmark(&state, &auth, bookmark_id).await?;
    sqlx::query("DELETE FROM read_bookmarks WHERE id = ?1 AND account_id = ?2 AND work_id = ?3")
        .bind(bookmark_id)
        .bind(auth.account.id)
        .bind(work_id)
        .execute(state.db.library())
        .await?;
    state.db.bump_write_epoch();
    Ok(Json(OkResponse::ok()))
}

// ---------------------------------------------------------------------------
// Annotations
// ---------------------------------------------------------------------------

async fn get_annotations(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(work_id): Path<i64>,
) -> AppResult<Json<Vec<AnnotationDto>>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let (work, _library) = require_work_access(&state.db, &auth, work_id).await?;
    let rows = load_annotations(&state.db, auth.account.id, work.id).await?;
    Ok(Json(rows))
}

async fn create_annotation(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(work_id): Path<i64>,
    ApiJson(body): ApiJson<CreateAnnotationRequest>,
) -> AppResult<Json<AnnotationDto>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let (work, _library) = require_work_access(&state.db, &auth, work_id).await?;
    let chapter_idx = body.chapter_idx.unwrap_or(0).max(0);
    let start_block = body.start_block.max(0);
    let start_char = body.start_char.max(0);
    let end_block = body.end_block.max(0);
    let end_char = body.end_char.max(0);
    if end_block < start_block || (end_block == start_block && end_char < start_char) {
        return Err(AppError::validation(
            "selection end must not precede selection start",
        ));
    }
    let quote = body.quote.trim();
    if quote.chars().count() > MAX_QUOTE_CHARS {
        return Err(AppError::validation(format!(
            "quote must be at most {MAX_QUOTE_CHARS} characters"
        )));
    }
    let note = normalize_note(body.note.as_deref().unwrap_or(""))?;
    let color = normalize_color(body.color.as_deref(), "primary")?;
    let now = now_ms();
    let result = sqlx::query(
        "INSERT INTO read_annotations (account_id, work_id, chapter_idx, start_block, start_char, end_block, end_char, quote, note, color, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
    )
    .bind(auth.account.id)
    .bind(work.id)
    .bind(chapter_idx)
    .bind(start_block)
    .bind(start_char)
    .bind(end_block)
    .bind(end_char)
    .bind(quote)
    .bind(&note)
    .bind(&color)
    .bind(now)
    .execute(state.db.library())
    .await?;
    state.db.bump_write_epoch();
    Ok(Json(AnnotationDto {
        id: result.last_insert_rowid(),
        work_id: work.id,
        chapter_idx,
        start_block,
        start_char,
        end_block,
        end_char,
        quote: quote.to_owned(),
        note,
        color,
        created_at: now,
        updated_at: now,
    }))
}

async fn load_owned_annotation(
    state: &AppState,
    auth: &AuthUser,
    annotation_id: i64,
) -> AppResult<AnnotationDto> {
    let row = sqlx::query(
        "SELECT id, account_id, work_id, chapter_idx, start_block, start_char, end_block, end_char, quote, note, color, created_at, updated_at FROM read_annotations WHERE id = ?1",
    )
    .bind(annotation_id)
    .fetch_optional(state.db.library())
    .await?;
    let Some(row) = row else {
        return Err(AppError::not_found("annotation not found"));
    };
    let account_id: i64 = row.try_get("account_id")?;
    if account_id != auth.account.id {
        return Err(AppError::not_found("annotation not found"));
    }
    let work_id: i64 = row.try_get("work_id")?;
    require_work_access(&state.db, auth, work_id).await?;
    annotation_from_row(&row)
}

async fn update_annotation(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(annotation_id): Path<i64>,
    ApiJson(body): ApiJson<UpdateAnnotationRequest>,
) -> AppResult<Json<AnnotationDto>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let existing = load_owned_annotation(&state, &auth, annotation_id).await?;
    let note = match body.note.as_deref() {
        Some(raw) => normalize_note(raw)?,
        None => existing.note,
    };
    let color = match body.color.as_deref() {
        Some(raw) => normalize_color(Some(raw), &existing.color)?,
        None => existing.color,
    };
    let now = now_ms();
    sqlx::query(
        "UPDATE read_annotations SET note = ?1, color = ?2, updated_at = ?3 WHERE id = ?4 AND account_id = ?5",
    )
    .bind(&note)
    .bind(&color)
    .bind(now)
    .bind(annotation_id)
    .bind(auth.account.id)
    .execute(state.db.library())
    .await?;
    state.db.bump_write_epoch();
    Ok(Json(AnnotationDto {
        note,
        color,
        updated_at: now,
        ..existing
    }))
}

async fn delete_annotation(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(annotation_id): Path<i64>,
) -> AppResult<Json<OkResponse>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let _existing = load_owned_annotation(&state, &auth, annotation_id).await?;
    sqlx::query("DELETE FROM read_annotations WHERE id = ?1 AND account_id = ?2")
        .bind(annotation_id)
        .bind(auth.account.id)
        .execute(state.db.library())
        .await?;
    state.db.bump_write_epoch();
    Ok(Json(OkResponse::ok()))
}
