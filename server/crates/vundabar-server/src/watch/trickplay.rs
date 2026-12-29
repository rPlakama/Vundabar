//! Trickplay: low-resolution sprite sheets for timeline hover previews (W2-S7).
//!
//! * `GET  /api/v1/watch/items/{id}/trickplay` → [`TrickplayManifestDto`].
//!   When the item's library has `options.trickplay_enabled == true` and no
//!   fresh cache exists, the sheet is generated lazily (bounded `spawn_blocking`
//!   + per-media lock), so a short video is ready on the first request.
//! * `POST /api/v1/watch/items/{id}/trickplay` → force regeneration
//!   (`write:progress` + CSRF).
//! * `GET  /api/v1/watch/trickplay/{media_file_id}/{tile}` → sprite JPEG bytes
//!   (ACL via the media file's item → library; ETag; raster-only).
//! * [`spawn_library_jobs`] is the scheduled-task entry point: it queues
//!   background regenerations for stale/missing sheets with bounded
//!   concurrency (2 at a time) and publishes `JobProgress` events on the SSE
//!   bus. It returns immediately; scanning and catalog requests are never
//!   blocked.
//!
//! Sprite layout: `fps=1/interval` frames tiled `5x5` with `scale=320:-2`
//! (`tile_width=320`, `tile_height=180`), written as
//! `cache_dir/trickplay/<media_file_id>/tile_%03d.jpg` — always inside the
//! cache directory, never inside a library root. Tile `i` starts at
//! `i * interval_secs * cols * rows` seconds; frame `n` is at
//! `n * interval_secs` seconds. `count` is the number of interval frames
//! (`max(1, ceil(duration_ms / (interval_secs * 1000)))`); the tile list has
//! `ceil(count / (cols * rows))` entries.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use axum::extract::{Path as AxumPath, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::Value;
use sqlx::Row;
use vundabar_types::MediaSpace;
use vundabar_types::events::JobStatus;
use vundabar_types::watch::{TrickplayManifestDto, TrickplayTileDto};

use crate::auth::acl::LibraryRow;
use crate::auth::extractors::AuthUser;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::jobs::{JobRegistry, new_job};
use crate::state::AppState;

/// Seconds between preview frames.
pub const DEFAULT_INTERVAL_SECS: i64 = 10;
/// Sprite tile width in pixels (`scale=320:-2`).
pub const TILE_WIDTH: i32 = 320;
/// Sprite tile height in pixels (16:9 of [`TILE_WIDTH`]).
pub const TILE_HEIGHT: i32 = 180;
/// Columns per sprite sheet (`tile=5x5`).
pub const TILE_COLS: i32 = 5;
/// Rows per sprite sheet.
pub const TILE_ROWS: i32 = 5;
/// Frames covered by one sprite sheet.
pub const FRAMES_PER_TILE: i64 = TILE_COLS as i64 * TILE_ROWS as i64;
/// Environment override for the `ffmpeg` binary.
pub const FFMPEG_ENV: &str = "VUNDABAR_FFMPEG";
/// Maximum concurrent background generations per `spawn_library_jobs` call.
const MAX_CONCURRENT_JOBS: usize = 2;
/// Maximum jobs queued by one `spawn_library_jobs` call.
const MAX_JOBS_PER_CALL: usize = 32;

/// Per-media generation lock, shared by lazy generation, force regeneration and
/// background jobs so one file is never tiled twice concurrently.
fn media_lock(media_file_id: i64) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<dashmap::DashMap<i64, Arc<tokio::sync::Mutex<()>>>> = OnceLock::new();
    let locks = LOCKS.get_or_init(dashmap::DashMap::new);
    if locks.len() > 128 {
        locks.retain(|_, arc| Arc::strong_count(arc) > 1);
    }
    locks
        .entry(media_file_id)
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

/// Global concurrency cap shared by lazy GET, force POST and background jobs.
fn generation_semaphore() -> Arc<tokio::sync::Semaphore> {
    static SEM: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    Arc::clone(SEM.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_JOBS))))
}

