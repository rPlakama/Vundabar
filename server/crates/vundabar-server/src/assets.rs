//! Compile-time embedded Web Shell + WASM assets (`build.rs` stages `/web` and
//! `vundabar-wasm/pkg` into `$OUT_DIR/assets`, embedded here with `include_dir!`).
//!
//! Serving rules:
//! * `/wasm/*` → staged wasm-bindgen package (`application/wasm`, JS glue).
//! * Any existing static file → served with ETag + `Cache-Control` (304 on
//!   `If-None-Match`).
//! * Extension-less GET/HEAD paths that are not `/api/*` → SPA fallback to
//!   `index.html` so deep links (`/watch/home`, `/read/work/3`, ...) boot the
//!   shell.
//! * Unknown `/api/*` paths → JSON error envelope (never HTML).

use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use include_dir::{Dir, include_dir};
use sha2::{Digest, Sha256};
use vundabar_types::{ApiErrorEnvelope, ErrorCode};

static ASSETS: Dir<'_> = include_dir!("$OUT_DIR/assets");

fn etag_for(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(32);
    for byte in digest.iter().take(16) {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    format!("\"{hex}\"")
}

fn cache_control(rel: &str) -> &'static str {
    // The SPA document is always revalidated and never stored: `no-store` also
    // keeps the page out of the browser's back/forward cache, so frozen pages
    // can never hold a live SSE `/api/v1/events` connection open alongside a
    // newer navigation (Chromium caps connections per origin).
    if rel == "index.html" {
        "no-store"
    } else if rel.starts_with("wasm/") {
        "public, max-age=86400"
    } else if rel.starts_with("js/") || rel.starts_with("css/") {
        // Revalidate unversioned JS/CSS modules via ETag (304) so server
        // upgrades never leave browsers running stale code from disk cache.
        "no-cache"
    } else {
        "public, max-age=3600"
    }
}

fn content_type(rel: &str) -> String {
    let mime = mime_guess::from_path(rel).first_or_octet_stream();
    let essence = mime.essence_str();
    if essence.starts_with("text/")
        || matches!(
            essence,
            "application/javascript" | "application/json" | "image/svg+xml"
        )
    {
        format!("{essence}; charset=utf-8")
    } else {
        essence.to_owned()
    }
}

fn api_not_found(path: &str) -> Response {
    let env = ApiErrorEnvelope::new(ErrorCode::NotFound, format!("unknown API route: {path}"));
    let body = serde_json::to_vec(&env).unwrap_or_default();
    let mut response = Response::new(axum::body::Body::from(body));
    *response.status_mut() = StatusCode::NOT_FOUND;
    if let Ok(value) = header::HeaderValue::from_str("application/json; charset=utf-8") {
        response.headers_mut().insert(header::CONTENT_TYPE, value);
    }
    response
}

/// Serve an embedded asset or SPA fallback. Registered as the router fallback.
pub async fn serve(method: Method, uri: Uri, headers: HeaderMap) -> Response {
    let raw_path = uri.path();
    if raw_path.starts_with("/api/") || raw_path == "/api" {
        return api_not_found(raw_path);
    }
    // Only GET/HEAD reach static serving; other methods are 405.
    if method != Method::GET && method != Method::HEAD {
        let env = ApiErrorEnvelope::new(ErrorCode::MethodNotAllowed, "method not allowed");
        let body = serde_json::to_vec(&env).unwrap_or_default();
        let mut response = Response::new(axum::body::Body::from(body));
        *response.status_mut() = StatusCode::METHOD_NOT_ALLOWED;
        if let Ok(value) = header::HeaderValue::from_str("application/json; charset=utf-8") {
            response.headers_mut().insert(header::CONTENT_TYPE, value);
        }
        return response;
    }

    let rel = raw_path.trim_start_matches('/');
    // Normalize traversal attempts (defensive; include_dir lookups are exact).
    if rel.split('/').any(|seg| seg == "..") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let rel = if rel.is_empty() { "index.html" } else { rel };

    if let Some(file) = ASSETS.get_file(rel) {
        return file_response(rel, file.contents(), &headers);
    }

    // Extension-less paths fall back to the SPA shell; asset-like paths 404.
    let has_extension = rel
        .rsplit('/')
        .next()
        .map(|s| s.contains('.'))
        .unwrap_or(false);
    if !has_extension && let Some(index) = ASSETS.get_file("index.html") {
        return file_response("index.html", index.contents(), &headers);
    }
    StatusCode::NOT_FOUND.into_response()
}

fn file_response(rel: &str, bytes: &'static [u8], request_headers: &HeaderMap) -> Response {
    let tag = etag_for(bytes);
    let if_none_match = request_headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(str::trim);
    if if_none_match == Some(tag.as_str()) {
        let mut response = Response::new(axum::body::Body::empty());
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        if let Ok(value) = header::HeaderValue::from_str(&tag) {
            response.headers_mut().insert(header::ETAG, value);
        }
        if let Ok(value) = header::HeaderValue::from_str(cache_control(rel)) {
            response.headers_mut().insert(header::CACHE_CONTROL, value);
        }
        return response;
    }

    let mut response = Response::new(axum::body::Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    if let Ok(value) = header::HeaderValue::from_str(&content_type(rel)) {
        response.headers_mut().insert(header::CONTENT_TYPE, value);
    }
    if let Ok(value) = header::HeaderValue::from_str(cache_control(rel)) {
        response.headers_mut().insert(header::CACHE_CONTROL, value);
    }
    if let Ok(value) = header::HeaderValue::from_str(&tag) {
        response.headers_mut().insert(header::ETAG, value);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;

    #[test]
    fn cache_and_content_type_rules() {
        assert_eq!(cache_control("index.html"), "no-store");
        assert_eq!(
            cache_control("wasm/vundabar_wasm_bg.wasm"),
            "public, max-age=86400"
        );
        assert_eq!(cache_control("js/app.js"), "no-cache");
        assert!(
            content_type("js/app.js").starts_with("text/javascript")
                || content_type("js/app.js").starts_with("application/javascript")
        );
        assert_eq!(
            content_type("wasm/vundabar_wasm_bg.wasm"),
            "application/wasm"
        );
        assert!(content_type("index.html").starts_with("text/html"));
    }

    #[test]
    fn etag_is_stable_and_short() {
        let a = etag_for(b"hello");
        let b = etag_for(b"hello");
        let c = etag_for(b"hello!");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with('"') && a.ends_with('"'));
        assert_eq!(a.len(), 34);
    }

    #[tokio::test]
    async fn unknown_api_route_returns_json_envelope() {
        let response = serve(
            Method::GET,
            Uri::from_static("/api/v1/does-not-exist"),
            HeaderMap::new(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body = axum::body::to_bytes(Body::new(response.into_body()), 4096).await;
        assert!(body.is_ok());
        if let Ok(body) = body {
            let text = String::from_utf8_lossy(&body);
            assert!(text.contains("\"not_found\""), "envelope was: {text}");
        }
    }

    #[tokio::test]
    async fn traversal_is_rejected() {
        let response = serve(
            Method::GET,
            Uri::from_static("/../etc/passwd"),
            HeaderMap::new(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
