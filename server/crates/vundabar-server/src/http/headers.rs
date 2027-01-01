//! Shared response security headers (W0-S4).
//!
//! Every response — HTML shell, static assets, API JSON, media streams,
//! subtitles, page images and error envelopes — passes through
//! [`security_headers_middleware`] so the strict CSP and hardening headers are
//! set in exactly one place.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::middleware::Next;
use axum::response::Response;

use crate::state::AppState;

/// Strict Content-Security-Policy matching the Web Shell contract.
pub const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; frame-ancestors 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'; img-src 'self' data:; media-src 'self' blob:; connect-src 'self'; object-src 'none'";

/// Apply the shared hardening headers to a response header map.
pub fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=()"),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
}

fn is_streaming_api_path(path: &str) -> bool {
    path.starts_with("/api/v1/watch/stream/")
        || path.starts_with("/api/v1/listen/stream/")
        || path == "/api/v1/metadata/cover-proxy"
        || path.contains("/artwork/")
        || path.contains("/pages/")
        || path.contains("/subtitles/")
        || path.contains("/fonts/")
        || path.contains("/trickplay/")
        || path.contains("/resources/")
}

fn preserves_private_no_cache(path: &str, is_error: bool, headers: &HeaderMap) -> bool {
    !is_error
        && path == "/api/v1/account/preferences"
        && headers
            .get(header::CACHE_CONTROL)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.eq_ignore_ascii_case("private, no-cache"))
}

/// Axum middleware: run the inner handler, then stamp every response.
pub async fn security_headers_middleware(
    State(_state): State<std::sync::Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let (path_owned, is_api, is_streaming) = {
        let path = request.uri().path();
        let is_api = path == "/api" || path.starts_with("/api/");
        let is_streaming = is_api && is_streaming_api_path(path);
        let owned = if path == "/api/v1/account/preferences" {
            Some("/api/v1/account/preferences")
        } else {
            None
        };
        (owned, is_api, is_streaming)
    };
    let mut response = next.run(request).await;
    apply_security_headers(response.headers_mut());
    // API responses must never be cached by shared proxies; media/artwork
    // endpoints set their own validator/caching headers in `assets`/handlers.
    // Every JSON API error envelope (including 401/403/404/422 from media and
    // streaming handlers) is uncacheable, even on paths whose *success*
    // responses legitimately carry `private, max-age` / immutable validators.
    // Successful `/api/v1/account/preferences` responses may retain an explicit
    // `Cache-Control: private, no-cache` so ETag/304 revalidation works.
    let is_error = response.status().is_client_error() || response.status().is_server_error();
    let keep_private_cache = path_owned
        .is_some_and(|path| preserves_private_no_cache(path, is_error, response.headers()));
    if is_api && (is_error || (!is_streaming && !keep_private_cache)) {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_headers_are_strict() {
        let mut headers = HeaderMap::new();
        apply_security_headers(&mut headers);
        let csp = headers
            .get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        assert!(csp.contains("default-src 'self'"));
        assert!(csp.contains("frame-ancestors 'none'"));
        assert!(csp.contains("script-src 'self' 'wasm-unsafe-eval'"));
        assert!(csp.contains("worker-src 'self'"));
        assert!(csp.contains("style-src 'self'"));
        assert!(csp.contains("img-src 'self' data:"));
        assert!(csp.contains("media-src 'self' blob:"));
        assert!(csp.contains("connect-src 'self'"));
        assert!(csp.contains("object-src 'none'"));
        assert!(!csp.contains("unsafe-inline"));
        assert!(!csp.contains("'unsafe-eval'"));
        assert_eq!(
            headers
                .get(header::X_CONTENT_TYPE_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
        assert_eq!(
            headers
                .get(header::X_FRAME_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("DENY")
        );
        assert_eq!(
            headers
                .get(header::REFERRER_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some("same-origin")
        );
    }

    #[test]
    fn streaming_and_preferences_cache_rules() {
        assert!(is_streaming_api_path("/api/v1/watch/stream/direct/1"));
        assert!(is_streaming_api_path("/api/v1/listen/stream/direct/1"));
        assert!(!is_streaming_api_path("/api/v1/account/preferences"));

        let mut headers = HeaderMap::new();
        assert!(!preserves_private_no_cache(
            "/api/v1/account/preferences",
            false,
            &headers
        ));
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-cache"),
        );
        assert!(preserves_private_no_cache(
            "/api/v1/account/preferences",
            false,
            &headers
        ));
        assert!(!preserves_private_no_cache(
            "/api/v1/account/preferences",
            true,
            &headers
        ));
        assert!(!preserves_private_no_cache(
            "/api/v1/watch/home",
            false,
            &headers
        ));
    }
}