/// Whether a library enabled trickplay (`options.trickplay_enabled == true`).
#[must_use]
pub fn trickplay_enabled(options: &Value) -> bool {
    options
        .get("trickplay_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Number of preview frames for `duration_ms` at `interval_secs` (always >= 1).
#[must_use]
pub fn frame_count(duration_ms: i64, interval_secs: i64) -> i64 {
    let interval_ms = interval_secs.max(1) * 1000;
    if duration_ms <= 0 {
        return 1;
    }
    (duration_ms + interval_ms - 1) / interval_ms
}

/// Number of sprite sheets required for `count` frames.
#[must_use]
pub fn tile_count(count: i64, cols: i32, rows: i32) -> i64 {
    let per_tile = i64::from(cols.max(1)) * i64::from(rows.max(1));
    ((count.max(1) + per_tile - 1) / per_tile).max(1)
}

/// Start timestamp of tile `index` in milliseconds.
#[must_use]
pub fn tile_start_ms(index: i64, interval_secs: i64, cols: i32, rows: i32) -> i64 {
    index * interval_secs.max(1) * i64::from(cols.max(1)) * i64::from(rows.max(1)) * 1000
}

#[derive(Debug, Clone)]
struct MediaFileRow {
    id: i64,
    fs_path: String,
    duration_ms: i64,
    probed_at: i64,
}

#[derive(Debug, Clone)]
struct TrickplayCacheRow {
    interval_secs: i64,
    tile_width: i32,
    tile_height: i32,
    cols: i32,
    rows: i32,
    count: i64,
    duration_ms: i64,
    sprite_dir: String,
    updated_at: i64,
}

async fn load_primary_media(state: &AppState, item_id: i64) -> AppResult<Option<MediaFileRow>> {
    let row = sqlx::query(
        "SELECT id, fs_path, duration_ms, probed_at FROM watch_media_files
         WHERE item_id = ?1 ORDER BY id LIMIT 1",
    )
    .bind(item_id)
    .fetch_optional(state.db.library())
    .await?;
    row.as_ref().map(media_from_row).transpose()
}

async fn load_media_by_id(state: &AppState, media_file_id: i64) -> AppResult<Option<MediaFileRow>> {
    let row = sqlx::query(
        "SELECT id, fs_path, duration_ms, probed_at FROM watch_media_files WHERE id = ?1",
    )
    .bind(media_file_id)
    .fetch_optional(state.db.library())
    .await?;
    row.as_ref().map(media_from_row).transpose()
}

fn media_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<MediaFileRow> {
    Ok(MediaFileRow {
        id: row.try_get("id")?,
        fs_path: row.try_get("fs_path")?,
        duration_ms: row.try_get("duration_ms")?,
        probed_at: row.try_get("probed_at")?,
    })
}

async fn load_cache(state: &AppState, media_file_id: i64) -> AppResult<Option<TrickplayCacheRow>> {
    let row = sqlx::query(
        "SELECT interval_secs, tile_width, tile_height, cols, rows, count,
                duration_ms, sprite_dir, updated_at
         FROM trickplay_cache WHERE media_file_id = ?1",
    )
    .bind(media_file_id)
    .fetch_optional(state.db.media())
    .await?;
    row.as_ref().map(cache_from_row).transpose()
}

fn cache_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<TrickplayCacheRow> {
    Ok(TrickplayCacheRow {
        interval_secs: row.try_get("interval_secs")?,
        tile_width: row.try_get("tile_width")?,
        tile_height: row.try_get("tile_height")?,
        cols: row.try_get("cols")?,
        rows: row.try_get("rows")?,
        count: row.try_get("count")?,
        duration_ms: row.try_get("duration_ms")?,
        sprite_dir: row.try_get("sprite_dir")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Count `tile_*.jpg` files in a sprite directory (async, non-blocking).
async fn count_tile_files(dir: &Path) -> usize {
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(_) => return 0,
    };
    let mut count = 0usize;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("tile_") && name.ends_with(".jpg") {
            count += 1;
        }
    }
    count
}

/// Whether a cache row is usable for `media` (duration matches, generated after
/// the last probe, at least one tile file exists).
async fn cache_is_fresh(cache: &TrickplayCacheRow, media: &MediaFileRow) -> bool {
    cache.duration_ms == media.duration_ms
        && cache.updated_at >= media.probed_at
        && count_tile_files(Path::new(&cache.sprite_dir)).await > 0
}

/// Load a cache row only when it is fresh for `media`.
async fn load_fresh_cache(
    state: &AppState,
    media: &MediaFileRow,
) -> AppResult<Option<TrickplayCacheRow>> {
    match load_cache(state, media.id).await? {
        Some(row) if cache_is_fresh(&row, media).await => Ok(Some(row)),
        _ => Ok(None),
    }
}

/// Generate (or regenerate) the sprite sheet for one media file. Acquires the
/// per-media lock, runs ffmpeg in `spawn_blocking`, writes
/// `media.db:trickplay_cache`, and never writes inside the library root.
async fn generate_for_media(
    state: &Arc<AppState>,
    media_file_id: i64,
    force: bool,
) -> AppResult<TrickplayCacheRow> {
    let lock = media_lock(media_file_id);
    let _guard = lock.lock().await;
    let media = load_media_by_id(state, media_file_id)
        .await?
        .ok_or_else(|| AppError::not_found("media file not found"))?;
    if !force && let Some(existing) = load_fresh_cache(state, &media).await? {
        return Ok(existing);
    }
    let _permit = generation_semaphore()
        .acquire_owned()
        .await
        .map_err(|_| AppError::internal("trickplay generation semaphore closed"))?;
    if !force && let Some(existing) = load_fresh_cache(state, &media).await? {
        return Ok(existing);
    }
    let interval_secs = DEFAULT_INTERVAL_SECS;
    let count = frame_count(media.duration_ms, interval_secs);
    let sprite_dir = state
        .config
        .cache_dir
        .join("trickplay")
        .join(media_file_id.to_string());
    let sprite_dir_for_task = sprite_dir.clone();
    let fs_path = media.fs_path.clone();
    let duration_ms = media.duration_ms;
    let generated = tokio::task::spawn_blocking(move || {
        render_tiles(&fs_path, &sprite_dir_for_task, interval_secs, duration_ms)
    })
    .await
    .map_err(|err| AppError::internal(format!("trickplay worker failed: {err}")))??;
    let now = now_ms();
    let dir_text = sprite_dir.to_string_lossy().into_owned();
    sqlx::query(
        "INSERT INTO trickplay_cache
            (media_file_id, interval_secs, tile_width, tile_height, cols, rows, count,
             duration_ms, sprite_dir, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(media_file_id) DO UPDATE SET
            interval_secs = excluded.interval_secs,
            tile_width = excluded.tile_width,
            tile_height = excluded.tile_height,
            cols = excluded.cols,
            rows = excluded.rows,
            count = excluded.count,
            duration_ms = excluded.duration_ms,
            sprite_dir = excluded.sprite_dir,
            updated_at = excluded.updated_at",
    )
    .bind(media_file_id)
    .bind(interval_secs)
    .bind(TILE_WIDTH)
    .bind(TILE_HEIGHT)
    .bind(TILE_COLS)
    .bind(TILE_ROWS)
    .bind(count)
    .bind(duration_ms)
    .bind(&dir_text)
    .bind(now)
    .execute(state.db.media())
    .await?;
    tracing::debug!(
        media_file_id,
        tiles = generated,
        "generated trickplay sprite sheet"
    );
    Ok(TrickplayCacheRow {
        interval_secs,
        tile_width: TILE_WIDTH,
        tile_height: TILE_HEIGHT,
        cols: TILE_COLS,
        rows: TILE_ROWS,
        count,
        duration_ms,
        sprite_dir: dir_text,
        updated_at: now,
    })
}

/// Run ffmpeg to tile preview frames into `sprite_dir`. Synchronous: call via
/// `spawn_blocking`. Returns the number of tile files produced.
fn render_tiles(
    fs_path: &str,
    sprite_dir: &Path,
    interval_secs: i64,
    duration_ms: i64,
) -> AppResult<usize> {
    let interval = interval_secs.max(1);
    if sprite_dir.exists() {
        std::fs::remove_dir_all(sprite_dir).map_err(|err| {
            AppError::internal(format!("could not clear trickplay cache dir: {err}"))
        })?;
    }
    std::fs::create_dir_all(sprite_dir).map_err(|err| {
        AppError::internal(format!("could not create trickplay cache dir: {err}"))
    })?;
    let program = std::env::var_os(FFMPEG_ENV)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| std::ffi::OsString::from("ffmpeg"));
    let filter = format!(
        "fps=1/{interval}:eof_action=pass,scale={TILE_WIDTH}:-2,tile={TILE_COLS}x{TILE_ROWS},format=yuvj420p"
    );
    let output_pattern = sprite_dir.join("tile_%03d.jpg");
    let mut command = std::process::Command::new(&program);
    command
        .args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(fs_path)
        .args(["-map", "0:v:0", "-an", "-sn", "-dn", "-threads", "1"]);
    if duration_ms > 0 {
        let limit_secs = (duration_ms / 1000) + 2;
        command.args(["-t", &limit_secs.to_string()]);
    }
    command
        .arg("-vf")
        .arg(&filter)
        .args(["-q:v", "5"])
        .arg(&output_pattern);
    let output = match command.output() {
        Ok(output) => output,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::internal(
                "ffmpeg is not available for trickplay generation",
            ));
        }
        Err(err) => {
            return Err(AppError::internal(format!(
                "could not run ffmpeg for trickplay: {err}"
            )));
        }
    };
    if !output.status.success() {
        let message: String = String::from_utf8_lossy(&output.stderr)
            .trim()
            .chars()
            .take(200)
            .collect();
        return Err(AppError::internal(format!(
            "trickplay generation failed: {message}"
        )));
    }
    let tiles = count_tile_files_sync(sprite_dir);
    if tiles == 0 {
        return Err(AppError::internal(
            "trickplay generation produced no sprite tiles",
        ));
    }
    Ok(tiles)
}

fn count_tile_files_sync(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("tile_") && name.ends_with(".jpg")
        })
        .count()
}

