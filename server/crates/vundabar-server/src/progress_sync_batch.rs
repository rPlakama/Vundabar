//! Batched bidirectional LZ4-compressed progress sync endpoint
//! (`POST /api/v1/sync/progress`).
//!
//! Replaces N serial single-item POSTs with one HTTP round-trip:
//! - Accepts either LZ4 size-prepended JSON (`application/vnd.vundabar.lz4`)
//!   matching `lz4_flex::compress_prepend_size` or plain JSON fallback.
//! - Resolves library ACLs and existing progress rows using batched `IN (...)`
//!   queries (zero N+1) and commits all accepted mutations in a single SQLite
//!   transaction on `library.db` (one `bump_write_epoch()`).
//! - Optionally pulls ACL-filtered progress updates newer than `pull_since_ms`
//!   in the same round-trip.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use sqlx::{Row, Sqlite, Transaction};
use vundabar_types::{
    ApiKeyScope, ErrorCode, MediaSpace, ReadProgressDto, SYNC_DEFAULT_PULL_LIMIT,
    SYNC_LZ4_CONTENT_TYPE, SYNC_MAX_BATCH_ENTRIES, SYNC_MAX_COMPRESSED_BYTES,
    SYNC_MAX_DECOMPRESSED_BYTES, SYNC_MAX_PULL_LIMIT, SyncEntryStatus, SyncProgressRequest,
    SyncProgressResponse, SyncReadEntry, SyncReadItem, SyncReadOutcome, SyncWatchEntry,
    SyncWatchItem, SyncWatchOutcome, WatchProgressDto,
};

use crate::auth::acl::{AuthContext, accessible_library_ids, is_library_allowed};
use crate::auth::extractors::AuthUser;
use crate::db::{now_ms, placeholders};
use crate::error::{AppError, AppResult};
use crate::http::extract::clamp_limit;
use crate::progress_sync::{
    ProgressSyncDecision, normalize_watch_position, resolve_progress_timestamp,
};
use crate::state::AppState;

/// Offload LZ4 compression/decompression to `spawn_blocking` above this size
/// so Tokio async workers stay responsive under load.
const BLOCKING_CODEC_THRESHOLD: usize = 16 * 1024;
/// Offload combined JSON serialization + LZ4 compression to `spawn_blocking`
/// once the response reaches this entry count.
const BLOCKING_ENTRIES_THRESHOLD: usize = 64;

/// Mount `POST /api/v1/sync/progress`.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/sync/progress", post(sync_progress))
        .layer(axum::extract::DefaultBodyLimit::disable())
}

fn header_contains_lz4(headers: &HeaderMap, name: header::HeaderName) -> bool {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|raw| raw.to_ascii_lowercase().contains(SYNC_LZ4_CONTENT_TYPE))
}

fn content_type_is_json_or_empty(headers: &HeaderMap) -> bool {
    let Some(raw) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    else {
        return true;
    };
    let ct = raw
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    ct.is_empty() || ct == "application/json"
}

/// Safely decompress an LZ4 size-prepended payload with strict size caps
/// checked *before* allocating the output buffer.
pub fn decompress_lz4_capped(input: &[u8], max_output_bytes: usize) -> Result<Vec<u8>, AppError> {
    if input.len() < 4 {
        return Err(AppError::validation("truncated lz4 sync payload"));
    }
    let declared = u32::from_le_bytes([input[0], input[1], input[2], input[3]]) as usize;
    if declared > max_output_bytes {
        return Err(AppError::new(
            ErrorCode::PayloadTooLarge,
            "decompressed sync payload exceeds limit",
        ));
    }
    lz4_flex::decompress_size_prepended(input)
        .map_err(|_| AppError::validation("corrupt lz4 sync payload"))
}

