//! Opt-in external metadata providers for Read works (manual Identify).
//!
//! Every request goes through the shared [`SafeHttpClient`]. Provider base
//! URLs come from the operator's server settings; when
//! `security.allow_private_provider_endpoints` is enabled the caller builds a
//! client that allowlists **only** that provider's configured `host:port`
//! (loopback mock servers in tests/audit). Untrusted URLs (notably cover art)
//! are always fetched with the strict client and are never allowlisted.
//!
//! Providers are ordered `OpenLibrary`, `AniList`, `MangaDex`, `MangaUpdates`,
//! `RanobeDB`, `Hardcover`. OpenLibrary and AniList shapes are exercised by the
//! server integration tests; the remaining providers implement best-effort real
//! endpoints and never fail the whole Identify search when one is down.
//!
//! Candidates carry a match score computed with [`crate::matcher`]; the server
//! re-ranks by score and exposes `cover_url` as a candidate only (never fetched
//! during search).

use serde_json::{Value, json};
use vundabar_types::{IdentifyCandidate, MetadataProviderId, ReadWorkKind};

use crate::http_safe::{HttpError, HttpPolicy, MAX_TEXT_BYTES, SafeHttpClient};
use crate::matcher;

/// Default number of candidates requested per provider.
pub const DEFAULT_LIMIT: usize = 10;
/// Hard cap on candidates requested from any provider.
pub const MAX_LIMIT: usize = 25;

/// One provider entry as configured in `server_settings.metadata_providers`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderConfig {
    pub id: MetadataProviderId,
    pub enabled: bool,
    pub base_url: String,
}

impl ProviderConfig {
    /// Build a provider config entry.
    #[must_use]
    pub fn new(id: MetadataProviderId, enabled: bool, base_url: impl Into<String>) -> Self {
        Self {
            id,
            enabled,
            base_url: base_url.into(),
        }
    }
}

/// Search parameters shared by every provider.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderSearchRequest {
    /// Free-text title (optionally with author/year hints).
    pub query: String,
    /// Local work kind hint (providers may ignore it).
    pub kind: Option<ReadWorkKind>,
    /// Maximum candidates to return; `0` means [`DEFAULT_LIMIT`].
    pub limit: usize,
}

impl ProviderSearchRequest {
    /// Request for a plain query string.
    #[must_use]
    pub fn new(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            kind: None,
            limit: DEFAULT_LIMIT,
        }
    }

    /// Clamp the requested limit into `1..=MAX_LIMIT`.
    #[must_use]
    pub fn effective_limit(&self) -> usize {
        if self.limit == 0 {
            DEFAULT_LIMIT
        } else {
            self.limit.min(MAX_LIMIT)
        }
    }
}