fn unavailable_manifest(item_id: i64, media_file_id: i64) -> TrickplayManifestDto {
    TrickplayManifestDto {
        item_id,
        media_file_id,
        available: false,
        generated: false,
        interval_secs: DEFAULT_INTERVAL_SECS,
        tile_width: TILE_WIDTH,
        tile_height: TILE_HEIGHT,
        cols: TILE_COLS,
        rows: TILE_ROWS,
        count: 0,
        tiles: Vec::new(),
    }
}

fn manifest_from_cache(
    item_id: i64,
    media_file_id: i64,
    cache: &TrickplayCacheRow,
    available_tiles: usize,
    generated: bool,
) -> TrickplayManifestDto {
    let cols = cache.cols.max(1);
    let rows = cache.rows.max(1);
    let count = cache.count.max(1);
    let wanted_tiles = tile_count(count, cols, rows);
    let usable = i64::try_from(available_tiles)
        .unwrap_or(0)
        .min(wanted_tiles);
    let available = usable > 0;
    let tiles = (0..usable)
        .map(|index| TrickplayTileDto {
            index,
            start_ms: tile_start_ms(index, cache.interval_secs, cols, rows),
            url: format!("/api/v1/watch/trickplay/{media_file_id}/{index}"),
        })
        .collect();
    TrickplayManifestDto {
        item_id,
        media_file_id,
        available,
        generated,
        interval_secs: cache.interval_secs,
        tile_width: cache.tile_width,
        tile_height: cache.tile_height,
        cols,
        rows,
        count,
        tiles,
    }
}

