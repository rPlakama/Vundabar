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
use vundabar_types::{AuthMeResponse, HealthResponse, LoginRequest, ReadHomeDto, WatchHomeDto};

use crate::secret::SecretString;
use crate::store::{AuthMode, ServerProfile};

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
        Ok(Self {
            http,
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
        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(ApiClientError::Unauthorized(status.as_u16()));
        }
        if !status.is_success() {
            let detail = resp.text().await.unwrap_or_default();
            return Err(ApiClientError::Http {
                status: status.as_u16(),
                detail,
            });
        }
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
        let sse_client = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| ApiClientError::Transport(e.to_string()))?;
        let mut req = sse_client
            .get(&url)
            .header(ACCEPT, "text/event-stream")
            .header(USER_AGENT, DESKTOP_USER_AGENT);
        req = self.apply_auth(req, false)?;
        let resp = req
            .send()
            .await
            .map_err(|e| ApiClientError::Transport(e.to_string()))?;
        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(ApiClientError::Unauthorized(status.as_u16()));
        }
        if !status.is_success() {
            return Err(ApiClientError::Http {
                status: status.as_u16(),
                detail: format!("sse connect failed ({status})"),
            });
        }
        Ok(resp)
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

    /// `GET /api/v1/watch/home` (Watch Space home shelves).
    pub async fn watch_home(&self) -> Result<WatchHomeDto, ApiClientError> {
        self.get_json("/api/v1/watch/home", true).await
    }

    /// `GET /api/v1/read/home` (Read Space home shelves).
    pub async fn read_home(&self) -> Result<ReadHomeDto, ApiClientError> {
        self.get_json("/api/v1/read/home", true).await
    }

    /// Fetch raw bytes (covers, posters, manga pages) from a server-relative path.
    pub async fn get_bytes(&self, path: &str) -> Result<(Vec<u8>, Option<String>), ApiClientError> {
        let url = if path.starts_with("http://") || path.starts_with("https://") {
            path.to_owned()
        } else if path.starts_with('/') {
            format!("{}{path}", self.origin)
        } else {
            format!("{}/{path}", self.origin)
        };
        let mut req = self.http.get(&url).header(ACCEPT, "*/*");
        req = self.apply_auth(req, false)?;
        let resp = req
            .send()
            .await
            .map_err(|e| ApiClientError::Transport(e.to_string()))?;
        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(ApiClientError::Unauthorized(status.as_u16()));
        }
        if !status.is_success() {
            return Err(ApiClientError::Http {
                status: status.as_u16(),
                detail: format!("asset fetch failed ({status})"),
            });
        }
        let ct = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| ApiClientError::Transport(e.to_string()))?;
        Ok((bytes.to_vec(), ct))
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

    pub(crate) async fn patch_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, ApiClientError> {
        self.request_json(Method::PATCH, path, true, Some(body))
            .await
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
        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(ApiClientError::Unauthorized(status.as_u16()));
        }
        if !status.is_success() {
            let detail = resp.text().await.unwrap_or_default();
            return Err(ApiClientError::Http {
                status: status.as_u16(),
                detail,
            });
        }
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

/// Normalize a user-supplied server origin (`http://` or `https://`, stripped trailing `/`).
pub fn normalize_origin(raw: &str) -> Result<String, ApiClientError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(ApiClientError::InvalidOrigin("empty server URL".to_owned()));
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(ApiClientError::InvalidOrigin(
            "server URL must start with http:// or https://".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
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
    use super::{encode_query_component, normalize_origin};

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
        assert!(normalize_origin("ftp://example.org").is_err());
        assert!(normalize_origin("   ").is_err());
    }

    #[test]
    fn encode_query_handles_tags_and_spaces() {
        assert_eq!(
            encode_query_component("@AO3 !@horror"),
            "%40AO3%20%21%40horror"
        );
    }
}