async fn decode_request(headers: &HeaderMap, body: Bytes) -> AppResult<SyncProgressRequest> {
    if header_contains_lz4(headers, header::CONTENT_TYPE) {
        if body.len() > SYNC_MAX_COMPRESSED_BYTES {
            return Err(AppError::new(
                ErrorCode::PayloadTooLarge,
                "compressed sync payload exceeds limit",
            ));
        }
        if body.len() >= BLOCKING_CODEC_THRESHOLD {
            tokio::task::spawn_blocking(move || {
                let raw_json = decompress_lz4_capped(&body, SYNC_MAX_DECOMPRESSED_BYTES)?;
                serde_json::from_slice(&raw_json)
                    .map_err(|e| AppError::validation(format!("invalid sync request JSON: {e}")))
            })
            .await
            .map_err(|_| AppError::internal("sync decompression task failed"))?
        } else {
            let raw_json = decompress_lz4_capped(&body, SYNC_MAX_DECOMPRESSED_BYTES)?;
            serde_json::from_slice(&raw_json)
                .map_err(|e| AppError::validation(format!("invalid sync request JSON: {e}")))
        }
    } else if content_type_is_json_or_empty(headers) {
        if body.len() > SYNC_MAX_DECOMPRESSED_BYTES {
            return Err(AppError::new(
                ErrorCode::PayloadTooLarge,
                "sync payload exceeds limit",
            ));
        }
        if body.len() >= BLOCKING_CODEC_THRESHOLD {
            tokio::task::spawn_blocking(move || {
                serde_json::from_slice(&body)
                    .map_err(|e| AppError::validation(format!("invalid sync request JSON: {e}")))
            })
            .await
            .map_err(|_| AppError::internal("sync request decode task failed"))?
        } else {
            serde_json::from_slice(&body)
                .map_err(|e| AppError::validation(format!("invalid sync request JSON: {e}")))
        }
    } else {
        Err(AppError::new(
            ErrorCode::UnsupportedMedia,
            "unsupported sync content type",
        ))
    }
}

fn encode_payload_sync(
    payload: &SyncProgressResponse,
    want_lz4: bool,
) -> AppResult<(&'static str, Vec<u8>)> {
    let json_bytes = serde_json::to_vec(payload)?;
    if want_lz4 {
        Ok((
            SYNC_LZ4_CONTENT_TYPE,
            lz4_flex::compress_prepend_size(&json_bytes),
        ))
    } else {
        Ok(("application/json; charset=utf-8", json_bytes))
    }
}

async fn encode_response(
    headers: &HeaderMap,
    payload: SyncProgressResponse,
) -> AppResult<Response> {
    let want_lz4 = header_contains_lz4(headers, header::ACCEPT);
    let total_entries = payload.watch.len()
        + payload.read.len()
        + payload.pulled_watch.len()
        + payload.pulled_read.len();
    let (content_type, body) = if total_entries >= BLOCKING_ENTRIES_THRESHOLD {
        tokio::task::spawn_blocking(move || encode_payload_sync(&payload, want_lz4))
            .await
            .map_err(|_| AppError::internal("sync encode task failed"))??
    } else {
        let json_bytes = serde_json::to_vec(&payload)?;
        if want_lz4 {
            let compressed = if json_bytes.len() >= BLOCKING_CODEC_THRESHOLD {
                tokio::task::spawn_blocking(move || lz4_flex::compress_prepend_size(&json_bytes))
                    .await
                    .map_err(|_| AppError::internal("sync compression task failed"))?
            } else {
                lz4_flex::compress_prepend_size(&json_bytes)
            };
            (SYNC_LZ4_CONTENT_TYPE, compressed)
        } else {
            ("application/json; charset=utf-8", json_bytes)
        }
    };
    let mut response = (StatusCode::OK, body).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    Ok(response)
}