async fn build_manifest(
    state: &Arc<AppState>,
    library: &LibraryRow,
    item_id: i64,
    force: bool,
    allow_lazy: bool,
) -> AppResult<TrickplayManifestDto> {
    let Some(media) = load_primary_media(state, item_id).await? else {
        return Ok(unavailable_manifest(item_id, 0));
    };
    let mut generated = false;
    let mut cache = load_cache(state, media.id).await?;
    let fresh = match &cache {
        Some(row) => cache_is_fresh(row, &media).await,
        None => false,
    };
    let enabled = trickplay_enabled(&library.options);
    if force || (!fresh && allow_lazy && enabled) {
        match generate_for_media(state, media.id, force).await {
            Ok(row) => {
                cache = Some(row);
                generated = true;
            }
            Err(err) if force => return Err(err),
            Err(err) => {
                tracing::warn!(item_id, media_file_id = media.id, error = %err, "lazy trickplay generation failed");
                cache = None;
            }
        }
    }
    let Some(cache) = cache else {
        return Ok(unavailable_manifest(item_id, media.id));
    };
    let tiles = count_tile_files(Path::new(&cache.sprite_dir)).await;
    Ok(manifest_from_cache(
        item_id, media.id, &cache, tiles, generated,
    ))
}

/// `GET /api/v1/watch/items/{id}/trickplay`
pub async fn get_trickplay(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    AxumPath(item_id): AxumPath<i64>,
) -> AppResult<Json<TrickplayManifestDto>> {
    let (_item, library) =
        crate::watch::access::require_item_access(&state.db, &auth, item_id).await?;
    let manifest = build_manifest(&state, &library, item_id, false, true).await?;
    Ok(Json(manifest))
}

