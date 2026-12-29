//! Async Vundabar HTTP client used by the headless desktop core daemon.
//!
//! Consumes the canonical `/api/v1/*` contract via `vundabar-types` DTOs so the
//! desktop core never duplicates wire schemas. Supports both Bearer API keys
//! (`AuthMode::ApiKey`) and cookie+CSRF sessions (`AuthMode::Session`).

use std::time::Duration;

use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, COOKIE, HeaderMap, HeaderName, HeaderValue, SET_COOKIE,
    USER_AGENT,
};
use reqwest::{Client, Method, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use thiserror::Error;
use vundabar_types::{AuthMeResponse, HealthResponse, LoginRequest};

use crate::config::{AuthMode, ServerProfile};
use crate::secret::SecretString;

/// User-Agent sent by the Vundabar Desktop Linux client.
pub const DESKTOP_USER_AGENT: &str = concat!("Vundabar-Desktop/", env!("CARGO_PKG_VERSION"));

const CSRF_HEADER: HeaderName = HeaderName::from_static("x-csrf-token");

/// Typed client errors mapped cleanly into core connectivity state.
#[derive(Debug, Error)]
pub enum ApiClientError {
    #[error("invalid server url: {0}")]
    InvalidOrigin(String),
    #[error("network unreachable: {0}")]
    Transport(String),
    #[error("authentication required (HTTP {0})")]
    Unauthorized(u16),
    #[error("server returned HTTP {status}: {detail}")]
    Http { status: u16, detail: String },
    #[error("response decode error: {0}")]
    Decode(String),
}

/// Thin HTTP client bound to one Vundabar server origin and credential.
#[derive(Clone)]
pub struct VundabarClient {
    http: Client,
    sse_http: Client,
    origin: String,
    auth_mode: AuthMode,
    credential: SecretString,
}

impl VundabarClient {
    /// Construct a client from a [`ServerProfile`].
    pub fn from_profile(profile: &ServerProfile) -> Result<Self, ApiClientError> {
        let origin = normalize_origin(&profile.server_url)?;
        let mut defaults = HeaderMap::new();
        defaults.insert(ACCEPT, HeaderValue::from_static("application/json"));
        defaults.insert(USER_AGENT, HeaderValue::from_static(DESKTOP_USER_AGENT));
        let http = Client::builder()
            .default_headers(defaults)
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| ApiClientError::Transport(e.to_string()))?;
        // Dedicated client without total/read timeout for long-lived SSE streams.
        let sse_http = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| ApiClientError::Transport(e.to_string()))?;
        Ok(Self {
            http,
            sse_http,
            origin,
            auth_mode: profile.auth_mode,
            credential: profile.credential.clone(),
        })
    }

    /// Normalized server origin (no trailing slash).
    #[must_use]
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Build a raw HTTP header line (`Authorization: Bearer ...` or `Cookie: ...`)
    /// suitable for passing to `mpv --http-header-fields=...`.
    #[must_use]
    pub fn auth_header_for_mpv(&self) -> Option<String> {
        if self.credential.is_empty() {
            return None;
        }
        match self.auth_mode {
            AuthMode::ApiKey => Some(format!(
                "Authorization: Bearer {}",
                self.credential.expose()
            )),
            AuthMode::Session => {
                let (cookie, _) = split_session_credential(self.credential.expose());
                (!cookie.is_empty()).then(|| format!("Cookie: {cookie}"))
            }
            AuthMode::None => None,
        }
    }

    /// `GET /api/v1/health` (unauthenticated health probe).
    pub async fn health(&self) -> Result<HealthResponse, ApiClientError> {
        self.get_json("/api/v1/health", false).await
    }

    /// Check whether this origin serves the HTML Web Shell at `/` (returns
    /// `false` for API-only `vundabar-external` bridges, which return JSON 404).
    pub async fn has_web_ui(&self) -> bool {
        let url = format!("{}/", self.origin);
        let Ok(resp) = self.http.get(&url).header(ACCEPT, "text/html").send().await else {
            return false;
        };
        if !resp.status().is_success() {
            return false;
        }
        resp.headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"))
    }

    /// `GET /api/v1/auth/me` (verify credentials and fetch active username).
    pub async fn me(&self) -> Result<AuthMeResponse, ApiClientError> {
        self.get_json("/api/v1/auth/me", true).await
    }

    /// `POST /api/v1/auth/login` — returns `(AuthMeResponse, packed_session_credential)`.
    pub async fn login(
        &self,
        username: &str,
        password: &str,
    ) -> Result<(AuthMeResponse, SecretString), ApiClientError> {
        let body = LoginRequest {
            username: username.to_owned(),
            password: password.to_owned(),
        };
        self.post_session_auth("/api/v1/auth/login", &body).await
    }

    pub(crate) async fn post_session_auth<B: Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<(AuthMeResponse, SecretString), ApiClientError> {
        let url = format!("{}{path}", self.origin);
        let resp = self
            .http
            .post(&url)
            .json(body)
            .send()
            .await
            .map_err(|e| ApiClientError::Transport(e.to_string()))?;
        let resp = check_response(resp, None).await?;
        let mut cookies = Vec::new();
        for val in resp.headers().get_all(SET_COOKIE) {
            if let Ok(s) = val.to_str()
                && let Some(pair) = s.split(';').next()
            {
                let trimmed = pair.trim();
                if !trimmed.is_empty() {
                    cookies.push(trimmed.to_owned());
                }
            }
        }
        let me = resp
            .json::<AuthMeResponse>()
            .await
            .map_err(|e| ApiClientError::Decode(e.to_string()))?;
        let packed = format!("{}|{}", cookies.join("; "), me.csrf_token);
        Ok((me, SecretString::new(packed)))
    }

    /// Open a long-lived SSE response stream (`GET /api/v1/events`) without a read timeout.
    pub async fn open_sse_stream(&self) -> Result<reqwest::Response, ApiClientError> {
        let url = format!("{}/api/v1/events", self.origin);
        let mut req = self
            .sse_http
            .get(&url)
            .header(ACCEPT, "text/event-stream")
            .header(USER_AGENT, DESKTOP_USER_AGENT);
        req = self.apply_auth(req, false)?;
        let resp = req
            .send()
            .await
            .map_err(|e| ApiClientError::Transport(e.to_string()))?;
        check_response(resp, Some("sse connect failed")).await
    }

    /// `POST /api/v1/auth/logout`.
    pub async fn logout(&self) -> Result<(), ApiClientError> {
        let _: serde_json::Value = self
            .request_json(
                Method::POST,
                "/api/v1/auth/logout",
                true,
                Option::<&()>::None,
            )
            .await?;
        Ok(())
    }

    /// Fetch raw bytes (covers, posters, manga pages). Credentials are attached
    /// strictly when the resolved URL matches `self.origin` (scheme + host + port).
    pub async fn get_bytes(&self, path: &str) -> Result<(Vec<u8>, Option<String>), ApiClientError> {
        let url = absolutize_url(&self.origin, path)?;
        let same_origin = is_same_origin(&self.origin, &url);
        let mut req = self.http.get(&url).header(ACCEPT, "*/*");
        if same_origin {
            req = self.apply_auth(req, false)?;
        }
        let resp = req
            .send()
            .await
            .map_err(|e| ApiClientError::Transport(e.to_string()))?;
        let resp = check_response(resp, Some("asset fetch failed")).await?;
        let ct = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| ApiClientError::Transport(e.to_string()))?;
        Ok((Vec::from(bytes), ct))
    }

    pub(crate) async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        with_auth: bool,
    ) -> Result<T, ApiClientError> {
        self.request_json(Method::GET, path, with_auth, Option::<&()>::None)
            .await
    }

    pub(crate) async fn post_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, ApiClientError> {
        self.request_json(Method::POST, path, true, Some(body))
            .await
    }

    pub(crate) async fn put_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, ApiClientError> {
        self.request_json(Method::PUT, path, true, Some(body)).await
    }

    pub(crate) async fn delete_json<T: DeserializeOwned>(
        &self,
        path: &str,
    ) -> Result<T, ApiClientError> {
        self.request_json(Method::DELETE, path, true, Option::<&()>::None)
            .await
    }

    pub(crate) async fn request_json<B: Serialize, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        with_auth: bool,
        body: Option<&B>,
    ) -> Result<T, ApiClientError> {
        let url = format!("{}{}", self.origin, path);
        let is_mutation = method != Method::GET && method != Method::HEAD;
        let mut req = self.http.request(method, &url);
        if with_auth {
            req = self.apply_auth(req, is_mutation)?;
        }
        if let Some(payload) = body {
            req = req.json(payload);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| ApiClientError::Transport(e.to_string()))?;
        let resp = check_response(resp, None).await?;
        resp.json::<T>()
            .await
            .map_err(|e| ApiClientError::Decode(e.to_string()))
    }

    fn apply_auth(
        &self,
        mut req: reqwest::RequestBuilder,
        include_csrf: bool,
    ) -> Result<reqwest::RequestBuilder, ApiClientError> {
        if self.credential.is_empty() {
            return Ok(req);
        }
        match self.auth_mode {
            AuthMode::ApiKey => {
                let bearer = format!("Bearer {}", self.credential.expose());
                let val = HeaderValue::from_str(&bearer).map_err(|_| {
                    ApiClientError::InvalidOrigin("invalid API key header value".to_owned())
                })?;
                req = req.header(AUTHORIZATION, val);
            }
            AuthMode::Session => {
                let (cookie, csrf) = split_session_credential(self.credential.expose());
                if !cookie.is_empty() {
                    let val = HeaderValue::from_str(cookie).map_err(|_| {
                        ApiClientError::InvalidOrigin("invalid session cookie header".to_owned())
                    })?;
                    req = req.header(COOKIE, val);
                }
                if include_csrf && !csrf.is_empty() {
                    let val = HeaderValue::from_str(csrf).map_err(|_| {
                        ApiClientError::InvalidOrigin("invalid csrf header".to_owned())
                    })?;
                    req = req.header(CSRF_HEADER, val);
                }
            }
            AuthMode::None => {}
        }
        Ok(req)
    }
}

