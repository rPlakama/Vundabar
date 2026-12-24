//! `GET /api/v1/read/works/{id}/resources/{*path}` — EPUB/FB2 resource bytes.
//!
//! Resolution, MIME normalization and sanitization live in
//! [`super::epub_resources`]: SVG (even declared as
//! `image/svg+xml; charset=utf-8`) is sanitized by the XML-preserving SVG
//! sanitizer and served as `image/svg+xml; charset=utf-8`; HTML resources are
//! sanitized; script MIME types are downgraded to `text/plain`; unknown types
//! become `application/octet-stream`. Every response carries `nosniff`,
//! a strong ETag (304 on `If-None-Match`) and immutable caching. Traversal
//! (`..`/absolute paths) is rejected before any lookup.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;

use super::epub_resources::{prepare_resource, resolve_href};
use super::media;
use super::response::{IMMUTABLE_CACHE, binary_response, etag_for};
use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::read::access;
use crate::state::AppState;

/// `GET /api/v1/read/works/{id}/resources/{*path}`
pub async fn get_resource(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(params): Path<HashMap<String, String>>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let raw_id = params
        .get("id")
        .ok_or_else(|| AppError::bad_request("missing work id"))?;
    let id: i64 = raw_id
        .parse()
        .map_err(|_| AppError::bad_request("invalid work id"))?;
    let requested = params.get("path").map(String::as_str).unwrap_or("");
    let (work, _library) = access::require_work_access(&state.db, &auth, id).await?;

    let rows = media::list_resource_hrefs(&state.db, work.id).await?;
    let Some(href) = resolve_href(&rows, requested) else {
        return Err(AppError::not_found("resource not found"));
    };
    let Some((mime, bytes)) = media::load_resource(&state.db, work.id, &href).await? else {
        return Err(AppError::not_found("resource not found"));
    };
    let prepared = prepare_resource(&mime, &href, &bytes).map_err(|err| match err {
        super::epub_resources::ResourceError::InvalidSvg(detail) => AppError::new(
            vundabar_types::ErrorCode::UnsupportedMedia,
            format!("SVG resource could not be sanitized: {detail}"),
        ),
        super::epub_resources::ResourceError::Unsupported(detail) => {
            AppError::new(vundabar_types::ErrorCode::UnsupportedMedia, detail)
        }
    })?;
    let etag = etag_for(&prepared.bytes);
    Ok(binary_response(
        &headers,
        prepared.bytes,
        &prepared.content_type,
        IMMUTABLE_CACHE,
        Some(&etag),
    ))
}