/// `POST /api/v1/sync/progress`
pub async fn sync_progress(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::WriteProgress)?;

    let req = decode_request(&headers, body).await?;
    if req.watch.len() > SYNC_MAX_BATCH_ENTRIES || req.read.len() > SYNC_MAX_BATCH_ENTRIES {
        return Err(AppError::validation(format!(
            "sync batch exceeds {SYNC_MAX_BATCH_ENTRIES} entries per space"
        )));
    }

    let can_watch = auth.has_scope(ApiKeyScope::ReadWatch);
    let can_read = auth.has_scope(ApiKeyScope::ReadRead);
    let watch_libs = if can_watch && (!req.watch.is_empty() || req.pull_since_ms.is_some()) {
        accessible_library_ids(&state.db, &auth, MediaSpace::Watch).await?
    } else {
        Vec::new()
    };
    let read_libs = if can_read && (!req.read.is_empty() || req.pull_since_ms.is_some()) {
        accessible_library_ids(&state.db, &auth, MediaSpace::Read).await?
    } else {
        Vec::new()
    };

    let server_now = now_ms();
    let has_writes = !req.watch.is_empty() || !req.read.is_empty();
    let mut tx = if has_writes {
        state.db.library().begin_with("BEGIN IMMEDIATE").await?
    } else {
        state.db.library().begin().await?
    };
    let mut wrote_any = false;

    let (watch_outcomes, watch_wrote) = if req.watch.is_empty() {
        (Vec::new(), false)
    } else {
        apply_watch_batch(
            &mut tx,
            &auth,
            can_watch,
            &watch_libs,
            &req.watch,
            server_now,
        )
        .await?
    };
    wrote_any |= watch_wrote;

    let (read_outcomes, read_wrote) = if req.read.is_empty() {
        (Vec::new(), false)
    } else {
        apply_read_batch(&mut tx, &auth, can_read, &read_libs, &req.read, server_now).await?
    };
    wrote_any |= read_wrote;

    let (pulled_watch, pulled_read) = match req.pull_since_ms {
        Some(since_ms) => {
            let limit = i64::from(clamp_limit(
                req.pull_limit,
                SYNC_DEFAULT_PULL_LIMIT,
                SYNC_MAX_PULL_LIMIT,
            ));
            let pw = if can_watch {
                pull_watch_since(&mut tx, &auth, &watch_libs, since_ms, limit).await?
            } else {
                Vec::new()
            };
            let pr = if can_read {
                pull_read_since(&mut tx, &auth, &read_libs, since_ms, limit).await?
            } else {
                Vec::new()
            };
            (pw, pr)
        }
        None => (Vec::new(), Vec::new()),
    };

    tx.commit().await?;
    if wrote_any {
        state.db.bump_write_epoch();
    }

    let response = SyncProgressResponse {
        server_time_ms: server_now,
        watch: watch_outcomes,
        read: read_outcomes,
        pulled_watch,
        pulled_read,
    };
    encode_response(&headers, response).await
}

fn unique_ids<I: IntoIterator<Item = i64>>(ids: I) -> Vec<i64> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        if seen.insert(id) {
            out.push(id);
        }
    }
    out
}

