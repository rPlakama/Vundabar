//! Direct HTTP byte-range streaming of the original media file.
//!
//! Serves the library file as-is (never copied, never written) with
//! `Accept-Ranges: bytes`, single-range `206 Partial Content`, `416` with
//! `Content-Range: bytes */total` for unsatisfiable/invalid ranges and
//! header-only `HEAD` responses. `GET` opens the file once and extracts
//! metadata via `fstat` before selecting buffered vs `RWF_DONTCACHE` streaming.

use std::path::Path as FsPath;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;
use vundabar_bridge_proto::resolve_flexible_byte_range;
use vundabar_bridge_proto::validation::ResolvedByteRange;

use crate::auth::extractors::authenticate_optional;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::access::load_authorized_media_file;

use super::codec::direct_content_type;
use super::media::parse_id_i64;
use super::playback_trace::PlaybackTrace;
use super::stream_io::{self, ReadHint};

#[derive(Debug, Default, Deserialize)]
struct DirectStreamQuery {
    ticket: Option<String>,
}

/// Direct stream route (mounted under `/api/v1`). Axum routes `HEAD` to this
/// `GET` handler; the handler omits the body when the method is `HEAD`.
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/v1/watch/stream/direct/{media_file_id}",
        get(stream_direct),
    )
}

fn content_length_header(length: u64) -> AppResult<HeaderValue> {
    HeaderValue::from_str(&length.to_string())
        .map_err(|_| AppError::internal("invalid content length"))
}

pub(crate) fn weak_etag(total: u64, mtime_ms: Option<i64>) -> Option<HeaderValue> {
    let ms = mtime_ms.unwrap_or(0);
    HeaderValue::from_str(&format!("W/\"{total}-{ms}\"")).ok()
}

fn if_range_matches(headers: &HeaderMap, etag: Option<&HeaderValue>) -> bool {
    let Some(if_range) = headers
        .get(header::IF_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return true;
    };
    let Some(current) = etag.and_then(|v| v.to_str().ok()) else {
        return false;
    };
    if_range == current || if_range.trim_start_matches("W/") == current.trim_start_matches("W/")
}

fn apply_media_headers(
    response: &mut Response,
    content_type: &'static str,
    content_length: u64,
    disposition: &HeaderValue,
    etag: Option<&HeaderValue>,
) -> AppResult<()> {
    let length = content_length_header(content_length)?;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(header::CONTENT_DISPOSITION, disposition.clone());
    headers.insert(header::CONTENT_LENGTH, length);
    if let Some(tag) = etag {
        headers.insert(header::ETAG, tag.clone());
    }
    Ok(())
}

fn range_not_satisfiable(total: u64) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
    let content_range = HeaderValue::from_str(&format!("bytes */{total}"))
        .unwrap_or_else(|_| HeaderValue::from_static("bytes */0"));
    let headers = response.headers_mut();
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(header::CONTENT_RANGE, content_range);
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("0"));
    response
}

fn build_media_response(
    body: Body,
    status: StatusCode,
    content_type: &'static str,
    length: u64,
    disposition: &HeaderValue,
    etag: Option<&HeaderValue>,
    content_range: Option<&str>,
) -> AppResult<Response> {
    let mut response = Response::new(body);
    *response.status_mut() = status;
    apply_media_headers(&mut response, content_type, length, disposition, etag)?;
    if let Some(cr) = content_range {
        let value =
            HeaderValue::from_str(cr).map_err(|_| AppError::internal("invalid content range"))?;
        response.headers_mut().insert(header::CONTENT_RANGE, value);
    }
    Ok(response)
}

fn resolve_range_headers(
    headers: &HeaderMap,
    total: u64,
    etag: Option<&HeaderValue>,
) -> Option<Result<ResolvedByteRange, ()>> {
    let raw = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())?;
    if !if_range_matches(headers, etag) {
        return None;
    }
    Some(resolve_flexible_byte_range(raw, total).map_err(|_| ()))
}

fn map_media_io_error(err: std::io::Error, op: &'static str) -> AppError {
    if err.kind() == std::io::ErrorKind::NotFound {
        AppError::not_found("media file is not available")
    } else {
        tracing::error!(error = %err, "{op}");
        AppError::internal("media file is not readable")
    }
}

