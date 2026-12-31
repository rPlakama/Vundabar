//! Shared SSRF-safe HTTP client (W0-S4).
//!
//! Every external fetch in Vundabar (metadata providers, cover art, AO3, RSS,
//! image caches) goes through this module — never an ad-hoc `reqwest::Client`.
//!
//! Safety properties:
//! 1. Only `http`/`https` URLs are accepted; `file:`, `data:`, `ftp:` etc. are
//!    rejected.
//! 2. Redirects are **never** followed automatically (`Policy::none()`); each
//!    hop is validated again before connecting.
//! 3. The hostname is resolved and **every** resolved IP must be public;
//!    loopback, private, link-local, metadata (`169.254.169.254`), CGNAT,
//!    multicast, unspecified and IPv4-mapped IPv6 ranges are blocked.
//! 4. The validated IP is pinned on the HTTP client (`ClientBuilder::resolve`)
//!    so a second DNS answer cannot rebind the connection to a private host.
//! 5. Response bodies are streamed with `response.chunk()` and aborted as soon
//!    as the configured byte cap is exceeded — chunked responses without a
//!    `Content-Length` cannot cause unbounded buffering.
//!
//! Explicitly configured operator endpoints on loopback (e.g. a local Ollama
//! or LibreTranslate instance) are supported through an exact `host:port`
//! allowlist; those entries bypass only the private-IP check for that exact
//! authority. Untrusted URLs can never be allowlisted implicitly.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use reqwest::header::{HeaderMap, LOCATION};
use serde_json::Value;
use url::Url;

/// Maximum bytes buffered for an image/cover fetch.
pub const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;
/// Maximum bytes buffered for a text/HTML/JSON fetch.
pub const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;
/// Maximum redirect hops followed manually.
pub const MAX_REDIRECTS: usize = 5;
/// Default request timeout.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);
/// Maximum cached per-pin `reqwest::Client` instances held by one `SafeHttpClient`.
const MAX_CACHED_CLIENTS: usize = 64;
/// Upper bound on upfront body `Vec::with_capacity` hint from `Content-Length`.
const MAX_PREALLOC_BYTES: usize = 64 * 1024;

/// Error kinds surfaced by the safe client. None of them include response
/// bodies or request headers, so credentials never leak into logs.
#[derive(Debug, Clone, thiserror::Error)]
pub enum HttpError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("blocked URL scheme '{0}' (only http/https are allowed)")]
    BlockedScheme(String),
    #[error("blocked private/non-public address {addr} for host '{host}'")]
    BlockedAddress { host: String, addr: String },
    #[error("host '{0}' did not resolve to any address")]
    Unresolvable(String),
    #[error("too many redirects (limit {0})")]
    TooManyRedirects(usize),
    #[error("response body exceeded the {limit}-byte cap")]
    TooLarge { limit: usize },
    #[error("request failed: {0}")]
    Request(String),
}

impl HttpError {
    /// True when the error is an SSRF/private-network rejection.
    #[must_use]
    pub fn is_ssrf(&self) -> bool {
        matches!(self, Self::BlockedAddress { .. } | Self::BlockedScheme(_))
    }

    /// True when the error is a body-cap rejection.
    #[must_use]
    pub fn is_too_large(&self) -> bool {
        matches!(self, Self::TooLarge { .. })
    }
}

/// Fetch policy. Constructed once per consumer and shared.
#[derive(Debug, Clone)]
pub struct HttpPolicy {
    /// Exact `host:port` authorities explicitly permitted to resolve to a
    /// private/loopback address (operator-configured local endpoints).
    pub allow_private_hosts: Vec<String>,
    /// Maximum bytes buffered for a response body.
    pub max_bytes: usize,
    /// Total timeout per request.
    pub timeout: Duration,
    /// Honest User-Agent sent on every request.
    pub user_agent: String,
    /// Maximum manual redirect hops.
    pub max_redirects: usize,
}

impl HttpPolicy {
    /// Strict policy for untrusted external URLs (metadata, AO3, artwork).
    #[must_use]
    pub fn strict(user_agent: impl Into<String>) -> Self {
        Self {
            allow_private_hosts: Vec::new(),
            max_bytes: MAX_TEXT_BYTES,
            timeout: DEFAULT_TIMEOUT,
            user_agent: user_agent.into(),
            max_redirects: MAX_REDIRECTS,
        }
    }

