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

use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;

use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::read::access::{self, ReadWorkRow};
use crate::read::formats::media;
use crate::read::formats::page_manifest;
use crate::read::formats::response::{
    ARTWORK_CACHE, ARTWORK_VERSIONED_CACHE, binary_response, etag_for, etag_from_hash, etag_matches,
};
use crate::read::formats::sanitize::{is_raster_mime, sniff_raster_mime};
use crate::state::AppState;
use vundabar_types::ReaderKind;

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

use crate::http::response::read_confined_artwork_bytes;

fn parse_id(raw: &str) -> AppResult<i64> {
    crate::http::extract::parse_id_i64(raw, "artwork")
}

fn validate_kind(kind: &str) -> AppResult<&'static str> {
    match kind {
        "cover" => Ok("cover"),
        "backdrop" => Ok("backdrop"),
        _ => Err(AppError::not_found("artwork not found")),
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ArtworkQuery {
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
/// Paths are canonicalized and confined to `cache_dir/artwork` or the work's
/// library root (when present).
async fn try_serve_artwork(
    state: &Arc<AppState>,
    entry_kind: &str,
    entry_id: i64,
    kind: &str,
    library_root: Option<&std::path::Path>,
    headers: &HeaderMap,
    cache_control: &str,
) -> AppResult<Option<Response>> {
    let Some(row) = media::load_artwork(&state.db, entry_kind, entry_id, kind).await? else {
        return Ok(None);
    };
    if row.content_hash.len() == 64 && is_raster_mime(&row.mime_type) {
        let etag = etag_from_hash(&row.content_hash);
        if etag_matches(headers, &etag) {
            return Ok(Some(binary_response(
                headers,
                Vec::new(),
                &row.mime_type,
                cache_control,
                Some(&etag),
            )));
        }
    }
    let Some(bytes) = read_confined_artwork_bytes(
        &state.config.cache_dir,
        &row.cache_path,
        &row.source_path,
        library_root,
        64 * 1024 * 1024,
    )
    .await
    else {
        return Ok(None);
    };
    // Never serve SVG/HTML/unknown bytes: require a sniffed raster magic.
    let Some(mime) = sniff_raster_mime(&bytes) else {
        return Ok(None);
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

/// Serve page 0 as a cover fallback for fixed-page works whose cached artwork
/// row is missing or stale (e.g. archive `source_path` is not a raw image).
async fn try_serve_fixed_page_cover(
    state: &Arc<AppState>,
    auth: &AuthUser,
    work: &ReadWorkRow,
    kind: &str,
    headers: &HeaderMap,
) -> Option<Response> {
    if kind != "cover" || work.reader_kind() != ReaderKind::FixedPage {
        return None;
    }
    page_manifest::get_page(
        State(Arc::clone(state)),
        auth.clone(),
        Path((work.id, 0)),
        headers.clone(),
    )
    .await
    .ok()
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
            Ok((_work, library)) => {
                let lib_root = library.as_ref().map(|l| std::path::Path::new(&l.root_path));
                if let Some(response) = try_serve_artwork(
                    &state,
                    "read_work",
                    work.id,
                    kind,
                    lib_root,
                    &headers,
                    cache_control,
                )
                .await?
                {
                    return Ok(response);
                }
                if let Some(response) =
                    try_serve_fixed_page_cover(&state, &auth, &work, kind, &headers).await
                {
                    return Ok(response);
                }
                // The work exists and is readable but has no artwork; allow a
                // series with the same id to satisfy the request, otherwise 404.
                if let Ok(series) = access::load_series(&state.db, id).await
                    && let Ok((_s, s_lib)) =
                        access::require_series_access(&state.db, &auth, id).await
                    && let Some(response) = try_serve_artwork(
                        &state,
                        "read_series",
                        series.id,
                        kind,
                        Some(std::path::Path::new(&s_lib.root_path)),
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
            Ok((_s, s_lib)) => {
                if let Some(response) = try_serve_artwork(
                    &state,
                    "read_series",
                    series.id,
                    kind,
                    Some(std::path::Path::new(&s_lib.root_path)),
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
pub(crate) async fn get_work_artwork(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((raw_id, raw_kind)): Path<(String, String)>,
    Query(query): Query<ArtworkQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let id = parse_id(&raw_id)?;
    let kind = validate_kind(&raw_kind)?;
    let cache_control = cache_policy(&query);
    let (work, library) = access::require_work_access(&state.db, &auth, id).await?;
    let lib_root = library.as_ref().map(|l| std::path::Path::new(&l.root_path));
    match try_serve_artwork(
        &state,
        "read_work",
        work.id,
        kind,
        lib_root,
        &headers,
        cache_control,
    )
    .await?
    {
        Some(response) => Ok(response),
        None => match try_serve_fixed_page_cover(&state, &auth, &work, kind, &headers).await {
            Some(response) => Ok(response),
            None => Err(AppError::not_found("artwork not found")),
        },
    }
}

/// `GET /api/v1/read/artwork/series/{id}/{kind}`
pub(crate) async fn get_series_artwork(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((raw_id, raw_kind)): Path<(String, String)>,
    Query(query): Query<ArtworkQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let id = parse_id(&raw_id)?;
    let kind = validate_kind(&raw_kind)?;
    let cache_control = cache_policy(&query);
    let (series, library) = access::require_series_access(&state.db, &auth, id).await?;
    match try_serve_artwork(
        &state,
        "read_series",
        series.id,
        kind,
        Some(std::path::Path::new(&library.root_path)),
        &headers,
        cache_control,
    )
    .await?
    {
        Some(response) => Ok(response),
        None => Err(AppError::not_found("artwork not found")),
    }
}