/// `POST /api/v1/watch/items/{id}/trickplay` — force regeneration.
pub async fn post_trickplay(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    AxumPath(item_id): AxumPath<i64>,
) -> AppResult<Json<TrickplayManifestDto>> {
    auth.require_csrf(&headers)?;
    auth.require_scope(vundabar_types::ApiKeyScope::WriteProgress)?;
    let (_item, library) =
        crate::watch::access::require_item_access(&state.db, &auth, item_id).await?;
    if load_primary_media(&state, item_id).await?.is_none() {
        return Err(AppError::not_found("item has no media file"));
    }
    let manifest = build_manifest(&state, &library, item_id, true, false).await?;
    Ok(Json(manifest))
}

/// `GET /api/v1/watch/trickplay/{media_file_id}/{tile}` — sprite JPEG bytes.
pub async fn get_tile(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    AxumPath((media_file_id, tile)): AxumPath<(i64, i64)>,
) -> AppResult<Response> {
    let item_id: Option<i64> =
        sqlx::query_scalar("SELECT item_id FROM watch_media_files WHERE id = ?1")
            .bind(media_file_id)
            .fetch_optional(state.db.library())
            .await?;
    let Some(item_id) = item_id else {
        return Err(AppError::not_found("trickplay tile not found"));
    };
    // ACL via the owning item → library (also enforces `read:watch`).
    let _ = crate::watch::access::require_item_access(&state.db, &auth, item_id).await?;
    let Some(cache) = load_cache(&state, media_file_id).await? else {
        return Err(AppError::not_found("trickplay tile not found"));
    };
    let tiles = tile_count(cache.count, cache.cols, cache.rows);
    if tile < 0 || tile >= tiles {
        return Err(AppError::not_found("trickplay tile not found"));
    }
    let root = state.config.cache_dir.join("trickplay");
    let path = PathBuf::from(&cache.sprite_dir).join(format!("tile_{:03}.jpg", tile + 1));
    let resolved = tokio::task::spawn_blocking(move || {
        let canonical_root = std::fs::canonicalize(&root).ok()?;
        let canonical_path = std::fs::canonicalize(&path).ok()?;
        canonical_path
            .starts_with(&canonical_root)
            .then_some(canonical_path)
    })
    .await
    .ok()
    .flatten();
    let Some(resolved) = resolved else {
        return Err(AppError::not_found("trickplay tile not found"));
    };
    let etag = format!("\"tp-{media_file_id}-{tile}-{}\"", cache.updated_at);
    if crate::http::response::etag_matches(&headers, &etag) {
        return Ok(crate::http::response::binary_response(
            &headers,
            Vec::new(),
            "image/jpeg",
            "private, max-age=3600",
            Some(&etag),
        ));
    }
    let bytes = match tokio::fs::read(&resolved).await {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::not_found("trickplay tile not found"));
        }
        Err(err) => {
            return Err(AppError::internal(format!(
                "could not read trickplay tile: {err}"
            )));
        }
    };
    let mime = vundabar_metadata::http_safe::sniff_image_mime(&bytes)
        .filter(|mime| vundabar_metadata::http_safe::is_raster_image_mime(mime))
        .ok_or_else(|| AppError::internal("cached trickplay tile is not a raster image"))?;
    Ok(crate::http::response::binary_response(
        &headers,
        bytes,
        mime,
        "private, max-age=3600",
        Some(&etag),
    ))
}