/// Provider request failure. Messages never contain response bodies or
/// credentials.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("provider {provider} request failed: {source}")]
    Http {
        provider: &'static str,
        #[source]
        source: HttpError,
    },
    #[error("provider {provider} returned HTTP {status}")]
    Status { provider: &'static str, status: u16 },
    #[error("provider {provider} response could not be parsed")]
    Parse { provider: &'static str },
}

impl ProviderError {
    /// True when the failure was an SSRF/private-address rejection.
    #[must_use]
    pub fn is_ssrf(&self) -> bool {
        matches!(self, Self::Http { source, .. } if source.is_ssrf())
    }
}

/// Aggregated multi-provider search outcome.
#[derive(Debug, Clone, Default)]
pub struct ProviderSearchOutcome {
    pub candidates: Vec<IdentifyCandidate>,
    /// Providers that failed (logged by the caller; never fatal).
    pub failed: Vec<MetadataProviderId>,
}

/// Extract the normalized `host:port` authority from a base URL.
#[must_use]
pub fn authority_of(base_url: &str) -> Option<String> {
    let parsed = url::Url::parse(base_url.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let port = parsed.port_or_known_default()?;
    Some(format!("{host}:{port}"))
}

/// Build the HTTP client for one configured provider.
///
/// Only when `allow_private` is true AND the authority parses does the client
/// allowlist exactly the configured provider authority; otherwise it is the
/// strict SSRF-safe client.
#[must_use]
pub fn client_for_provider(
    user_agent: &str,
    base_url: &str,
    allow_private: bool,
) -> SafeHttpClient {
    if allow_private && let Some(authority) = authority_of(base_url) {
        return SafeHttpClient::new(HttpPolicy::operator(
            user_agent,
            vec![authority],
            MAX_TEXT_BYTES,
        ));
    }
    SafeHttpClient::strict(user_agent)
}

/// Search one provider and return scored candidates, best first.
pub async fn search_provider(
    client: &SafeHttpClient,
    cfg: &ProviderConfig,
    req: &ProviderSearchRequest,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let base = cfg.base_url.trim().trim_end_matches('/');
    let limit = req.effective_limit();
    let mut candidates = match cfg.id {
        MetadataProviderId::Openlibrary => openlibrary(client, base, req, limit).await?,
        MetadataProviderId::Anilist => anilist(client, base, req, limit).await?,
        MetadataProviderId::Mangadex => mangadex(client, base, req, limit).await?,
        MetadataProviderId::Mangaupdates => mangaupdates(client, base, req, limit).await?,
        MetadataProviderId::Ranobedb => ranobedb(client, base, req, limit).await?,
        MetadataProviderId::Hardcover => hardcover(client, base, req, limit).await?,
    };
    candidates.truncate(limit);
    for candidate in &mut candidates {
        candidate.score = matcher::score_candidate(&req.query, candidate);
    }
    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.provider_id.cmp(&b.provider_id))
    });
    Ok(candidates)
}

/// Search every enabled provider in configuration order. Failures are recorded
/// in `failed` and never abort the remaining providers.
pub async fn search_enabled_providers(
    user_agent: &str,
    configs: &[ProviderConfig],
    req: &ProviderSearchRequest,
    allow_private: bool,
) -> ProviderSearchOutcome {
    let mut outcome = ProviderSearchOutcome::default();
    for cfg in configs.iter().filter(|cfg| cfg.enabled) {
        let client = client_for_provider(user_agent, &cfg.base_url, allow_private);
        match search_provider(&client, cfg, req).await {
            Ok(mut candidates) => outcome.candidates.append(&mut candidates),
            Err(err) => {
                tracing::warn!(
                    provider = cfg.id.as_str(),
                    error = %err,
                    "metadata provider search failed"
                );
                outcome.failed.push(cfg.id);
            }
        }
    }
    outcome.candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.provider.as_str().cmp(b.provider.as_str()))
            .then_with(|| a.provider_id.cmp(&b.provider_id))
    });
    outcome
}

// ---------------------------------------------------------------------------
// Provider implementations
// ---------------------------------------------------------------------------

async fn get_json(
    client: &SafeHttpClient,
    provider: &'static str,
    url: &str,
) -> Result<Value, ProviderError> {
    let response = client
        .get(url, &[("accept", "application/json")])
        .await
        .map_err(|source| ProviderError::Http { provider, source })?;
    if !response.is_success() {
        return Err(ProviderError::Status {
            provider,
            status: response.status,
        });
    }
    response
        .json::<Value>()
        .map_err(|_| ProviderError::Parse { provider })
}

async fn post_json(
    client: &SafeHttpClient,
    provider: &'static str,
    url: &str,
    body: &Value,
) -> Result<Value, ProviderError> {
    let response = client
        .post_json(url, &[("accept", "application/json")], body)
        .await
        .map_err(|source| ProviderError::Http { provider, source })?;
    if !response.is_success() {
        return Err(ProviderError::Status {
            provider,
            status: response.status,
        });
    }
    response
        .json::<Value>()
        .map_err(|_| ProviderError::Parse { provider })
}

async fn openlibrary(
    client: &SafeHttpClient,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let url = format!(
        "{base}/search.json?q={}&limit={limit}",
        encode_query(&req.query)
    );
    let value = get_json(client, "openlibrary", &url).await?;
    Ok(parse_openlibrary(&value, limit))
}

