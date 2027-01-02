//! Router assembly: public + auth + search + Watch + Read + Admin API routes,
//! the embedded-asset fallback and the global security-headers middleware.

use std::sync::Arc;

use axum::Router;
use axum::http::{StatusCode, header};
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::Predicate;

use crate::auth;
use crate::http::headers::security_headers_middleware;
use crate::state::AppState;

/// Compression filter: skip SSE, audio/video, images, already-compressed
/// formats, Range/partial responses, and tiny bodies so streaming and Range
/// semantics stay intact and CPU is not wasted on incompressible payloads.
#[derive(Clone, Copy)]
struct CompressiblePredicate;

const INCOMPRESSIBLE_CONTENT_TYPES: &[&str] = &[
    "font/woff",
    "font/woff2",
    "application/grpc",
    "application/pdf",
    "application/octet-stream",
    "application/zip",
    "application/gzip",
    "application/x-gzip",
    "application/zstd",
    "application/x-zstd",
    "application/x-rar-compressed",
    "application/vnd.rar",
    "application/x-7z-compressed",
    "application/x-bzip2",
    "application/x-xz",
    "application/epub+zip",
    "application/vnd.comicbook+zip",
    "application/vnd.comicbook-rar",
    vundabar_types::SYNC_LZ4_CONTENT_TYPE,
];

fn starts_with_ignore_ascii_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

impl Predicate for CompressiblePredicate {
    fn should_compress<B>(&self, response: &axum::http::Response<B>) -> bool {
        let status = response.status();
        if status.is_informational()
            || status == StatusCode::NO_CONTENT
            || status == StatusCode::NOT_MODIFIED
            || status == StatusCode::PARTIAL_CONTENT
        {
            return false;
        }
        let headers = response.headers();
        if headers.contains_key(header::CONTENT_RANGE)
            || headers.contains_key(header::CONTENT_ENCODING)
        {
            return false;
        }
        if let Some(len) = headers
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|raw| raw.parse::<u64>().ok())
            && len < 32
        {
            return false;
        }
        let Some(raw_ct) = headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
        else {
            return false;
        };
        let ct = raw_ct.split(';').next().unwrap_or_default().trim();
        if ct.is_empty()
            || ct.eq_ignore_ascii_case("text/event-stream")
            || starts_with_ignore_ascii_case(ct, "video/")
            || starts_with_ignore_ascii_case(ct, "audio/")
            || starts_with_ignore_ascii_case(ct, "image/")
            || INCOMPRESSIBLE_CONTENT_TYPES
                .iter()
                .any(|&mime| ct.eq_ignore_ascii_case(mime))
        {
            return false;
        }
        true
    }
}

/// JSON envelope for `405 Method Not Allowed` on matched API routes (axum's
/// default is an empty body, which breaks the "every non-2xx JSON API response
/// is an envelope" contract).
async fn method_not_allowed() -> Response {
    crate::error::AppError::new(
        vundabar_types::ErrorCode::MethodNotAllowed,
        "method not allowed for this route",
    )
    .into_response()
}

/// Build the complete Axum application.
pub fn build_app(state: Arc<AppState>) -> Router {
    let api = Router::new()
        .merge(crate::public::router())
        .merge(auth::router())
        .merge(crate::preferences::router())
        .merge(crate::collections::router())
        .merge(crate::progress_sync_batch::router())
        .merge(crate::search::router())
        .merge(crate::watch::router())
        .merge(crate::read::router())
        .merge(crate::listen::router())
        .merge(crate::admin::router());

    Router::new()
        .merge(api)
        .method_not_allowed_fallback(method_not_allowed)
        .fallback(crate::assets::serve)
        .layer(CompressionLayer::new().compress_when(CompressiblePredicate))
        .layer(from_fn_with_state(
            Arc::clone(&state),
            security_headers_middleware,
        ))
        .with_state(state)
}
