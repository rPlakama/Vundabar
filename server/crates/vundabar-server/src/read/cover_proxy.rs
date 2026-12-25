//! Authenticated, SSRF-safe external cover fetcher & preview proxy
//! (`GET /api/v1/metadata/cover-proxy?url=...`).
//!
//! Vundabar's strict CSP (`img-src 'self' data:`) blocks the Web Shell from
//! loading remote metadata provider thumbnails directly. This module provides:
//! 1. [`fetch_strict_cover`]: shared strict SSRF-safe image fetcher (12 MiB cap,
//!    public-IP DNS validation + pinning, manual redirect re-validation, raster
//!    magic-byte sniffing rejecting SVG/HTML/unknown bytes) reused by Read
//!    identify, Watch identify, and the preview proxy.
//! 2. `GET /api/v1/metadata/cover-proxy`: streams verified raster bytes back on
//!    `'self'` for authenticated users so Identify search results display covers
//!    without weakening CSP.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;
use vundabar_metadata::http_safe::{
    HttpPolicy, MAX_IMAGE_BYTES, SafeHttpClient, is_raster_image_mime, sniff_image_mime,
};
use vundabar_types::ApiKeyScope;

use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

const COVER_FETCH_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_URL_CHARS: usize = 2048;

/// Append `?v=<hash12>` to an artwork URL so browser caches bust immediately
/// when metadata/cover changes while staying cacheable until the next update.
#[must_use]
pub fn versioned_artwork_url(base: String, content_hash: &str) -> String {
    let tag: String = content_hash
        .trim()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(12)
        .collect();
    if tag.is_empty() {
        base
    } else {
        format!("{base}?v={tag}")
    }
}

/// Routes for the metadata cover preview proxy.
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/api/v1/metadata/cover-proxy", get(proxy_cover))
}

#[derive(Debug, Deserialize)]
struct CoverProxyQuery {
    url: String,
}

/// Sanitized reason a strict cover fetch did not yield a raster image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoverFetchError {
    InvalidUrl,
    SsrfBlocked,
    TooLarge,
    Timeout,
    HttpStatus(u16),
    UnsupportedImage,
    RequestFailed,
}

impl CoverFetchError {
    /// Human-safe activity-log warning (never contains raw bodies or secrets).
    #[must_use]
    pub fn warning_message(&self) -> String {
        match self {
            Self::InvalidUrl => "invalid cover URL".to_owned(),
            Self::SsrfBlocked => "blocked non-public cover URL".to_owned(),
            Self::TooLarge => "cover image exceeds size cap".to_owned(),
            Self::Timeout => "cover fetch timed out".to_owned(),
            Self::HttpStatus(code) => format!("cover returned HTTP {code}"),
            Self::UnsupportedImage => "cover is not a raster image".to_owned(),
            Self::RequestFailed => "cover fetch failed".to_owned(),
        }
    }
}

/// Validate that a candidate cover URL is a bounded `http://` or `https://` URL.
pub fn validate_http_cover_url(raw: &str) -> Result<&str, CoverFetchError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_URL_CHARS
        || (!trimmed.starts_with("http://") && !trimmed.starts_with("https://"))
    {
        return Err(CoverFetchError::InvalidUrl);
    }
    Ok(trimmed)
}

/// Fetch an untrusted cover URL through the **strict** SSRF-safe HTTP client
/// (12 MiB cap, public-IP guard, DNS pinning, manual redirects, raster sniff).
pub async fn fetch_strict_cover(
    user_agent: &str,
    raw_url: &str,
) -> Result<(Vec<u8>, &'static str), CoverFetchError> {
    let url = validate_http_cover_url(raw_url)?;
    let policy = HttpPolicy::strict(user_agent)
        .with_max_bytes(MAX_IMAGE_BYTES)
        .with_timeout(COVER_FETCH_TIMEOUT);
    let client = SafeHttpClient::new(policy);
    let fetched = tokio::time::timeout(
        COVER_FETCH_TIMEOUT + Duration::from_secs(2),
        client.get(url, &[("accept", "image/*")]),
    )
    .await;
    let response = match fetched {
        Err(_) => return Err(CoverFetchError::Timeout),
        Ok(Err(err)) => {
            return Err(if err.is_ssrf() {
                CoverFetchError::SsrfBlocked
            } else if err.is_too_large() {
                CoverFetchError::TooLarge
            } else {
                CoverFetchError::RequestFailed
            });
        }
        Ok(Ok(response)) => response,
    };
    if !response.is_success() {
        return Err(CoverFetchError::HttpStatus(response.status));
    }
    if response.body.len() > MAX_IMAGE_BYTES {
        return Err(CoverFetchError::TooLarge);
    }
    let Some(mime) = sniff_image_mime(&response.body).filter(|mime| is_raster_image_mime(mime))
    else {
        return Err(CoverFetchError::UnsupportedImage);
    };
    Ok((response.body, mime))
}

/// `GET /api/v1/metadata/cover-proxy?url=<http(s)://...>`
async fn proxy_cover(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Query(query): Query<CoverProxyQuery>,
) -> AppResult<Response> {
    if auth.require_scope(ApiKeyScope::ReadRead).is_err() {
        auth.require_scope(ApiKeyScope::ReadWatch)?;
    }
    let (bytes, mime) = fetch_strict_cover(&state.config.user_agent, &query.url)
        .await
        .map_err(|err| match err {
            CoverFetchError::InvalidUrl | CoverFetchError::SsrfBlocked => {
                AppError::bad_request(err.warning_message())
            }
            CoverFetchError::TooLarge | CoverFetchError::UnsupportedImage => {
                AppError::not_found(err.warning_message())
            }
            CoverFetchError::Timeout
            | CoverFetchError::HttpStatus(_)
            | CoverFetchError::RequestFailed => AppError::not_found("cover unavailable"),
        })?;

    let mut response = (StatusCode::OK, bytes).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_http_and_oversized_urls() {
        assert_eq!(
            validate_http_cover_url("file:///etc/passwd"),
            Err(CoverFetchError::InvalidUrl)
        );
        assert_eq!(
            validate_http_cover_url("javascript:alert(1)"),
            Err(CoverFetchError::InvalidUrl)
        );
        assert_eq!(
            validate_http_cover_url(""),
            Err(CoverFetchError::InvalidUrl)
        );
        let huge = format!("https://example.com/{}", "a".repeat(2050));
        assert_eq!(
            validate_http_cover_url(&huge),
            Err(CoverFetchError::InvalidUrl)
        );
        assert!(validate_http_cover_url("https://cdn.mangaupdates.com/image/i1.jpg").is_ok());
    }

    #[tokio::test]
    async fn blocks_loopback_and_metadata_ips() {
        let err = fetch_strict_cover("Vundabar-Test", "http://127.0.0.1:8080/secret.jpg")
            .await
            .expect_err("loopback must be blocked");
        assert_eq!(err, CoverFetchError::SsrfBlocked);

        let err = fetch_strict_cover("Vundabar-Test", "http://169.254.169.254/latest/meta-data/")
            .await
            .expect_err("metadata IP must be blocked");
        assert_eq!(err, CoverFetchError::SsrfBlocked);
    }
}
