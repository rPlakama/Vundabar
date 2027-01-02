//! Shared HTTP client helpers for the streaming media source and HLS demuxer.
//!
//! Security notes:
//! - Auth header names/values are validated before use and are **never**
//!   interpolated into error strings or logs.
//! - Range requests always force `Accept-Encoding: identity` so byte offsets
//!   are never shifted by transparent gzip decompression.
//! - Retries are bounded (default 4 attempts) with capped exponential backoff
//!   and only apply to transport errors / 408 / 429 / 5xx responses.

use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{ACCEPT_ENCODING, HeaderMap, HeaderName, HeaderValue, USER_AGENT};

/// Default per-request timeout for metadata/range requests.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// Default connect timeout.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Default maximum attempts (including the first).
pub const DEFAULT_MAX_ATTEMPTS: u32 = 4;
/// Default base retry delay; doubled per attempt and capped at 2s.
pub const DEFAULT_RETRY_BASE_DELAY: Duration = Duration::from_millis(250);
/// Maximum body size accepted for playlists/text documents.
pub const MAX_PLAYLIST_BYTES: usize = 1024 * 1024;
/// Maximum HLS init segment size.
pub const MAX_HLS_INIT_BYTES: usize = 8 * 1024 * 1024;
/// Maximum single HLS media segment size (6s of high-bitrate video).
pub const MAX_HLS_SEGMENT_BYTES: usize = 32 * 1024 * 1024;

/// Auth credentials forwarded from the Android client.
#[derive(Clone, Default)]
pub struct HttpAuth {
    pub header_name: Option<String>,
    pub header_value: Option<String>,
    pub csrf_token: Option<String>,
}

impl std::fmt::Debug for HttpAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpAuth")
            .field("header_name", &self.header_name)
            .field("header_value", &self.header_value.as_ref().map(|_| "[redacted]"))
            .field("csrf_token", &self.csrf_token.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

impl HttpAuth {
    #[must_use]
    pub fn new(
        header_name: Option<String>,
        header_value: Option<String>,
        csrf_token: Option<String>,
    ) -> Self {
        Self {
            header_name,
            header_value,
            csrf_token,
        }
    }

    /// Validate auth headers eagerly. The error never contains the value.
    pub fn validate(&self) -> Result<(), String> {
        match (
            self.header_name.as_deref().filter(|name| !name.is_empty()),
            self.header_value
                .as_deref()
                .filter(|value| !value.is_empty()),
        ) {
            (Some(name), Some(value)) => {
                HeaderName::from_bytes(name.as_bytes())
                    .map_err(|_| "invalid auth header name".to_owned())?;
                HeaderValue::from_str(value).map_err(|_| "invalid auth header value".to_owned())?;
            }
            (Some(_), None) => return Err("auth header value is missing".to_owned()),
            _ => {}
        }
        if let Some(token) = self.csrf_token.as_deref().filter(|token| !token.is_empty()) {
            HeaderValue::from_str(token).map_err(|_| "invalid csrf token".to_owned())?;
        }
        Ok(())
    }

    /// Apply auth + CSRF headers to a request. Validation failures surface as
    /// errors without leaking any secret bytes.
    pub fn apply(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::RequestBuilder, String> {
        let mut request = request;
        if let (Some(name), Some(value)) = (
            self.header_name.as_deref().filter(|name| !name.is_empty()),
            self.header_value
                .as_deref()
                .filter(|value| !value.is_empty()),
        ) {
            let header_name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| "invalid auth header name".to_owned())?;
            let header_value =
                HeaderValue::from_str(value).map_err(|_| "invalid auth header value".to_owned())?;
            request = request.header(header_name, header_value);
        }
        if let Some(token) = self.csrf_token.as_deref().filter(|token| !token.is_empty()) {
            let header_value =
                HeaderValue::from_str(token).map_err(|_| "invalid csrf token".to_owned())?;
            request = request.header("X-CSRF-Token", header_value);
        }
        Ok(request)
    }
}

/// HTTP client + retry policy configuration.
#[derive(Debug, Clone)]
pub struct HttpConfig {
    pub auth: HttpAuth,
    pub request_timeout: Duration,
    pub max_attempts: u32,
    pub retry_base_delay: Duration,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            auth: HttpAuth::default(),
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            retry_base_delay: DEFAULT_RETRY_BASE_DELAY,
        }
    }
}