async fn apply_watch_batch(
    tx: &mut Transaction<'_, Sqlite>,
    auth: &AuthContext,
    can_watch: bool,
    granted_libs: &[i64],
    entries: &[SyncWatchEntry],
    server_now: i64,
) -> AppResult<(Vec<SyncWatchOutcome>, bool)> {
    if !can_watch {
        let outcomes = entries
            .iter()
            .map(|e| SyncWatchOutcome {
                item_id: e.item_id,
                status: SyncEntryStatus::Forbidden,
                progress: None,
            })
            .collect();
        return Ok((outcomes, false));
    }

    let ids = unique_ids(entries.iter().map(|e| e.item_id));
    let ph = placeholders(1, ids.len());

    let item_sql =
        format!("SELECT id, library_id, duration_ms FROM watch_items WHERE id IN ({ph})");
    let mut item_q = sqlx::query(sqlx::AssertSqlSafe(item_sql));
    for id in &ids {
        item_q = item_q.bind(*id);
    }
    let mut items: HashMap<i64, (i64, i64)> = HashMap::new();
    for row in item_q.fetch_all(&mut **tx).await? {
        items.insert(
            row.try_get("id")?,
            (row.try_get("library_id")?, row.try_get("duration_ms")?),
        );
    }

    let prog_ph = placeholders(2, ids.len());
    let prog_sql = format!(
        "SELECT item_id, position_ms, duration_ms, watched, updated_at
         FROM watch_progress WHERE account_id = ?1 AND item_id IN ({prog_ph})"
    );
    let mut prog_q = sqlx::query(sqlx::AssertSqlSafe(prog_sql)).bind(auth.account.id);
    for id in &ids {
        prog_q = prog_q.bind(*id);
    }
    let mut existing: HashMap<i64, WatchProgressDto> = HashMap::new();
    for row in prog_q.fetch_all(&mut **tx).await? {
        existing.insert(
            row.try_get("item_id")?,
            WatchProgressDto {
                position_ms: row.try_get("position_ms")?,
                duration_ms: row.try_get("duration_ms")?,
                watched: row.try_get::<i64, _>("watched")? != 0,
                updated_at: row.try_get("updated_at")?,
            },
        );
    }

    let mut outcomes = Vec::with_capacity(entries.len());
    let mut wrote_any = false;
    for entry in entries {
        let Some(&(library_id, item_duration)) = items.get(&entry.item_id) else {
            outcomes.push(SyncWatchOutcome {
                item_id: entry.item_id,
                status: SyncEntryStatus::NotFound,
                progress: None,
            });
            continue;
        };
        if !is_library_allowed(auth, library_id, granted_libs) {
            outcomes.push(SyncWatchOutcome {
                item_id: entry.item_id,
                status: SyncEntryStatus::Forbidden,
                progress: None,
            });
            continue;
        }
        let force_reset = entry.update.force_reset.unwrap_or(false);
        let prev = existing.get(&entry.item_id);
        let updated_at = match resolve_progress_timestamp(
            entry.update.client_updated_at,
            force_reset,
            prev.map(|p| p.updated_at),
            server_now,
        ) {
            ProgressSyncDecision::KeepServer => {
                outcomes.push(SyncWatchOutcome {
                    item_id: entry.item_id,
                    status: SyncEntryStatus::KeptServer,
                    progress: prev.cloned(),
                });
                continue;
            }
            ProgressSyncDecision::Accept { updated_at } => updated_at,
        };
        let (position_ms, duration_ms, watched) = normalize_watch_position(
            entry.update.position_ms,
            entry.update.duration_ms,
            item_duration,
            entry.update.watched,
        );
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
        .bind(auth.account.id)
        .bind(entry.item_id)
        .bind(position_ms)
        .bind(duration_ms)
        .bind(i64::from(watched))
        .bind(updated_at)
        .bind(i64::from(force_reset))
        .execute(&mut **tx)
        .await?;
        let dto = WatchProgressDto {
            position_ms,
            duration_ms,
            watched,
            updated_at,
        };
        if res.rows_affected() > 0 {
            wrote_any = true;
            existing.insert(entry.item_id, dto.clone());
            outcomes.push(SyncWatchOutcome {
                item_id: entry.item_id,
                status: SyncEntryStatus::Accepted,
                progress: Some(dto),
            });
        } else {
            outcomes.push(SyncWatchOutcome {
                item_id: entry.item_id,
                status: SyncEntryStatus::KeptServer,
                progress: prev.cloned(),
            });
        }
    }
    Ok((outcomes, wrote_any))
}