    /// Policy for explicitly configured operator endpoints (local LLM /
    /// translation servers). Only the listed authorities may be private.
    #[must_use]
    pub fn operator(
        user_agent: impl Into<String>,
        allow_private_hosts: Vec<String>,
        max_bytes: usize,
    ) -> Self {
        Self {
            allow_private_hosts,
            max_bytes,
            timeout: DEFAULT_TIMEOUT,
            user_agent: user_agent.into(),
            max_redirects: MAX_REDIRECTS,
        }
    }

    /// Override the response byte cap.
    #[must_use]
    pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Override the timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// A validated request target after DNS resolution + IP policy checks.
#[derive(Debug, Clone)]
pub struct ValidatedTarget {
    pub url: Url,
    /// Hostname exactly as used for SNI/Host headers.
    pub host: String,
    /// Pinned socket address to connect to (`None` for literal-IP URLs).
    pub pinned: Option<SocketAddr>,
    /// Whether the private-network bypass applied (operator allowlist only).
    pub allow_private: bool,
}

/// Response returned by [`SafeHttpClient`].
#[derive(Debug, Clone)]
pub struct FetchedResponse {
    pub status: u16,
    pub final_url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl FetchedResponse {
    /// Lossy UTF-8 body text.
    #[must_use]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Case-insensitive header lookup (first value).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        let needle = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&needle))
            .map(|(_, v)| v.as_str())
    }