async fn anilist(
    client: &SafeHttpClient,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let url = format!("{base}/");
    let body = json!({
        "query": "query ($search: String, $page: Int, $perPage: Int) { Page(page: $page, perPage: $perPage) { media(search: $search, type: MANGA, sort: SEARCH_MATCH) { id title { romaji english native } description(asHtml: false) startDate { year } coverImage { large medium } staff(perPage: 2) { nodes { name { full } } } } } }",
        "variables": { "search": req.query, "page": 1, "perPage": limit }
    });
    let value = post_json(client, "anilist", &url, &body).await?;
    Ok(parse_anilist(&value, limit))
}

async fn mangadex(
    client: &SafeHttpClient,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let url = format!(
        "{base}/manga?title={}&limit={limit}&includes[]=author&includes[]=cover_art",
        encode_query(&req.query)
    );
    let value = get_json(client, "mangadex", &url).await?;
    Ok(parse_mangadex(&value, limit))
}

async fn mangaupdates(
    client: &SafeHttpClient,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let url = format!("{base}/v1/series/search");
    let body = json!({
        "search": req.query,
        "stype": "title",
        "page": 1,
        "perpage": limit,
    });
    let value = post_json(client, "mangaupdates", &url, &body).await?;
    Ok(parse_mangaupdates(&value, limit))
}

async fn ranobedb(
    client: &SafeHttpClient,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let url = format!(
        "{base}/api/books?q={}&limit={limit}&page=1",
        encode_query(&req.query)
    );
    let value = get_json(client, "ranobedb", &url).await?;
    Ok(parse_ranobedb(&value, limit))
}

async fn hardcover(
    client: &SafeHttpClient,
    base: &str,
    req: &ProviderSearchRequest,
    limit: usize,
) -> Result<Vec<IdentifyCandidate>, ProviderError> {
    let url = format!("{base}/v1/graphql");
    let body = json!({
        "query": "query ($q: String!, $limit: Int!) { search(query: $q, per_page: $limit, page: 1) { results { hits { document { id title description release_year image { url } contributions { author { name } } } } } } }",
        "variables": { "q": req.query, "limit": limit }
    });
    let value = post_json(client, "hardcover", &url, &body).await?;
    Ok(parse_hardcover(&value, limit))
}

mod parsers;

use parsers::{
    parse_anilist, parse_hardcover, parse_mangadex, parse_mangaupdates, parse_openlibrary,
    parse_ranobedb,
};

/// Percent-encode a query-string component (`+` for spaces).
fn encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            other => {
                out.push('%');
                out.push_str(&format!("{other:02X}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authority_and_operator_client_only_allow_configured_host() {
        assert_eq!(
            authority_of("http://127.0.0.1:5000/api/").as_deref(),
            Some("127.0.0.1:5000")
        );
        assert_eq!(
            authority_of("https://openlibrary.org").as_deref(),
            Some("openlibrary.org:443")
        );
        assert_eq!(authority_of("not a url"), None);

        let strict = client_for_provider("Vundabar/test", "http://127.0.0.1:5000", false);
        assert!(strict.policy().allow_private_hosts.is_empty());
        let operator = client_for_provider("Vundabar/test", "http://127.0.0.1:5000", true);
        assert_eq!(
            operator.policy().allow_private_hosts,
            vec!["127.0.0.1:5000".to_owned()]
        );
    }

    #[test]
    fn query_encoding_is_url_safe() {
        assert_eq!(encode_query("Dune Messiah"), "Dune+Messiah");
        assert_eq!(encode_query("café & co"), "caf%C3%A9+%26+co");
        assert_eq!(encode_query("a/b?c=d"), "a%2Fb%3Fc%3Dd");
    }

    #[test]
    fn effective_limit_clamps() {
        assert_eq!(
            ProviderSearchRequest::new("x").effective_limit(),
            DEFAULT_LIMIT
        );
        let mut req = ProviderSearchRequest::new("x");
        req.limit = 500;
        assert_eq!(req.effective_limit(), MAX_LIMIT);
    }
}