async fn apply_read_batch(
    tx: &mut Transaction<'_, Sqlite>,
    auth: &AuthContext,
    can_read: bool,
    granted_libs: &[i64],
    entries: &[SyncReadEntry],
    server_now: i64,
) -> AppResult<(Vec<SyncReadOutcome>, bool)> {
    if !can_read {
        let outcomes = entries
            .iter()
            .map(|e| SyncReadOutcome {
                work_id: e.work_id,
                status: SyncEntryStatus::Forbidden,
                progress: None,
            })
            .collect();
        return Ok((outcomes, false));
    }

    let ids = unique_ids(entries.iter().map(|e| e.work_id));
    let ph = placeholders(1, ids.len());

    let work_sql = format!("SELECT id, library_id FROM read_works WHERE id IN ({ph})");
    let mut work_q = sqlx::query(sqlx::AssertSqlSafe(work_sql));
    for id in &ids {
        work_q = work_q.bind(*id);
    }
    let mut works: HashMap<i64, Option<i64>> = HashMap::new();
    for row in work_q.fetch_all(&mut **tx).await? {
        works.insert(row.try_get("id")?, row.try_get("library_id")?);
    }

    let prog_ph = placeholders(2, ids.len());
    let prog_sql = format!(
        "SELECT work_id, chapter_idx, block_idx, char_offset, pct, page_idx, updated_at
         FROM read_progress WHERE account_id = ?1 AND work_id IN ({prog_ph})"
    );
    let mut prog_q = sqlx::query(sqlx::AssertSqlSafe(prog_sql)).bind(auth.account.id);
    for id in &ids {
        prog_q = prog_q.bind(*id);
    }
    let mut existing: HashMap<i64, ReadProgressDto> = HashMap::new();
    for row in prog_q.fetch_all(&mut **tx).await? {
        let work_id: i64 = row.try_get("work_id")?;
        existing.insert(
            work_id,
            ReadProgressDto {
                work_id,
                chapter_idx: row.try_get("chapter_idx")?,
                block_idx: row.try_get("block_idx")?,
                char_offset: row.try_get("char_offset")?,
                pct: row.try_get("pct")?,
                page_idx: row.try_get("page_idx")?,
                updated_at: row.try_get("updated_at")?,
            },
        );
    }

    let mut outcomes = Vec::with_capacity(entries.len());
    let mut wrote_any = false;
    for entry in entries {
        let Some(&library_opt) = works.get(&entry.work_id) else {
            outcomes.push(SyncReadOutcome {
                work_id: entry.work_id,
                status: SyncEntryStatus::NotFound,
                progress: None,
            });
            continue;
        };
        if let Some(library_id) = library_opt
            && !is_library_allowed(auth, library_id, granted_libs)
        {
            outcomes.push(SyncReadOutcome {
                work_id: entry.work_id,
                status: SyncEntryStatus::Forbidden,
                progress: None,
            });
            continue;
        }
        let body = &entry.update;
        if let Some(raw_pct) = body.pct
            && !raw_pct.is_finite()
        {
            outcomes.push(SyncReadOutcome {
                work_id: entry.work_id,
                status: SyncEntryStatus::Invalid,
                progress: None,
            });
            continue;
        }
        let force_reset = body.force_reset.unwrap_or(false);
        let prev = existing.get(&entry.work_id);
        let updated_at = match resolve_progress_timestamp(
            body.client_updated_at,
            force_reset,
            prev.map(|p| p.updated_at),
            server_now,
        ) {
            ProgressSyncDecision::KeepServer => {
                outcomes.push(SyncReadOutcome {
                    work_id: entry.work_id,
                    status: SyncEntryStatus::KeptServer,
                    progress: prev.cloned(),
                });
                continue;
            }
            ProgressSyncDecision::Accept { updated_at } => updated_at,
        };
        let (mut chapter_idx, mut block_idx, mut char_offset, mut pct, mut page_idx) = match prev {
            Some(p) => (p.chapter_idx, p.block_idx, p.char_offset, p.pct, p.page_idx),
            None => (0, 0, 0, 0.0, 0),
        };
        if let Some(v) = body.chapter_idx {
            chapter_idx = v.max(0);
        }
        if let Some(v) = body.block_idx {
            block_idx = v.max(0);
        }
        if let Some(v) = body.char_offset {
            char_offset = v.max(0);
        }
        if let Some(v) = body.page_idx {
            page_idx = v.max(0);
        }
        if let Some(v) = body.pct {
            pct = v.clamp(0.0, 1.0);
        }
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
        .bind(auth.account.id)
        .bind(entry.work_id)
        .bind(chapter_idx)
        .bind(block_idx)
        .bind(char_offset)
        .bind(pct)
        .bind(page_idx)
        .bind(updated_at)
        .bind(i64::from(force_reset))
        .execute(&mut **tx)
        .await?;
        let dto = ReadProgressDto {
            work_id: entry.work_id,
            chapter_idx,
            block_idx,
            char_offset,
            pct,
            page_idx,
            updated_at,
        };
        if res.rows_affected() > 0 {
            wrote_any = true;
            existing.insert(entry.work_id, dto.clone());
            outcomes.push(SyncReadOutcome {
                work_id: entry.work_id,
                status: SyncEntryStatus::Accepted,
                progress: Some(dto),
            });
        } else {
            outcomes.push(SyncReadOutcome {
                work_id: entry.work_id,
                status: SyncEntryStatus::KeptServer,
                progress: prev.cloned(),
            });
        }
    }
    Ok((outcomes, wrote_any))
}

