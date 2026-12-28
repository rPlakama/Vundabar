//! Shared binary response, ETag matching, cache-control constants, and
//! path-confined artwork reading helpers shared by Watch, Read, and assets.

use std::path::{Path, PathBuf};

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

/// Cache policy for content-addressed/immutable page image bytes.
pub const IMMUTABLE_CACHE: &str = "public, max-age=86400, immutable";
/// Cache policy for versioned artwork (`?v=<hash>`).
pub const ARTWORK_VERSIONED_CACHE: &str = "private, max-age=86400, immutable";
/// Cache policy for unversioned artwork requests (revalidated via ETag / 304).
pub const ARTWORK_CACHE: &str = "private, no-cache";

/// Build a strong ETag (`"<sha256>"`) for response bytes.
#[must_use]
pub fn etag_for(bytes: &[u8]) -> String {
    format!("\"{}\"", vundabar_metadata::artwork::sha256_hex(bytes))
}

/// Build a strong ETag from an already-computed hash.
#[must_use]
pub fn etag_from_hash(hash: &str) -> String {
    if hash.starts_with('"') {
        hash.to_owned()
    } else {
        format!("\"{hash}\"")
    }
}

/// Whether an `If-None-Match` request header matches `etag` (weak comparison,
/// comma-separated lists and `*` supported).
#[must_use]
pub fn etag_matches(headers: &HeaderMap, etag: &str) -> bool {
    let Some(raw) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let target = etag.trim().trim_start_matches("W/").trim_matches('"');
    raw.split(',').any(|candidate| {
        let candidate = candidate.trim();
        candidate == "*" || candidate.trim_start_matches("W/").trim_matches('"') == target
    })
}

/// Read artwork bytes while verifying that `cache_path` stays under
/// `cache_dir/artwork` and `source_path` stays under `library_root` (when
/// provided). Prevents stale or tampered cache rows from reading arbitrary files.
pub async fn read_confined_artwork_bytes(
    cache_dir: &Path,
    cache_path: &str,
    source_path: &str,
    library_root: Option<&Path>,
    max_bytes: u64,
) -> Option<Vec<u8>> {
    if !cache_path.is_empty() {
        let cache_root = cache_dir.join("artwork");
        let candidate = PathBuf::from(cache_path);
        let resolved = tokio::task::spawn_blocking(move || {
            let root = std::fs::canonicalize(&cache_root).ok()?;
            let file = std::fs::canonicalize(&candidate).ok()?;
            file.starts_with(&root).then_some(file)
        })
        .await
        .ok()
        .flatten();
        if let Some(resolved) = resolved
            && let Ok(meta) = tokio::fs::metadata(&resolved).await
            && meta.is_file()
            && meta.len() > 0
            && meta.len() <= max_bytes
            && let Ok(bytes) = tokio::fs::read(&resolved).await
        {
            return Some(bytes);
        }
    }
    if !source_path.is_empty()
        && let Some(library_root) = library_root
    {
        let root_owned = library_root.to_path_buf();
        let candidate = PathBuf::from(source_path);
        let resolved = tokio::task::spawn_blocking(move || {
            let root = std::fs::canonicalize(&root_owned).ok()?;
            let file = std::fs::canonicalize(&candidate).ok()?;
            file.starts_with(&root).then_some(file)
        })
        .await
        .ok()
        .flatten();
        if let Some(resolved) = resolved
            && let Ok(meta) = tokio::fs::metadata(&resolved).await
            && meta.is_file()
            && meta.len() > 0
            && meta.len() <= max_bytes
            && let Ok(bytes) = tokio::fs::read(&resolved).await
        {
            return Some(bytes);
        }
    }
    None
}

fn base_headers(content_type: &str, cache_control: &str, etag: Option<&str>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    if let Ok(value) = HeaderValue::from_str(cache_control) {
        headers.insert(header::CACHE_CONTROL, value);
    }
    if let Some(etag) = etag
        && let Ok(value) = HeaderValue::from_str(etag)
    {
        headers.insert(header::ETAG, value);
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers
}

/// Conditional binary response: `304 Not Modified` when `If-None-Match`
/// matches the ETag, otherwise `200` with the bytes and cache headers.
#[must_use]
pub fn binary_response(
    request_headers: &HeaderMap,
    bytes: Vec<u8>,
    content_type: &str,
    cache_control: &str,
    etag: Option<&str>,
) -> Response {
    if let Some(etag) = etag
        && etag_matches(request_headers, etag)
    {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        *response.headers_mut() = base_headers(content_type, cache_control, Some(etag));
        return response;
    }
    let mut response = StatusCode::OK.into_response();
    response
        .headers_mut()
        .extend(base_headers(content_type, cache_control, etag));
    *response.body_mut() = axum::body::Body::from(bytes);
    response
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn etags_match_exact_weak_and_list() {
        let mut headers = HeaderMap::new();
        assert!(!etag_matches(&headers, "\"abc\""));
        headers.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_static("\"other\", \"abc\""),
        );
        assert!(etag_matches(&headers, "\"abc\""));
        assert!(etag_matches(&headers, "abc"));
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("W/\"abc\""));
        assert!(etag_matches(&headers, "\"abc\""));
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("*"));
        assert!(etag_matches(&headers, "\"abc\""));
        assert_eq!(etag_from_hash("deadbeef"), "\"deadbeef\"");
        assert_eq!(etag_from_hash("\"quoted\""), "\"quoted\"");
    }
}
