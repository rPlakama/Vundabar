//! Watch artwork endpoint: `GET /api/v1/watch/artwork/{id}/{kind}`.
//!
//! `id` resolves an item first, then a series. An item without its own artwork
//! falls back to its series artwork. Responses are ACL-checked, served only
//! for raster artwork (never SVG, sniffed from the actual bytes), and carry an
//! `ETag` (`If-None-Match` → `304`) plus a private cache policy.

use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;
use sqlx::Row;
use vundabar_metadata::artwork::ArtworkKind;
use vundabar_metadata::http_safe::{is_raster_image_mime, sniff_image_mime};
use vundabar_types::ErrorCode;

use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::access::{load_item, load_series, require_watch_library_access};
use crate::watch::artwork_store::{ITEM_KIND, SERIES_KIND};

/// Artwork routes (mounted under `/api/v1`).
///
/// * `/api/v1/watch/artwork/{id}/{kind}` resolves an item first, then a series
///   (an item without own artwork falls back to its series). This is the URL
///   returned for item cards.
/// * `/api/v1/watch/artwork/series/{id}/{kind}` addresses a series explicitly
///   (used by series/season summaries) so a series can never be shadowed by an
///   item that happens to share its numeric id.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/watch/artwork/series/{id}/{kind}",
            get(get_series_artwork),
        )
        .route("/api/v1/watch/artwork/{id}/{kind}", get(get_artwork))
}

fn static_raster_mime(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "image/jpeg" | "image/jpg" => Some("image/jpeg"),
        "image/png" => Some("image/png"),
        "image/webp" => Some("image/webp"),
        "image/gif" => Some("image/gif"),
        "image/avif" => Some("image/avif"),
        _ => None,
    }
}

struct ArtworkRow {
    cache_path: String,
    source_path: String,
    content_hash: String,
    mime_type: String,
}

async fn load_artwork_row(
    state: &AppState,
    entry_kind: &str,
    entry_id: i64,
    kind: ArtworkKind,
) -> AppResult<Option<ArtworkRow>> {
    let row = sqlx::query(
        "SELECT cache_path, source_path, content_hash, mime_type FROM artwork_cache
         WHERE space = 'watch' AND entry_kind = ?1 AND entry_id = ?2 AND kind = ?3",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .bind(kind.as_str())
    .fetch_optional(state.db.media())
    .await?;
    match row {
        Some(row) => Ok(Some(ArtworkRow {
            cache_path: row.try_get("cache_path")?,
            source_path: row.try_get("source_path")?,
            content_hash: row.try_get("content_hash")?,
            mime_type: row.try_get("mime_type")?,
        })),
        None => Ok(None),
    }
}

/// Read the cached bytes; verify cache paths stay under `cache_dir/artwork` and
/// source paths stay inside the resolved library root.
async fn read_artwork_bytes(
    state: &AppState,
    row: &ArtworkRow,
    library_root: &FsPath,
) -> Option<Vec<u8>> {
    if !row.cache_path.is_empty() {
        let cache_root = state.config.cache_dir.join("artwork");
        let root = tokio::task::spawn_blocking(move || std::fs::canonicalize(cache_root).ok())
            .await
            .ok()
            .flatten();
        let candidate = PathBuf::from(&row.cache_path);
        let resolved = tokio::task::spawn_blocking(move || std::fs::canonicalize(candidate).ok())
            .await
            .ok()
            .flatten();
        if let (Some(root), Some(resolved)) = (root, resolved)
            && resolved.starts_with(&root)
            && let Ok(bytes) = tokio::fs::read(&resolved).await
        {
            return Some(bytes);
        }
    }
    if !row.source_path.is_empty() {
        let library_root = library_root.to_path_buf();
        let candidate = PathBuf::from(&row.source_path);
        let resolved = tokio::task::spawn_blocking(move || {
            let root = std::fs::canonicalize(&library_root).ok()?;
            let file = std::fs::canonicalize(&candidate).ok()?;
            file.starts_with(&root).then_some(file)
        })
        .await
        .ok()
        .flatten();
        if let Some(resolved) = resolved
            && let Ok(bytes) = tokio::fs::read(&resolved).await
        {
            return Some(bytes);
        }
    }
    None
}

fn etag_matches(headers: &HeaderMap, hash: &str) -> bool {
    let Some(value) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    for candidate in value.split(',') {
        let token = candidate.trim().trim_start_matches("W/").trim_matches('"');
        if token == "*" || token == hash {
            return true;
        }
    }
    false
}

#[derive(Debug, Default, Deserialize)]
pub struct ArtworkQuery {
    #[serde(default)]
    pub v: Option<String>,
}

fn artwork_cache_control(query: &ArtworkQuery) -> &'static str {
    if query.v.as_deref().is_some_and(|v| !v.trim().is_empty()) {
        "private, max-age=86400, immutable"
    } else {
        "private, no-cache"
    }
}

