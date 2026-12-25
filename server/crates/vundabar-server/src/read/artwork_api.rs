//! Read artwork route: `GET /api/v1/read/artwork/{id}/{kind}` and the explicit
//! `.../artwork/work/{id}/{kind}` / `.../artwork/series/{id}/{kind}` forms.
//!
//! `kind` is `cover` or `backdrop` (anything else → 404). Artwork rows live in
//! `media.db:artwork_cache` (`space = 'read'`, `entry_kind = 'read_work' |
//! 'read_series'`); bytes are read from the cached file (falling back to the
//! recorded source path), sniffed to a raster MIME and served with a strong
//! ETag (`If-None-Match` → 304) and cache headers. SVG/HTML/unknown bytes are
//! never served (404).
//!
//! Resolution for the ambiguous `{id}` form follows the contract: resolve as a
//! work first, then as a series. Work ids and series ids collide (both start at
//! 1), so the catalog emits the explicit `/artwork/series/{id}/cover` URL for
//! series covers and `/artwork/{work_id}/cover` for works; the ambiguous form
//! remains work-then-series for compatibility. ACL is enforced through
//! `read::access` (`require_work_access` / `require_series_access`), so a
//! member without a grant receives 403, and AO3 works (`library_id = None`)
//! are visible to any authenticated reader with the `read:read` scope.

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;

use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::read::access;
use crate::read::formats::media::{self, ArtworkRow};
use crate::read::formats::response::{
    ARTWORK_CACHE, ARTWORK_VERSIONED_CACHE, binary_response, etag_for, etag_from_hash,
};
use crate::read::formats::sanitize::sniff_raster_mime;
use crate::state::AppState;

/// Routes for Read artwork (`GET /api/v1/read/artwork/{id}/{kind}`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/read/artwork/{id}/{kind}",
            get(get_artwork_ambiguous),
        )
        .route(
            "/api/v1/read/artwork/work/{id}/{kind}",
            get(get_work_artwork),
        )
        .route(
            "/api/v1/read/artwork/series/{id}/{kind}",
            get(get_series_artwork),
        )
}

fn parse_id(raw: &str) -> AppResult<i64> {
    raw.parse::<i64>()
        .map_err(|_| AppError::bad_request("invalid artwork id"))
}

fn validate_kind(kind: &str) -> AppResult<&'static str> {
    match kind {
        "cover" => Ok("cover"),
        "backdrop" => Ok("backdrop"),
        _ => Err(AppError::not_found("artwork not found")),
    }
}