impl HttpConfig {
    #[must_use]
    pub fn with_auth(auth: HttpAuth) -> Self {
        Self {
            auth,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_retry_delay(mut self, delay: Duration) -> Self {
        self.retry_base_delay = delay;
        self
    }

    #[must_use]
    pub fn with_max_attempts(mut self, attempts: u32) -> Self {
        self.max_attempts = attempts.max(1);
        self
    }
}

/// Build a reqwest client for media transport. Uses the existing rustls
/// webpki-roots stack (no OpenSSL, no native-tls).
pub fn build_client() -> Result<reqwest::Client, String> {
    let mut default_headers = HeaderMap::new();
    default_headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    default_headers.insert(
        USER_AGENT,
        HeaderValue::from_static("vundabar-mobile-core/0.2"),
    );
    reqwest::Client::builder()
        .default_headers(default_headers)
        .connect_timeout(DEFAULT_CONNECT_TIMEOUT)
        .pool_max_idle_per_host(4)
        .build()
        .map_err(|err| format!("http client init failed: {err}"))
}

/// Whether an HTTP status is worth retrying (transient server/rate-limit).
#[must_use]
pub fn is_retryable_status(status: u16) -> bool {
    matches!(status, 408 | 425 | 429 | 500 | 502 | 503 | 504)
}

/// Sleep before retry attempt `attempt` (0-based); bounded exponential backoff.
pub async fn backoff_delay(config: &HttpConfig, attempt: u32) {
    let shift = attempt.min(4);
    let factor = 1u32 << shift;
    let delay = config
        .retry_base_delay
        .saturating_mul(factor)
        .min(Duration::from_secs(2));
    tokio::time::sleep(delay).await;
}

/// Read at most `limit` bytes from a response stream. Returns the bytes plus a
/// bool indicating whether the stream had more data (which is dropped).
async fn read_bounded(
    response: reqwest::Response,
    limit: usize,
) -> Result<(Vec<u8>, bool), String> {
    if let Some(length) = response.content_length()
        && length > limit as u64
    {
        return Err(format!("response body too large ({length} bytes)"));
    }
    let mut stream = response.bytes_stream();
    let mut out = Vec::with_capacity(limit.min(64 * 1024));
    let mut exceeded = false;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|err| format!("response read failed: {err}"))?;
        let remaining = limit.saturating_sub(out.len());
        if chunk.len() > remaining {
            out.extend_from_slice(&chunk[..remaining]);
            exceeded = true;
            break;
        }
        out.extend_from_slice(&chunk);
    }
    Ok((out, exceeded))
}

/// GET a text document (HLS playlist) with bounded size and bounded retries.
pub async fn fetch_text(
    client: &reqwest::Client,
    config: &HttpConfig,
    url: &str,
    limit: usize,
) -> Result<String, String> {
    let mut last_error = String::from("request failed");
    for attempt in 0..config.max_attempts {
        let request = client
            .get(url)
            .timeout(config.request_timeout)
            .header(ACCEPT_ENCODING, "identity");
        let request = match config.auth.apply(request) {
            Ok(request) => request,
            Err(err) => return Err(err),
        };
        match request.send().await {
            Ok(response) => {
                let status = response.status();
                if status.is_success() {
                    match read_bounded(response, limit).await {
                        Ok((_, true)) => {
                            return Err(format!("playlist too large (> {limit} bytes)"));
                        }
                        Ok((bytes, false)) => {
                            return String::from_utf8(bytes)
                                .map_err(|_| "playlist is not valid UTF-8".to_owned());
                        }
                        Err(err) => last_error = err,
                    }
                } else if is_retryable_status(status.as_u16()) && attempt + 1 < config.max_attempts
                {
                    last_error = format!("playlist returned HTTP {}", status.as_u16());
                    backoff_delay(config, attempt).await;
                    continue;
                } else {
                    return Err(format!("playlist returned HTTP {}", status.as_u16()));
                }
            }
            Err(err) => {
                if attempt + 1 < config.max_attempts {
                    last_error = format!("playlist request failed: {err}");
                } else {
                    return Err(format!("playlist request failed: {err}"));
                }
            }
        }
        backoff_delay(config, attempt).await;
    }
    Err(last_error)
}