fn split_session_credential(packed: &str) -> (&str, &str) {
    match packed.split_once('|') {
        Some((cookie, csrf)) => (cookie.trim(), csrf.trim()),
        None => (packed.trim(), ""),
    }
}

/// Validate an HTTP response status, mapping `401`/`403` to [`ApiClientError::Unauthorized`].
/// When `fallback_detail` is `None`, reads the response body as the error detail; otherwise
/// formats `"{fallback_detail} ({status})"` without draining streaming or binary bodies.
pub(crate) async fn check_response(
    resp: reqwest::Response,
    fallback_detail: Option<&str>,
) -> Result<reqwest::Response, ApiClientError> {
    let status = resp.status();
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        return Err(ApiClientError::Unauthorized(status.as_u16()));
    }
    if !status.is_success() {
        let detail = match fallback_detail {
            Some(ctx) => format!("{ctx} ({status})"),
            None => resp.text().await.unwrap_or_default(),
        };
        return Err(ApiClientError::Http {
            status: status.as_u16(),
            detail,
        });
    }
    Ok(resp)
}

/// Resolve a relative path or absolute `http(s)` URL against `origin`, rejecting
/// non-HTTP(S) schemes and protocol-relative (`//...`) URLs.
pub fn absolutize_url(origin: &str, raw: &str) -> Result<String, ApiClientError> {
    let trimmed = raw.trim();
    match url::Url::parse(trimmed) {
        Ok(parsed) => {
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(ApiClientError::InvalidOrigin(
                    "URL must use http or https".to_owned(),
                ));
            }
            Ok(parsed.into())
        }
        Err(url::ParseError::RelativeUrlWithoutBase) => {
            if trimmed.starts_with("//") {
                return Err(ApiClientError::InvalidOrigin(
                    "protocol-relative URLs are not allowed".to_owned(),
                ));
            }
            let base = origin.trim_end_matches('/');
            let full = if trimmed.starts_with('/') {
                format!("{base}{trimmed}")
            } else {
                format!("{base}/{trimmed}")
            };
            Ok(full)
        }
        Err(_) => Err(ApiClientError::InvalidOrigin("invalid URL".to_owned())),
    }
}