fn artwork_response(
    status: StatusCode,
    bytes: Option<Vec<u8>>,
    mime: &'static str,
    hash: &str,
    cache_control: &'static str,
) -> Response {
    let mut response = Response::new(match bytes {
        Some(bytes) => axum::body::Body::from(bytes),
        None => axum::body::Body::empty(),
    });
    *response.status_mut() = status;
    let headers = response.headers_mut();
    if status == StatusCode::OK {
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    }
    if let Ok(etag) = HeaderValue::from_str(&format!("\"{hash}\"")) {
        headers.insert(header::ETAG, etag);
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    response
}

/// `GET /api/v1/watch/artwork/{id}/{kind}` (`poster|backdrop|logo|thumb`).
pub async fn get_artwork(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((id, kind_raw)): Path<(i64, String)>,
    Query(query): Query<ArtworkQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let Some(kind) = ArtworkKind::parse(&kind_raw) else {
        return Err(AppError::not_found("artwork not found"));
    };
    let cache_control = artwork_cache_control(&query);
    // Resolve the entry: item first, then series. Access checks happen before
    // any artwork row is read so a missing vs. forbidden resource cannot leak.
    let (entry_kind, entry_id, series_fallback, library_root) = match load_item(&state.db, id).await
    {
        Ok(item) => {
            let library = require_watch_library_access(&state.db, &auth, item.library_id).await?;
            (
                ITEM_KIND,
                item.id,
                item.series_id,
                PathBuf::from(&library.root_path),
            )
        }
        Err(err) if err.code == ErrorCode::NotFound => {
            let series = load_series(&state.db, id).await?;
            let library = require_watch_library_access(&state.db, &auth, series.library_id).await?;
            (
                SERIES_KIND,
                series.id,
                None,
                PathBuf::from(&library.root_path),
            )
        }
        Err(err) => return Err(err),
    };
    respond_with_artwork(
        &state,
        entry_kind,
        entry_id,
        series_fallback,
        &library_root,
        kind,
        &headers,
        cache_control,
    )
    .await
}

/// `GET /api/v1/watch/artwork/series/{id}/{kind}` — unambiguous series artwork.
pub async fn get_series_artwork(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((id, kind_raw)): Path<(i64, String)>,
    Query(query): Query<ArtworkQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let Some(kind) = ArtworkKind::parse(&kind_raw) else {
        return Err(AppError::not_found("artwork not found"));
    };
    let cache_control = artwork_cache_control(&query);
    let series = load_series(&state.db, id).await?;
    let library = require_watch_library_access(&state.db, &auth, series.library_id).await?;
    let library_root = PathBuf::from(&library.root_path);
    respond_with_artwork(
        &state,
        SERIES_KIND,
        series.id,
        None,
        &library_root,
        kind,
        &headers,
        cache_control,
    )
    .await
}

#[allow(
    clippy::too_many_arguments,
    reason = "shared artwork response assembly"
)]
async fn respond_with_artwork(
    state: &Arc<AppState>,
    entry_kind: &'static str,
    entry_id: i64,
    series_fallback: Option<i64>,
    library_root: &FsPath,
    kind: ArtworkKind,
    headers: &HeaderMap,
    cache_control: &'static str,
) -> AppResult<Response> {
    let mut row = load_artwork_row(state, entry_kind, entry_id, kind).await?;
    if row.is_none()
        && entry_kind == ITEM_KIND
        && let Some(series_id) = series_fallback
    {
        row = load_artwork_row(state, SERIES_KIND, series_id, kind).await?;
    }
    let Some(row) = row else {
        return Err(AppError::not_found("artwork not found"));
    };
    if !row.content_hash.is_empty()
        && let Some(mime) = static_raster_mime(&row.mime_type)
        && etag_matches(headers, &row.content_hash)
    {
        return Ok(artwork_response(
            StatusCode::NOT_MODIFIED,
            None,
            mime,
            &row.content_hash,
            cache_control,
        ));
    }
    let Some(bytes) = read_artwork_bytes(state, &row, library_root).await else {
        return Err(AppError::not_found("artwork not found"));
    };
    // Never serve SVG or anything that is not a raster image, regardless of
    // what the cache row claims.
    let Some(mime) = sniff_image_mime(&bytes).filter(|mime| is_raster_image_mime(mime)) else {
        return Err(AppError::not_found("artwork not found"));
    };
    let hash = vundabar_metadata::artwork::sha256_hex(&bytes);
    if etag_matches(headers, &hash) {
        return Ok(artwork_response(
            StatusCode::NOT_MODIFIED,
            None,
            mime,
            &hash,
            cache_control,
        ));
    }
    Ok(artwork_response(
        StatusCode::OK,
        Some(bytes),
        mime,
        &hash,
        cache_control,
    ))
}