    /// Content-Type header without parameters (lowercased).
    #[must_use]
    pub fn content_type(&self) -> Option<String> {
        self.header("content-type").map(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
    }

    /// Parse the body as JSON.
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, serde_json::Error> {
        serde_json::from_slice(&self.body)
    }

    /// True for 2xx status.
    #[must_use]
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ClientCacheKey {
    /// Shared pool for literal-IP URLs (no DNS resolution performed).
    Literal,
    /// Per-(lowercased host, pinned socket address) pool so DNS pinning
    /// stays strictly enforced on every hop.
    Pinned { host: String, addr: SocketAddr },
}

impl ClientCacheKey {
    fn for_target(target: &ValidatedTarget) -> Self {
        match target.pinned {
            Some(addr) => Self::Pinned {
                host: target.host.to_ascii_lowercase(),
                addr,
            },
            None => Self::Literal,
        }
    }
}

/// Bounded LRU cache of `reqwest::Client` pools keyed by pinned destination.
#[derive(Default)]
struct ClientCache {
    entries: Vec<(ClientCacheKey, reqwest::Client)>,
}

impl ClientCache {
    fn get(&mut self, key: &ClientCacheKey) -> Option<reqwest::Client> {
        let pos = self.entries.iter().position(|(k, _)| k == key)?;
        let entry = self.entries.remove(pos);
        let client = entry.1.clone();
        self.entries.push(entry);
        Some(client)
    }

    fn insert(&mut self, key: ClientCacheKey, client: reqwest::Client) -> reqwest::Client {
        if let Some(existing) = self.get(&key) {
            return existing;
        }
        if self.entries.len() >= MAX_CACHED_CLIENTS {
            self.entries.remove(0);
        }
        self.entries.push((key, client.clone()));
        client
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Shared SSRF-safe HTTP client.
#[derive(Clone)]
pub struct SafeHttpClient {
    policy: HttpPolicy,
    clients: Arc<Mutex<ClientCache>>,
}

impl std::fmt::Debug for SafeHttpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cached_clients = self.clients.lock().entries.len();
        f.debug_struct("SafeHttpClient")
            .field("policy", &self.policy)
            .field("cached_clients", &cached_clients)
            .finish()
    }
}

impl SafeHttpClient {
    /// Build a client with the given policy.
    #[must_use]
    pub fn new(policy: HttpPolicy) -> Self {
        Self {
            policy,
            clients: Arc::new(Mutex::new(ClientCache::default())),
        }
    }

    /// Strict client for untrusted external URLs.
    #[must_use]
    pub fn strict(user_agent: impl Into<String>) -> Self {
        Self::new(HttpPolicy::strict(user_agent))
    }

    /// Current policy.
    #[must_use]
    pub fn policy(&self) -> &HttpPolicy {
        &self.policy
    }

    /// Validate a URL: scheme, host, DNS resolution, IP policy and pinning.
    pub async fn validate_target(&self, raw: &str) -> Result<ValidatedTarget, HttpError> {
        let url = Url::parse(raw).map_err(|e| HttpError::InvalidUrl(e.to_string()))?;
        let scheme = url.scheme().to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return Err(HttpError::BlockedScheme(scheme));
        }
        let host = url
            .host_str()
            .filter(|h| !h.is_empty())
            .ok_or_else(|| HttpError::InvalidUrl("URL has no host".into()))?
            .to_owned();
        let port = url
            .port_or_known_default()
            .unwrap_or(if scheme == "https" { 443 } else { 80 });
        let authority = format!("{}:{}", host.to_ascii_lowercase(), port);
        let allow_private = self
            .policy
            .allow_private_hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(&authority));

        // Literal IP hosts need no DNS lookup.
        if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
            if !allow_private && !is_public_ip(ip) {
                return Err(HttpError::BlockedAddress {
                    host: host.clone(),
                    addr: ip.to_string(),
                });
            }
            return Ok(ValidatedTarget {
                url,
                host,
                pinned: None,
                allow_private,
            });
        }

        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|_| HttpError::Unresolvable(host.clone()))?
            .collect();
        if addrs.is_empty() {
            return Err(HttpError::Unresolvable(host));
        }
        if !allow_private {
            for addr in &addrs {
                if !is_public_ip(addr.ip()) {
                    return Err(HttpError::BlockedAddress {
                        host: host.clone(),
                        addr: addr.ip().to_string(),
                    });
                }
            }
        }
        // Prefer IPv4 (widest reachability), then pin the chosen address.
        let pinned = addrs
            .iter()
            .find(|a| a.is_ipv4())
            .or_else(|| addrs.first())
            .copied();
        Ok(ValidatedTarget {
            url,
            host,
            pinned,
            allow_private,
        })
    }

    fn client_for(&self, target: &ValidatedTarget) -> Result<reqwest::Client, HttpError> {
        let key = ClientCacheKey::for_target(target);
        if let Some(cached) = self.clients.lock().get(&key) {
            return Ok(cached);
        }
        let built = self.build_client(target)?;
        Ok(self.clients.lock().insert(key, built))
    }

    fn build_client(&self, target: &ValidatedTarget) -> Result<reqwest::Client, HttpError> {
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(self.policy.timeout)
            .user_agent(&self.policy.user_agent)
            .gzip(true);
        if let Some(addr) = target.pinned {
            builder = builder.resolve(&target.host, addr);
        }
        builder
            .build()
            .map_err(|e| HttpError::Request(e.to_string()))
    }

    /// Issue a GET request with optional extra headers.
    pub async fn get(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<FetchedResponse, HttpError> {
        self.request("GET", url, headers, None).await
    }

    /// Issue a POST with a JSON body.
    pub async fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &Value,
    ) -> Result<FetchedResponse, HttpError> {
        let encoded = serde_json::to_vec(body).map_err(|e| HttpError::InvalidUrl(e.to_string()))?;
        let mut owned: Vec<(String, String)> = headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        owned.push(("content-type".to_owned(), "application/json".to_owned()));
        self.request_owned("POST", url, &owned, Some(encoded)).await
    }

    /// Issue a request with an arbitrary method, headers and optional raw body.
    pub async fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<(&str, Vec<u8>)>,
    ) -> Result<FetchedResponse, HttpError> {
        let mut owned: Vec<(String, String)> = headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let body = body.map(|(ct, bytes)| {
            owned.push(("content-type".to_owned(), ct.to_owned()));
            bytes
        });
        self.request_owned(method, url, &owned, body).await
    }

    /// Issue a single-hop request without following redirects (returning `3xx`
    /// status, `location`, and `set-cookie` headers directly to the caller).
    /// Still enforces full SSRF validation, DNS pinning, timeouts, and byte cap.
    pub async fn request_once(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<(&str, Vec<u8>)>,
    ) -> Result<FetchedResponse, HttpError> {
        let target = self.validate_target(url).await?;
        let client = self.client_for(&target)?;
        let http_method = reqwest::Method::from_bytes(method.to_ascii_uppercase().as_bytes())
            .map_err(|e| HttpError::Request(e.to_string()))?;
        let mut request = client.request(http_method, target.url.clone());
        for (k, v) in headers {
            request = request.header(*k, *v);
        }
        if let Some((ct, bytes)) = body {
            request = request.header("content-type", ct).body(bytes);
        }
        let response = request
            .send()
            .await
            .map_err(|e| HttpError::Request(e.to_string()))?;
        let status = response.status();
        let resp_headers = header_pairs(response.headers());
        let out_body = read_bounded_body(response, self.policy.max_bytes).await?;
        Ok(FetchedResponse {
            status: status.as_u16(),
            final_url: target.url.to_string(),
            headers: resp_headers,
            body: out_body,
        })
    }

    async fn request_owned(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<Vec<u8>>,
    ) -> Result<FetchedResponse, HttpError> {
        let mut current = Url::parse(url).map_err(|e| HttpError::InvalidUrl(e.to_string()))?;
        let mut current_method = method.to_ascii_uppercase();
        let mut current_body = body;
        let max_redirects = self.policy.max_redirects;

        for hop in 0..=max_redirects {
            let target = self.validate_target(current.as_str()).await?;
            let client = self.client_for(&target)?;
            let http_method = reqwest::Method::from_bytes(current_method.as_bytes())
                .map_err(|e| HttpError::Request(e.to_string()))?;
            let mut request = client.request(http_method, target.url.clone());
            // Forward every explicit header (including `content-type` added by
            // `post_json`/`request` for a body). Never drop it: providers such
            // as AniList GraphQL and AO3 POSTs reject bodies without it.
            for (k, v) in headers {
                request = request.header(k.as_str(), v.as_str());
            }
            if let Some(bytes) = current_body.take() {
                request = request.body(bytes);
            }
            let response = request
                .send()
                .await
                .map_err(|e| HttpError::Request(e.to_string()))?;
            let status = response.status();

            if status.is_redirection() {
                if hop == max_redirects {
                    return Err(HttpError::TooManyRedirects(max_redirects));
                }
                let location = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| HttpError::Request("redirect without Location".into()))?;
                let next = target
                    .url
                    .join(location)
                    .map_err(|e| HttpError::InvalidUrl(e.to_string()))?;
                // 301/302/303 historically turn POST into GET; 307/308 keep it.
                if matches!(status.as_u16(), 301..=303)
                    && current_method != "GET"
                    && current_method != "HEAD"
                {
                    current_method = "GET".to_owned();
                }
                current = next;
                continue;
            }

            let headers = header_pairs(response.headers());
            let body = read_bounded_body(response, self.policy.max_bytes).await?;
            return Ok(FetchedResponse {
                status: status.as_u16(),
                final_url: target.url.to_string(),
                headers,
                body,
            });
        }
        Err(HttpError::TooManyRedirects(max_redirects))
    }
}

