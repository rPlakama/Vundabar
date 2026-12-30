//! Compile-time embedded Web Shell + WASM + vendor assets (`build.rs` stages
//! `/web`, `vundabar-wasm/pkg` and pinned `web-vendor-assets` into
//! `$OUT_DIR/assets`, embedded here with `include_dir!`).
//!
//! Serving rules:
//! * `/wasm/*` → staged wasm-bindgen package (`application/wasm`, JS glue).
//! * `/vendor/*` → pinned self-hosted hls.js / libass runtime assets, cached
//!   like `/wasm/` with exact `application/javascript`, `application/wasm` and
//!   `font/woff2` MIME types.
//! * Any existing static file → served with ETag + `Cache-Control` (304 on
//!   `If-None-Match`).
//! * Extension-less GET/HEAD paths that are not `/api/*` → SPA fallback to
//!   `index.html` so deep links (`/watch/home`, `/read/work/3`, ...) boot the
//!   shell.
//! * Unknown `/api/*` paths → JSON error envelope (never HTML).

use std::borrow::Cow;

use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use include_dir::{Dir, include_dir};
use vundabar_types::{ApiErrorEnvelope, ErrorCode};

static ASSETS: Dir<'_> = include_dir!("$OUT_DIR/assets");
/// Sorted `(relative_path, strong_etag)` table generated at build time by `build.rs`.
static PRECOMPUTED_ETAGS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/asset_etags.rs"));

fn etag_for(bytes: &[u8]) -> String {
    let hex = vundabar_metadata::artwork::sha256_hex(bytes);
    format!("\"{}\"", &hex[..32])
}

fn precomputed_etag(rel: &str) -> Option<&'static str> {
    PRECOMPUTED_ETAGS
        .binary_search_by_key(&rel, |(path, _)| *path)
        .ok()
        .and_then(|idx| PRECOMPUTED_ETAGS.get(idx))
        .map(|entry| entry.1)
}

fn cache_control(rel: &str) -> &'static str {
    // The SPA document is always revalidated and never stored: `no-store` also
    // keeps the page out of the browser's back/forward cache, so frozen pages
    // can never hold a live SSE `/api/v1/events` connection open alongside a
    // newer navigation (Chromium caps connections per origin).
    if rel == "index.html" {
        "no-store"
    } else if rel.starts_with("wasm/") || rel.starts_with("vendor/") {
        // Both are build-pinned artifacts (WASM package / npm tarball hashes),
        // so a long cache lifetime is safe.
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
    // Pinned `/vendor/` files rely on exact types: ES modules/workers must be
    // JavaScript, WASM streaming instantiation requires `application/wasm`,
    // and the libass fallback font needs `font/woff2`. Keep these explicit
    // instead of relying on mime_guess heuristics.
    let ext = rel
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, ext)| ext.to_ascii_lowercase());
    match ext.as_deref() {
        Some("mjs" | "js") => return "application/javascript; charset=utf-8".to_owned(),
        Some("wasm") => return "application/wasm".to_owned(),
        Some("woff2") => return "font/woff2".to_owned(),
        _ => {}
    }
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
    let tag: Cow<'static, str> = match precomputed_etag(rel) {
        Some(cached) => Cow::Borrowed(cached),
        None => Cow::Owned(etag_for(bytes)),
    };
    if crate::http::response::etag_matches(request_headers, &tag) {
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
        assert_eq!(
            content_type("js/app.js"),
            "application/javascript; charset=utf-8"
        );
        assert_eq!(
            content_type("wasm/vundabar_wasm_bg.wasm"),
            "application/wasm"
        );
        assert!(content_type("index.html").starts_with("text/html"));
    }

    #[test]
    fn vendor_cache_and_mime_rules() {
        assert_eq!(cache_control("vendor/hls.mjs"), "public, max-age=86400");
        assert_eq!(
            cache_control("vendor/jassub-worker.wasm"),
            "public, max-age=86400"
        );
        assert_eq!(
            cache_control("vendor/licenses/hls.js-LICENSE.txt"),
            "public, max-age=86400"
        );
        assert_eq!(
            content_type("vendor/hls.mjs"),
            "application/javascript; charset=utf-8"
        );
        assert_eq!(
            content_type("vendor/jassub.es.js"),
            "application/javascript; charset=utf-8"
        );
        assert_eq!(
            content_type("vendor/jassub-worker.js"),
            "application/javascript; charset=utf-8"
        );
        assert_eq!(
            content_type("vendor/jassub-worker-legacy.js"),
            "application/javascript; charset=utf-8"
        );
        assert_eq!(
            content_type("vendor/jassub-worker-modern.js"),
            "application/javascript; charset=utf-8"
        );
        assert_eq!(
            content_type("vendor/jassub-worker.wasm"),
            "application/wasm"
        );
        assert_eq!(
            content_type("vendor/jassub-worker-modern.wasm"),
            "application/wasm"
        );
        assert_eq!(content_type("vendor/default.woff2"), "font/woff2");
        assert_eq!(
            content_type("vendor/licenses/hls.js-LICENSE.txt"),
            "text/plain; charset=utf-8"
        );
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

    #[test]
    fn precomputed_etags_match_runtime_sha256() {
        let Some(index) = ASSETS.get_file("index.html") else {
            return;
        };
        assert_eq!(
            precomputed_etag("index.html"),
            Some(etag_for(index.contents()).as_str())
        );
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

    #[tokio::test]
    async fn staged_vendor_assets_are_served_with_long_cache_and_exact_mime() {
        // A bare `cargo test` outside the dev shell / Nix build may not have
        // vendor assets staged; `nix develop` and `nix build .#server` do.
        if ASSETS.get_file("vendor/hls.mjs").is_none() {
            return;
        }
        let response = serve(
            Method::GET,
            Uri::from_static("/vendor/hls.mjs"),
            HeaderMap::new(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/javascript; charset=utf-8")
        );
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("public, max-age=86400")
        );
        let body = axum::body::to_bytes(Body::new(response.into_body()), 8 * 1024 * 1024).await;
        assert!(body.is_ok());
        if let Ok(body) = body {
            assert!(!body.is_empty());
        }

        // WASM must keep `application/wasm` for streaming instantiation.
        if ASSETS.get_file("vendor/jassub-worker.wasm").is_some() {
            let response = serve(
                Method::GET,
                Uri::from_static("/vendor/jassub-worker.wasm"),
                HeaderMap::new(),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok()),
                Some("application/wasm")
            );
        }
    }
}