/// Candidate for a background trickplay generation.
struct JobCandidate {
    title: String,
    media_file_id: i64,
}

/// Queue background trickplay generation for a library (scheduled task hook).
/// Only libraries with `options.trickplay_enabled == true` are processed; items
/// whose primary media file already has a fresh cache row are skipped.
pub async fn spawn_library_jobs(state: &Arc<AppState>, library: &LibraryRow) -> AppResult<u32> {
    if library.space != MediaSpace::Watch || !trickplay_enabled(&library.options) {
        return Ok(0);
    }
    const SCAN_BATCH_SIZE: i64 = 256;
    let mut candidates: Vec<JobCandidate> = Vec::new();
    let mut last_item_id: i64 = 0;
    while candidates.len() < MAX_JOBS_PER_CALL {
        let rows = sqlx::query(
            "SELECT i.id AS item_id, i.title AS title, mf.id AS media_file_id,
                    mf.duration_ms AS duration_ms, mf.probed_at AS probed_at
             FROM watch_items i
             JOIN watch_media_files mf
               ON mf.id = (SELECT MIN(m2.id) FROM watch_media_files m2 WHERE m2.item_id = i.id)
             WHERE i.library_id = ?1 AND i.id > ?2 ORDER BY i.id LIMIT ?3",
        )
        .bind(library.id)
        .bind(last_item_id)
        .bind(SCAN_BATCH_SIZE)
        .fetch_all(state.db.library())
        .await?;
        if rows.is_empty() {
            break;
        }
        let mut media_ids: Vec<i64> = Vec::with_capacity(rows.len());
        for row in &rows {
            last_item_id = row.try_get("item_id")?;
            media_ids.push(row.try_get("media_file_id")?);
        }
        let sql = format!(
            "SELECT media_file_id, duration_ms, updated_at, sprite_dir \
             FROM trickplay_cache WHERE media_file_id IN ({})",
            crate::db::qmarks(media_ids.len())
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for &id in &media_ids {
            query = query.bind(id);
        }
        let cached_rows = query.fetch_all(state.db.media()).await?;
        let mut cached = HashMap::with_capacity(cached_rows.len());
        for row in &cached_rows {
            cached.insert(
                row.try_get::<i64, _>("media_file_id")?,
                (
                    row.try_get::<i64, _>("duration_ms")?,
                    row.try_get::<i64, _>("updated_at")?,
                    row.try_get::<String, _>("sprite_dir")?,
                ),
            );
        }
        for row in &rows {
            let media_file_id: i64 = row.try_get("media_file_id")?;
            let duration_ms: i64 = row.try_get("duration_ms")?;
            let probed_at: i64 = row.try_get("probed_at")?;
            let fresh = match cached.get(&media_file_id) {
                Some((d, u, dir)) => {
                    *d == duration_ms
                        && *u >= probed_at
                        && tokio::fs::try_exists(Path::new(dir).join("tile_001.jpg"))
                            .await
                            .unwrap_or(false)
                }
                None => false,
            };
            if !fresh {
                candidates.push(JobCandidate {
                    title: row.try_get("title")?,
                    media_file_id,
                });
                if candidates.len() >= MAX_JOBS_PER_CALL {
                    break;
                }
            }
        }
        if i64::try_from(rows.len()).unwrap_or(0) < SCAN_BATCH_SIZE {
            break;
        }
    }
    let queued = u32::try_from(candidates.len()).unwrap_or(u32::MAX);
    if candidates.is_empty() {
        return Ok(0);
    }

    let job_state = Arc::clone(state);
    tokio::spawn(async move {
        let semaphore = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_JOBS));
        let mut set = tokio::task::JoinSet::new();
        for candidate in candidates {
            let Ok(permit) = semaphore.clone().acquire_owned().await else {
                break;
            };
            let state = Arc::clone(&job_state);
            set.spawn(async move {
                let _permit = permit;
                let job_id = JobRegistry::new_job_id("trickplay");
                let mut job = new_job(&job_id, "trickplay", &candidate.title);
                state.jobs.upsert_job(&state.events, job.clone());
                let result = if state.jobs.is_cancelled(&job_id) {
                    Err(AppError::bad_request("cancelled"))
                } else {
                    generate_for_media(&state, candidate.media_file_id, true)
                        .await
                        .map(|_| ())
                };
                let finished_at = now_ms();
                job.done = true;
                job.finished_at = Some(finished_at);
                match result {
                    Ok(()) => {
                        job.status = JobStatus::Completed;
                        job.pct = Some(100);
                        job.message = Some("trickplay ready".to_owned());
                    }
                    Err(_) if state.jobs.is_cancelled(&job_id) => {
                        job.status = JobStatus::Cancelled;
                        job.pct = Some(100);
                        job.message = Some("cancelled".to_owned());
                    }
                    Err(err) => {
                        job.status = JobStatus::Failed;
                        job.message = Some(err.message.clone());
                    }
                }
                state.jobs.upsert_job(&state.events, job);
            });
        }
        while set.join_next().await.is_some() {}
    });
    Ok(queued)
}