/// Read artwork bytes from the cache path (preferred) or the source path.
async fn read_artwork_bytes(row: &ArtworkRow) -> Option<Vec<u8>> {
    let candidates: Vec<PathBuf> = [row.cache_path.as_str(), row.source_path.as_str()]
        .into_iter()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .collect();
    tokio::task::spawn_blocking(move || {
        for path in candidates {
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 || meta.len() > 64 * 1024 * 1024 {
                continue;
            }
            if let Ok(bytes) = std::fs::read(&path) {
                return Some(bytes);
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}

#[derive(Debug, Default, Deserialize)]
struct ArtworkQuery {
    #[serde(default)]
    v: Option<String>,
}

fn cache_policy(query: &ArtworkQuery) -> &'static str {
    if query.v.as_deref().is_some_and(|v| !v.trim().is_empty()) {
        ARTWORK_VERSIONED_CACHE
    } else {
        ARTWORK_CACHE
    }
}

/// Serve one artwork entry, or `Ok(None)` when no `artwork_cache` row exists.
async fn try_serve_artwork(
    state: &Arc<AppState>,
    entry_kind: &str,
    entry_id: i64,
    kind: &str,
    headers: &HeaderMap,
    cache_control: &str,
) -> AppResult<Option<Response>> {
    let Some(row) = media::load_artwork(&state.db, entry_kind, entry_id, kind).await? else {
        return Ok(None);
    };
    let Some(bytes) = read_artwork_bytes(&row).await else {
        return Err(AppError::not_found("artwork not found"));
    };
    // Never serve SVG/HTML/unknown bytes: require a sniffed raster magic.
    let Some(mime) = sniff_raster_mime(&bytes) else {
        return Err(AppError::not_found("artwork not found"));
    };
    let etag = if row.content_hash.len() == 64 {
        etag_from_hash(&row.content_hash)
    } else {
        etag_for(&bytes)
    };
    Ok(Some(binary_response(
        headers,
        bytes,
        mime,
        cache_control,
        Some(&etag),
    )))
}

/// `GET /api/v1/read/artwork/{id}/{kind}` — resolve as work, then series.
async fn get_artwork_ambiguous(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((raw_id, raw_kind)): Path<(String, String)>,
    Query(query): Query<ArtworkQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let id = parse_id(&raw_id)?;
    let kind = validate_kind(&raw_kind)?;
    let cache_control = cache_policy(&query);

    let mut denied: Option<AppError> = None;

    if let Ok(work) = access::load_work(&state.db, id).await {
        match access::require_work_access(&state.db, &auth, id).await {
            Ok(_) => {
                if let Some(response) =
                    try_serve_artwork(&state, "read_work", work.id, kind, &headers, cache_control)
                        .await?
                {
                    return Ok(response);
                }
                // The work exists and is readable but has no artwork; allow a
                // series with the same id to satisfy the request, otherwise 404.
                if let Ok(series) = access::load_series(&state.db, id).await
                    && access::require_series_access(&state.db, &auth, id)
                        .await
                        .is_ok()
                    && let Some(response) = try_serve_artwork(
                        &state,
                        "read_series",
                        series.id,
                        kind,
                        &headers,
                        cache_control,
                    )
                    .await?
                {
                    return Ok(response);
                }
                return Err(AppError::not_found("artwork not found"));
            }
            Err(err) => denied = Some(err),
        }
    }

    if let Ok(series) = access::load_series(&state.db, id).await {
        match access::require_series_access(&state.db, &auth, id).await {
            Ok(_) => {
                if let Some(response) = try_serve_artwork(
                    &state,
                    "read_series",
                    series.id,
                    kind,
                    &headers,
                    cache_control,
                )
                .await?
                {
                    return Ok(response);
                }
                if denied.is_none() {
                    return Err(AppError::not_found("artwork not found"));
                }
            }
            Err(err) => {
                if denied.is_none() {
                    denied = Some(err);
                }
            }
        }
    }

    match denied {
        Some(err) => Err(err),
        None => Err(AppError::not_found("artwork not found")),
    }
}

/// `GET /api/v1/read/artwork/work/{id}/{kind}`
async fn get_work_artwork(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((raw_id, raw_kind)): Path<(String, String)>,
    Query(query): Query<ArtworkQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let id = parse_id(&raw_id)?;
    let kind = validate_kind(&raw_kind)?;
    let cache_control = cache_policy(&query);
    let (work, _library) = access::require_work_access(&state.db, &auth, id).await?;
    match try_serve_artwork(&state, "read_work", work.id, kind, &headers, cache_control).await? {
        Some(response) => Ok(response),
        None => Err(AppError::not_found("artwork not found")),
    }
}

/// `GET /api/v1/read/artwork/series/{id}/{kind}`
async fn get_series_artwork(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((raw_id, raw_kind)): Path<(String, String)>,
    Query(query): Query<ArtworkQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let id = parse_id(&raw_id)?;
    let kind = validate_kind(&raw_kind)?;
    let cache_control = cache_policy(&query);
    let (series, _library) = access::require_series_access(&state.db, &auth, id).await?;
    match try_serve_artwork(
        &state,
        "read_series",
        series.id,
        kind,
        &headers,
        cache_control,
    )
    .await?
    {
        Some(response) => Ok(response),
        None => Err(AppError::not_found("artwork not found")),
    }
}