async fn pull_watch_since(
    tx: &mut Transaction<'_, Sqlite>,
    auth: &AuthContext,
    granted_libs: &[i64],
    since_ms: i64,
    limit: i64,
) -> AppResult<Vec<SyncWatchItem>> {
    if !auth.bypasses_library_acl() && granted_libs.is_empty() {
        return Ok(Vec::new());
    }
    let rows = if auth.bypasses_library_acl() {
        sqlx::query(
            "SELECT wp.item_id, wp.position_ms, wp.duration_ms, wp.watched, wp.updated_at
             FROM watch_progress wp
             JOIN watch_items wi ON wi.id = wp.item_id
             WHERE wp.account_id = ?1 AND wp.updated_at > ?2
             ORDER BY wp.updated_at ASC, wp.item_id ASC
             LIMIT ?3",
        )
        .bind(auth.account.id)
        .bind(since_ms)
        .bind(limit)
        .fetch_all(&mut **tx)
        .await?
    } else {
        let ph = placeholders(4, granted_libs.len());
        let sql = format!(
            "SELECT wp.item_id, wp.position_ms, wp.duration_ms, wp.watched, wp.updated_at
             FROM watch_progress wp
             JOIN watch_items wi ON wi.id = wp.item_id
             WHERE wp.account_id = ?1 AND wp.updated_at > ?2 AND wi.library_id IN ({ph})
             ORDER BY wp.updated_at ASC, wp.item_id ASC
             LIMIT ?3"
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(auth.account.id)
            .bind(since_ms)
            .bind(limit);
        for lib_id in granted_libs {
            q = q.bind(*lib_id);
        }
        q.fetch_all(&mut **tx).await?
    };
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(SyncWatchItem {
            item_id: row.try_get("item_id")?,
            progress: WatchProgressDto {
                position_ms: row.try_get("position_ms")?,
                duration_ms: row.try_get("duration_ms")?,
                watched: row.try_get::<i64, _>("watched")? != 0,
                updated_at: row.try_get("updated_at")?,
            },
        });
    }
    Ok(out)
}

async fn pull_read_since(
    tx: &mut Transaction<'_, Sqlite>,
    auth: &AuthContext,
    granted_libs: &[i64],
    since_ms: i64,
    limit: i64,
) -> AppResult<Vec<SyncReadItem>> {
    let rows = if auth.bypasses_library_acl() {
        sqlx::query(
            "SELECT rp.work_id, rp.chapter_idx, rp.block_idx, rp.char_offset, rp.pct, rp.page_idx, rp.updated_at
             FROM read_progress rp
             JOIN read_works rw ON rw.id = rp.work_id
             WHERE rp.account_id = ?1 AND rp.updated_at > ?2
             ORDER BY rp.updated_at ASC, rp.work_id ASC
             LIMIT ?3",
        )
        .bind(auth.account.id)
        .bind(since_ms)
        .bind(limit)
        .fetch_all(&mut **tx)
        .await?
    } else if granted_libs.is_empty() {
        sqlx::query(
            "SELECT rp.work_id, rp.chapter_idx, rp.block_idx, rp.char_offset, rp.pct, rp.page_idx, rp.updated_at
             FROM read_progress rp
             JOIN read_works rw ON rw.id = rp.work_id
             WHERE rp.account_id = ?1 AND rp.updated_at > ?2 AND rw.library_id IS NULL
             ORDER BY rp.updated_at ASC, rp.work_id ASC
             LIMIT ?3",
        )
        .bind(auth.account.id)
        .bind(since_ms)
        .bind(limit)
        .fetch_all(&mut **tx)
        .await?
    } else {
        let ph = placeholders(4, granted_libs.len());
        let sql = format!(
            "SELECT rp.work_id, rp.chapter_idx, rp.block_idx, rp.char_offset, rp.pct, rp.page_idx, rp.updated_at
             FROM read_progress rp
             JOIN read_works rw ON rw.id = rp.work_id
             WHERE rp.account_id = ?1 AND rp.updated_at > ?2 AND (rw.library_id IS NULL OR rw.library_id IN ({ph}))
             ORDER BY rp.updated_at ASC, rp.work_id ASC
             LIMIT ?3"
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(auth.account.id)
            .bind(since_ms)
            .bind(limit);
        for lib_id in granted_libs {
            q = q.bind(*lib_id);
        }
        q.fetch_all(&mut **tx).await?
    };
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let work_id: i64 = row.try_get("work_id")?;
        out.push(SyncReadItem {
            work_id,
            progress: ReadProgressDto {
                work_id,
                chapter_idx: row.try_get("chapter_idx")?,
                block_idx: row.try_get("block_idx")?,
                char_offset: row.try_get("char_offset")?,
                pct: row.try_get("pct")?,
                page_idx: row.try_get("page_idx")?,
                updated_at: row.try_get("updated_at")?,
            },
        });
    }
    Ok(out)
}

#[cfg(test)]
#[path = "progress_sync_batch_tests.rs"]
mod tests;