/// Shared resumable byte-range file streamer with weak `ETag` + `If-Range`
/// and optional playback phase tracing.
pub(crate) async fn serve_media_file_traced(
    path: &FsPath,
    content_type: &'static str,
    disposition: HeaderValue,
    method: Method,
    headers: &HeaderMap,
    trace: Option<&PlaybackTrace>,
) -> AppResult<Response> {
    if method == Method::HEAD {
        let meta = match tokio::fs::metadata(path).await {
            Ok(meta) if meta.is_file() => meta,
            Ok(_) => return Err(AppError::not_found("media file is not available")),
            Err(err) => return Err(map_media_io_error(err, "stat media file")),
        };
        let total = meta.len();
        let etag = weak_etag(total, crate::db::file_mtime_ms(&meta));
        if let Some(t) = trace {
            t.mark("open");
        }
        let resp = match resolve_range_headers(headers, total, etag.as_ref()) {
            Some(Err(())) => range_not_satisfiable(total),
            Some(Ok(resolved)) => build_media_response(
                Body::empty(),
                StatusCode::PARTIAL_CONTENT,
                content_type,
                resolved.length,
                &disposition,
                etag.as_ref(),
                resolved.content_range.as_deref(),
            )?,
            None => build_media_response(
                Body::empty(),
                StatusCode::OK,
                content_type,
                total,
                &disposition,
                etag.as_ref(),
                None,
            )?,
        };
        if let Some(t) = trace {
            t.mark("headers");
        }
        return Ok(resp);
    }

    let opened = stream_io::open_media_readonly(
        path.to_path_buf(),
        0,
        0,
        ReadHint::Sequential { start: 0, len: 0 },
    )
    .await
    .map_err(|err| map_media_io_error(err, "open media file"))?;
    let total = opened.len;
    let etag = weak_etag(total, opened.mtime_ms);
    if let Some(t) = trace {
        t.mark("open");
    }
    let resp = match resolve_range_headers(headers, total, etag.as_ref()) {
        Some(Err(())) => range_not_satisfiable(total),
        Some(Ok(resolved)) => {
            let hint = stream_io::classify_range_hint(resolved.start, resolved.length, total);
            let body =
                stream_io::stream_opened_range(opened, resolved.start, resolved.length, hint);
            build_media_response(
                body,
                StatusCode::PARTIAL_CONTENT,
                content_type,
                resolved.length,
                &disposition,
                etag.as_ref(),
                resolved.content_range.as_deref(),
            )?
        }
        None => {
            let hint = ReadHint::Sequential {
                start: 0,
                len: total,
            };
            let body = stream_io::stream_opened_range(opened, 0, total, hint);
            build_media_response(
                body,
                StatusCode::OK,
                content_type,
                total,
                &disposition,
                etag.as_ref(),
                None,
            )?
        }
    };
    if let Some(t) = trace {
        t.mark("headers");
    }
    Ok(resp)
}

/// Shared resumable byte-range file streamer with weak `ETag` + `If-Range`.
pub(crate) async fn serve_media_file(
    path: &FsPath,
    content_type: &'static str,
    disposition: HeaderValue,
    method: Method,
    headers: &HeaderMap,
) -> AppResult<Response> {
    serve_media_file_traced(path, content_type, disposition, method, headers, None).await
}

/// GET|HEAD `/api/v1/watch/stream/direct/{media_file_id}` — direct byte-range
/// streaming of the original file.
///
/// When a valid short-TTL HMAC `?ticket=...` hits the bounded metadata cache,
/// streaming bypasses SQLite completely. Missing, expired, revoked, or evicted
/// tickets fall back fail-closed to full auth + single-JOIN ACL verification.
async fn stream_direct(
    State(state): State<Arc<AppState>>,
    method: Method,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
    Query(query): Query<DirectStreamQuery>,
) -> AppResult<Response> {
    let trace = PlaybackTrace::from_env("direct");
    let media_file_id = parse_id_i64(&raw_id, "media file")?;
    let ticket_meta = query
        .ticket
        .as_deref()
        .and_then(|token| {
            state
                .playback_tickets
                .verify(&state.db, token, media_file_id)
        })
        .and_then(|verified| verified.meta);
    let (fs_path, container, ticket_hit) = if let Some(meta) = ticket_meta {
        trace.mark("ticket_hit");
        (meta.fs_path, meta.container, true)
    } else {
        let Some(auth) = authenticate_optional(&headers, &state).await? else {
            return Err(AppError::unauthorized("authentication required"));
        };
        trace.mark("auth");
        let media = load_authorized_media_file(&state.db, &auth, media_file_id).await?;
        trace.mark("db");
        (media.fs_path, media.container, false)
    };
    let content_type = direct_content_type(&container);
    let response = serve_media_file_traced(
        FsPath::new(&fs_path),
        content_type,
        HeaderValue::from_static("inline"),
        method,
        &headers,
        Some(&trace),
    )
    .await?;
    trace.finish(&format!(
        "media_file_id={media_file_id} ticket_hit={ticket_hit} status={}",
        response.status().as_u16()
    ));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_ranges_resolve() {
        let ok = |raw: &str, total: u64| {
            resolve_flexible_byte_range(raw, total)
                .ok()
                .map(|r| (r.start, r.start + r.length - 1))
        };
        assert_eq!(ok("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(ok("bytes=500-", 1000), Some((500, 999)));
        assert_eq!(ok("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(ok("bytes=-5000", 1000), Some((0, 999)));
        assert_eq!(ok("bytes=900-5000", 1000), Some((900, 999)));
        assert_eq!(ok("BYTES=0-0", 1000), Some((0, 0)));
    }

    #[test]
    fn invalid_ranges_are_unsatisfiable() {
        for raw in [
            "bytes=1000-",
            "bytes=500-100",
            "bytes=abc",
            "bytes=0-1,2-3",
            "items=0-1",
            "bytes=-0",
        ] {
            assert!(resolve_flexible_byte_range(raw, 1000).is_err(), "{raw}");
        }
        assert!(resolve_flexible_byte_range("bytes=0-", 0).is_err());
    }
}
