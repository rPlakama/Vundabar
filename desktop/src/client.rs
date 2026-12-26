//! Async Vundabar HTTP client used by the headless desktop core daemon.
//!
//! Consumes the canonical `/api/v1/*` contract via `vundabar-types` DTOs so the
//! desktop core never duplicates wire schemas.

use std::time::Duration;

use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue, USER_AGENT};
use reqwest::{Client, StatusCode};
use thiserror::Error;
use vundabar_types::{AuthMeResponse, HealthResponse, ReadHomeDto, WatchHomeDto};

use crate::secret::SecretString;
use crate::store::{AuthMode, ServerProfile};

/// User-Agent sent by the Vundabar Desktop Linux client.
pub const DESKTOP_USER_AGENT: &str = concat!("Vundabar-Desktop/", env!("CARGO_PKG_VERSION"));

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
        let ua = HeaderValue::from_static(DESKTOP_USER_AGENT);
        defaults.insert(USER_AGENT, ua);
        let http = Client::builder()
            .default_headers(defaults)
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(12))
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

    /// `GET /api/v1/health` (unauthenticated health probe).
    pub async fn health(&self) -> Result<HealthResponse, ApiClientError> {
        self.get_json("/api/v1/health", false).await
    }

    /// `GET /api/v1/auth/me` (verify credentials and fetch active username).
    pub async fn me(&self) -> Result<AuthMeResponse, ApiClientError> {
        self.get_json("/api/v1/auth/me", true).await
    }

    /// `GET /api/v1/watch/home` (Watch Space home shelves).
    pub async fn watch_home(&self) -> Result<WatchHomeDto, ApiClientError> {
        self.get_json("/api/v1/watch/home", true).await
    }

    /// `GET /api/v1/read/home` (Read Space home shelves).
    pub async fn read_home(&self) -> Result<ReadHomeDto, ApiClientError> {
        self.get_json("/api/v1/read/home", true).await
    }

    async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        with_auth: bool,
    ) -> Result<T, ApiClientError> {
        let url = format!("{}{}", self.origin, path);
        let mut req = self.http.get(&url);
        if with_auth && self.auth_mode == AuthMode::ApiKey && !self.credential.is_empty() {
            let bearer = format!("Bearer {}", self.credential.expose());
            let val = HeaderValue::from_str(&bearer).map_err(|_| {
                ApiClientError::InvalidOrigin("invalid API key header value".to_owned())
            })?;
            req = req.header(AUTHORIZATION, val);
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

#[cfg(test)]
mod tests {
    use super::normalize_origin;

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
}