async fn read_bounded_body(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, HttpError> {
    let advertised = response.content_length();
    if let Some(len) = advertised
        && len > u64::try_from(max_bytes).unwrap_or(u64::MAX)
    {
        return Err(HttpError::TooLarge { limit: max_bytes });
    }
    let mut body = match advertised.and_then(|l| usize::try_from(l).ok()) {
        Some(len) => Vec::with_capacity(len.min(max_bytes).min(MAX_PREALLOC_BYTES)),
        None => Vec::new(),
    };
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| HttpError::Request(e.to_string()))?
    {
        if body.len().saturating_add(chunk.len()) > max_bytes {
            return Err(HttpError::TooLarge { limit: max_bytes });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn header_pairs(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .filter_map(|(k, v)| {
            let value = v.to_str().ok()?;
            Some((k.as_str().to_ascii_lowercase(), value.to_owned()))
        })
        .collect()
}

/// Extract the normalized `host:port` authority from a base URL.
#[must_use]
pub fn authority_of(base_url: &str) -> Option<String> {
    let parsed = Url::parse(base_url.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let port = parsed.port_or_known_default()?;
    Some(format!("{host}:{port}"))
}

/// Build the HTTP client for one configured provider endpoint using
/// [`DEFAULT_TIMEOUT`] and [`MAX_TEXT_BYTES`].
///
/// When `allow_private` is true and `base_url` parses to a valid `host:port`
/// authority, only that exact authority is added to the operator allowlist;
/// otherwise a strict SSRF-safe client is returned.
#[must_use]
pub fn client_for_provider(
    user_agent: &str,
    base_url: &str,
    allow_private: bool,
) -> SafeHttpClient {
    client_for_provider_with_timeout(user_agent, base_url, allow_private, DEFAULT_TIMEOUT)
}

/// Build the HTTP client for one configured provider endpoint with an explicit
/// request timeout and [`MAX_TEXT_BYTES`].
#[must_use]
pub fn client_for_provider_with_timeout(
    user_agent: &str,
    base_url: &str,
    allow_private: bool,
    timeout: Duration,
) -> SafeHttpClient {
    let policy = if allow_private && let Some(authority) = authority_of(base_url) {
        HttpPolicy::operator(user_agent, vec![authority], MAX_TEXT_BYTES)
    } else {
        HttpPolicy::strict(user_agent)
    };
    SafeHttpClient::new(policy.with_timeout(timeout))
}

pub use ip::is_public_ip;
pub use mime::{base_mime, canonical_raster_mime, is_raster_image_mime, sniff_image_mime};

pub mod ip;
pub mod mime;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