/// Delete `trickplay_cache` rows (and sprite dirs under `cache_dir/trickplay`)
/// for media files that no longer exist after a scan prune.
pub async fn cleanup_stale(state: &AppState, valid_media_ids: &HashSet<i64>) -> AppResult<()> {
    let rows = sqlx::query("SELECT media_file_id, sprite_dir FROM trickplay_cache")
        .fetch_all(state.db.media())
        .await?;
    if rows.is_empty() {
        return Ok(());
    }
    let cache_root = state.config.cache_dir.join("trickplay");
    let canonical_root =
        tokio::task::spawn_blocking(move || std::fs::canonicalize(&cache_root).ok())
            .await
            .ok()
            .flatten();
    let mut stale: Vec<(i64, String)> = Vec::new();
    for row in rows {
        let media_file_id: i64 = row.try_get("media_file_id")?;
        if !valid_media_ids.contains(&media_file_id) {
            stale.push((media_file_id, row.try_get("sprite_dir")?));
        }
    }
    if stale.is_empty() {
        return Ok(());
    }
    for chunk in stale.chunks(256) {
        let sql = format!(
            "DELETE FROM trickplay_cache WHERE media_file_id IN ({})",
            crate::db::qmarks(chunk.len())
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for (media_file_id, _) in chunk {
            query = query.bind(*media_file_id);
        }
        query.execute(state.db.media()).await?;
    }
    if let Some(root) = &canonical_root {
        for (_, sprite_dir) in stale {
            if let Ok(resolved) = tokio::fs::canonicalize(&sprite_dir).await
                && resolved.starts_with(root)
            {
                let _ = tokio::fs::remove_dir_all(&resolved).await;
            }
        }
    }
    Ok(())
}

/// Trickplay routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/watch/items/{id}/trickplay",
            get(get_trickplay).post(post_trickplay),
        )
        .route(
            "/api/v1/watch/trickplay/{media_file_id}/{tile}",
            get(get_tile),
        )
}

#[cfg(test)]
#[path = "trickplay_tests.rs"]
mod tests;
