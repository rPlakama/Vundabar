//! Direct HTTP byte-range streaming of the original media file.
//!
//! Serves the library file as-is (never copied, never written) with
//! `Accept-Ranges: bytes`, single-range `206 Partial Content`, `416` with
//! `Content-Range: bytes */total` for unsatisfiable/invalid ranges and
//! header-only `HEAD` responses. File I/O is entirely async (`tokio::fs` +
//! `ReaderStream`) so the Tokio runtime is never blocked.

use std::path::Path as FsPath;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};
use tokio_util::io::ReaderStream;
use vundabar_types::ApiKeyScope;

use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::access::require_item_access;

use super::codec::direct_content_type;
use super::media::{self, parse_id_i64};

/// Direct stream route (mounted under `/api/v1`). Axum routes `HEAD` to this
/// `GET` handler; the handler omits the body when the method is `HEAD`.
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/v1/watch/stream/direct/{media_file_id}",
        get(stream_direct),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RangeOutcome {
    Full,
    Partial { start: u64, end: u64 },
    Unsatisfiable,
}

/// Parse a single `Range: bytes=...` spec against a known file size.
/// `start-`, `-suffix` and `start-end` are accepted; multi-range and malformed
/// specs are unsatisfiable per this single-range server.
fn parse_range(raw: &str, total: u64) -> RangeOutcome {
    let Some((unit, spec)) = raw.trim().split_once('=') else {
        return RangeOutcome::Unsatisfiable;
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return RangeOutcome::Unsatisfiable;
    }
    let spec = spec.trim();
    if spec.is_empty() || spec.contains(',') {
        return RangeOutcome::Unsatisfiable;
    }
    let Some((first, last)) = spec.split_once('-') else {
        return RangeOutcome::Unsatisfiable;
    };
    let first = first.trim();
    let last = last.trim();
    if first.is_empty() {
        let Ok(suffix) = last.parse::<u64>() else {
            return RangeOutcome::Unsatisfiable;
        };
        if suffix == 0 || total == 0 {
            return RangeOutcome::Unsatisfiable;
        }
        return RangeOutcome::Partial {
            start: total.saturating_sub(suffix),
            end: total - 1,
        };
    }
    let Ok(start) = first.parse::<u64>() else {
        return RangeOutcome::Unsatisfiable;
    };
    if total == 0 || start >= total {
        return RangeOutcome::Unsatisfiable;
    }
    let end = if last.is_empty() {
        total - 1
    } else {
        let Ok(last) = last.parse::<u64>() else {
            return RangeOutcome::Unsatisfiable;
        };
        if last < start {
            return RangeOutcome::Unsatisfiable;
        }
        last.min(total - 1)
    };
    RangeOutcome::Partial { start, end }
}

fn content_length_header(length: u64) -> AppResult<HeaderValue> {
    HeaderValue::from_str(&length.to_string())
        .map_err(|_| AppError::internal("invalid content length"))
}

fn apply_media_headers(
    response: &mut Response,
    content_type: &'static str,
    content_length: u64,
) -> AppResult<()> {
    let length = content_length_header(content_length)?;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline"),
    );
    headers.insert(header::CONTENT_LENGTH, length);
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

async fn open_media(path: &FsPath) -> AppResult<tokio::fs::File> {
    match tokio::fs::File::open(path).await {
        Ok(file) => Ok(file),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(AppError::not_found("media file is not available"))
        }
        Err(err) => {
            tracing::error!(error = %err, "open media file");
            Err(AppError::internal("media file is not readable"))
        }
    }
}

async fn full_response(
    path: &FsPath,
    total: u64,
    content_type: &'static str,
    head: bool,
) -> AppResult<Response> {
    let body = if head {
        Body::empty()
    } else {
        let file = open_media(path).await?;
        Body::from_stream(ReaderStream::new(file))
    };
    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::OK;
    apply_media_headers(&mut response, content_type, total)?;
    Ok(response)
}