/// GET a binary resource (HLS init/segment) with a hard byte cap and bounded
/// retries. Never buffers beyond `limit` bytes.
pub async fn fetch_bytes_bounded(
    client: &reqwest::Client,
    config: &HttpConfig,
    url: &str,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let mut last_error = String::from("segment request failed");
    for attempt in 0..config.max_attempts {
        let request = client
            .get(url)
            .timeout(config.request_timeout)
            .header(ACCEPT_ENCODING, "identity");
        let request = match config.auth.apply(request) {
            Ok(request) => request,
            Err(err) => return Err(err),
        };
        match request.send().await {
            Ok(response) => {
                let status = response.status();
                if status.is_success() {
                    if let Some(length) = response.content_length()
                        && length > limit as u64
                    {
                        return Err(format!(
                            "media segment too large ({length} bytes > {limit})"
                        ));
                    }
                    match read_bounded(response, limit).await {
                        Ok((bytes, exceeded)) => {
                            if exceeded || bytes.len() > limit {
                                return Err(format!("media segment too large (> {limit} bytes)"));
                            }
                            return Ok(bytes);
                        }
                        Err(err) => {
                            if attempt + 1 < config.max_attempts {
                                last_error = err;
                            } else {
                                return Err(err);
                            }
                        }
                    }
                } else if is_retryable_status(status.as_u16()) && attempt + 1 < config.max_attempts
                {
                    last_error = format!("media request returned HTTP {}", status.as_u16());
                    backoff_delay(config, attempt).await;
                    continue;
                } else {
                    return Err(format!("media request returned HTTP {}", status.as_u16()));
                }
            }
            Err(err) => {
                if attempt + 1 < config.max_attempts {
                    last_error = format!("media request failed: {err}");
                } else {
                    return Err(format!("media request failed: {err}"));
                }
            }
        }
        backoff_delay(config, attempt).await;
    }
    Err(last_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_validation_rejects_invalid_headers_without_leaking_values() {
        let bad_name = HttpAuth::new(
            Some("Bad Header".to_owned()),
            Some("Bearer super-secret-token".to_owned()),
            None,
        );
        let err = bad_name.validate().err().unwrap_or_default();
        assert!(err.contains("header name"));
        assert!(!err.contains("super-secret-token"));

        let bad_value = HttpAuth::new(
            Some("Authorization".to_owned()),
            Some("bad\nvalue".to_owned()),
            None,
        );
        let err = bad_value.validate().err().unwrap_or_default();
        assert!(err.contains("header value"));
        assert!(!err.contains("bad\nvalue"));

        let ok = HttpAuth::new(
            Some("Authorization".to_owned()),
            Some("Bearer token".to_owned()),
            Some("csrf".to_owned()),
        );
        assert!(ok.validate().is_ok());

        let missing_value = HttpAuth::new(Some("Authorization".to_owned()), None, None);
        assert!(missing_value.validate().is_err());

        let empty = HttpAuth::default();
        assert!(empty.validate().is_ok());
    }

    #[test]
    fn retryable_status_classification() {
        for status in [408, 425, 429, 500, 502, 503, 504] {
            assert!(is_retryable_status(status), "{status}");
        }
        for status in [200, 206, 301, 400, 401, 403, 404, 416] {
            assert!(!is_retryable_status(status), "{status}");
        }
    }
}