/// Return `true` only when `target_url` matches `origin` on scheme, host, and effective port.
#[must_use]
pub fn is_same_origin(origin: &str, target_url: &str) -> bool {
    let (Ok(base), Ok(target)) = (url::Url::parse(origin), url::Url::parse(target_url)) else {
        return false;
    };
    base.origin().is_tuple() && base.origin() == target.origin()
}

/// Normalize a user-supplied server origin (`http://` or `https://`, stripped trailing `/`).
pub fn normalize_origin(raw: &str) -> Result<String, ApiClientError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(ApiClientError::InvalidOrigin("empty server URL".to_owned()));
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|_| ApiClientError::InvalidOrigin("invalid server URL".to_owned()))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ApiClientError::InvalidOrigin(
            "server URL must use http:// or https://".to_owned(),
        ));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(ApiClientError::InvalidOrigin(
            "server URL is missing a host".to_owned(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ApiClientError::InvalidOrigin(
            "server URL must not include userinfo".to_owned(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(ApiClientError::InvalidOrigin(
            "server URL must not include query or fragment".to_owned(),
        ));
    }
    Ok(parsed.as_str().trim_end_matches('/').to_owned())
}

/// Minimal percent-encoder for query parameter values (no extra crate needed).
pub(crate) fn encode_query_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            b' ' => out.push_str("%20"),
            _ => {
                use std::fmt::Write;
                let _ = write!(&mut out, "%{byte:02X}");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{absolutize_url, encode_query_component, is_same_origin, normalize_origin};

    #[test]
    fn normalize_origin_validates_scheme_and_strips_slashes() {
        assert_eq!(
            normalize_origin("http://127.0.0.1:8097/").ok().as_deref(),
            Some("http://127.0.0.1:8097")
        );
        assert_eq!(
            normalize_origin("https://media.example.org///")
                .ok()
                .as_deref(),
            Some("https://media.example.org")
        );
        assert_eq!(
            normalize_origin("HTTPS://Media.Example.ORG:443/")
                .ok()
                .as_deref(),
            Some("https://media.example.org")
        );
        for bad in [
            "ftp://example.org",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "   ",
            "http://",
            "https://",
            "http://:8097",
            "http://user@example.org",
            "http://user:pass@example.org",
            "http://:pass@example.org",
            "https://example.org?token=1",
            "https://example.org/?",
            "https://example.org#frag",
            "http://bad host:8097",
            "http://example.org:99999",
        ] {
            assert!(normalize_origin(bad).is_err(), "expected error for {bad}");
        }
    }

    #[test]
    fn absolutize_url_resolves_and_rejects_unsafe() {
        let origin = "http://127.0.0.1:8097";
        assert_eq!(
            absolutize_url(origin, "/api/v1/stream").ok().as_deref(),
            Some("http://127.0.0.1:8097/api/v1/stream")
        );
        assert_eq!(
            absolutize_url(origin, "api/v1/stream").ok().as_deref(),
            Some("http://127.0.0.1:8097/api/v1/stream")
        );
        assert_eq!(
            absolutize_url(origin, "https://cdn.example.org/a.m3u8")
                .ok()
                .as_deref(),
            Some("https://cdn.example.org/a.m3u8")
        );
        assert!(absolutize_url(origin, "//evil.example/x").is_err());
        assert!(absolutize_url(origin, "file:///etc/passwd").is_err());
        assert!(absolutize_url(origin, "javascript:alert(1)").is_err());
    }

    #[test]
    fn is_same_origin_matches_scheme_host_and_port() {
        assert!(is_same_origin(
            "https://media.example.org",
            "https://media.example.org:443/api/v1/read/artwork/1"
        ));
        assert!(is_same_origin(
            "http://127.0.0.1:8097",
            "http://127.0.0.1:8097/api/v1/health"
        ));
        assert!(!is_same_origin(
            "http://127.0.0.1:8097",
            "https://127.0.0.1:8097/api/v1/health"
        ));
        assert!(!is_same_origin(
            "http://127.0.0.1:8097",
            "http://127.0.0.1:9999/api/v1/health"
        ));
        assert!(!is_same_origin(
            "https://media.example.org",
            "https://media.example.org.evil.com/steal"
        ));
        assert!(!is_same_origin(
            "https://media.example.org",
            "https://media.example.org@evil.com/steal"
        ));
        assert!(!is_same_origin("data:text/plain,a", "data:text/plain,b"));
    }

    #[test]
    fn encode_query_handles_tags_and_spaces() {
        assert_eq!(
            encode_query_component("@AO3 !@horror"),
            "%40AO3%20%21%40horror"
        );
    }
}