async fn partial_response(
    path: &FsPath,
    total: u64,
    start: u64,
    end: u64,
    content_type: &'static str,
    head: bool,
) -> AppResult<Response> {
    let length = end - start + 1;
    let body = if head {
        Body::empty()
    } else {
        let mut file = open_media(path).await?;
        file.seek(std::io::SeekFrom::Start(start)).await?;
        Body::from_stream(ReaderStream::new(file.take(length)))
    };
    let content_range = HeaderValue::from_str(&format!("bytes {start}-{end}/{total}"))
        .map_err(|_| AppError::internal("invalid content range"))?;
    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::PARTIAL_CONTENT;
    apply_media_headers(&mut response, content_type, length)?;
    response
        .headers_mut()
        .insert(header::CONTENT_RANGE, content_range);
    Ok(response)
}

/// GET|HEAD `/api/v1/watch/stream/direct/{media_file_id}` — direct byte-range
/// streaming of the original file after ACL checks.
async fn stream_direct(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    method: Method,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> AppResult<Response> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let media_file_id = parse_id_i64(&raw_id, "media file")?;
    let media = media::load_media_file(&state.db, media_file_id).await?;
    require_item_access(&state.db, &auth, media.item_id).await?;

    let head = method == Method::HEAD;
    let path = FsPath::new(&media.fs_path);
    let total = match tokio::fs::metadata(path).await {
        Ok(meta) if meta.is_file() => meta.len(),
        Ok(_) => return Err(AppError::not_found("media file is not available")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::not_found("media file is not available"));
        }
        Err(err) => {
            tracing::error!(error = %err, media_file_id, "stat media file");
            return Err(AppError::internal("media file is not readable"));
        }
    };
    let content_type = direct_content_type(&media.container);
    let outcome = match headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
    {
        Some(raw) => parse_range(raw, total),
        None => RangeOutcome::Full,
    };
    match outcome {
        RangeOutcome::Unsatisfiable => Ok(range_not_satisfiable(total)),
        RangeOutcome::Full => full_response(path, total, content_type, head).await,
        RangeOutcome::Partial { start, end } => {
            partial_response(path, total, start, end, content_type, head).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_ranges_parse() {
        assert_eq!(
            parse_range("bytes=0-99", 1000),
            RangeOutcome::Partial { start: 0, end: 99 }
        );
        assert_eq!(
            parse_range("bytes=500-", 1000),
            RangeOutcome::Partial {
                start: 500,
                end: 999
            }
        );
        assert_eq!(
            parse_range("bytes=-100", 1000),
            RangeOutcome::Partial {
                start: 900,
                end: 999
            }
        );
        assert_eq!(
            parse_range("bytes=-5000", 1000),
            RangeOutcome::Partial { start: 0, end: 999 }
        );
        assert_eq!(
            parse_range("bytes=900-5000", 1000),
            RangeOutcome::Partial {
                start: 900,
                end: 999
            }
        );
        assert_eq!(
            parse_range("BYTES=0-0", 1000),
            RangeOutcome::Partial { start: 0, end: 0 }
        );
    }

    #[test]
    fn invalid_ranges_are_unsatisfiable() {
        assert_eq!(
            parse_range("bytes=1000-", 1000),
            RangeOutcome::Unsatisfiable
        );
        assert_eq!(
            parse_range("bytes=500-100", 1000),
            RangeOutcome::Unsatisfiable
        );
        assert_eq!(parse_range("bytes=abc", 1000), RangeOutcome::Unsatisfiable);
        assert_eq!(
            parse_range("bytes=0-1,2-3", 1000),
            RangeOutcome::Unsatisfiable
        );
        assert_eq!(parse_range("items=0-1", 1000), RangeOutcome::Unsatisfiable);
        assert_eq!(parse_range("bytes=-0", 1000), RangeOutcome::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-", 0), RangeOutcome::Unsatisfiable);
    }
}
