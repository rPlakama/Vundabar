//! Opt-in external metadata providers for Read works (manual Identify and
//! opt-in auto-match).
//!
//! Every request goes through the shared [`SafeHttpClient`]. Provider base
//! URLs come from the operator's server settings; when
//! `security.allow_private_provider_endpoints` is enabled the caller builds a
//! client that allowlists **only** that provider's configured `host:port`
//! (loopback mock servers in tests/audit). Untrusted URLs (notably cover art)
//! are always fetched with the strict client and are never allowlisted.
//!
//! Supported providers (six, Luthesca parity):
//! * **AniList** — GraphQL search + `Media(id)` by-id (manga/one-shot/novel).
//! * **MangaDex** — `/manga?title=…` search + `/manga/{id}` by-id.
//! * **MangaUpdates** — `/v1/series/search` + `/v1/series/{id}`.
//! * **RanobeDB** — `/api/v0/books?q=…` search + `/api/v0/series/{id}` by-id.
//! * **OpenLibrary** — `/search.json` + `/works/{id}.json` + ISBN lookup.
//! * **Hardcover** — `/v1/graphql` search/by-id/ISBN; requires a personal API
//!   token (`VUNDABAR_HARDCOVER_API_KEY` via [`ProviderConfig::api_key`]).
//!
//! Direct lookups: a `provider:id` / provider URL sets `provider_id` (by-id
//! fetch; a matching candidate scores `1.0`); an ISBN sets `isbn` (ISBN lookup
//! where the provider supports it). Free-text queries are stripped of
//! `- author` / `by author` / `(year)` hints before reaching providers; the
//! hints feed the matcher instead.
//!
//! Candidates carry a match score computed with [`crate::matcher`] including
//! media-kind alignment; the server re-ranks by score and exposes `cover_url`
//! as a candidate only (never fetched during search).

use vundabar_types::{IdentifyCandidate, MetadataProviderId, ReadWorkKind};

use crate::http_safe::{HttpError, HttpPolicy, MAX_TEXT_BYTES, SafeHttpClient};
use crate::matcher;

mod http;
mod parsers;
use http::{by_id, by_isbn, search_text};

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
    /// Optional personal API token (Hardcover). Never logged or returned to
    /// clients; supplied from `VUNDABAR_HARDCOVER_API_KEY` by the server.
    pub api_key: Option<String>,
}

impl ProviderConfig {
    /// Build a provider config entry (no API key).
    #[must_use]
    pub fn new(id: MetadataProviderId, enabled: bool, base_url: impl Into<String>) -> Self {
        Self {
            id,
            enabled,
            base_url: base_url.into(),
            api_key: None,
        }
    }

    /// Attach an API token (Hardcover). Blank tokens are ignored.
    #[must_use]
    pub fn with_api_key(mut self, api_key: Option<String>) -> Self {
        self.api_key = api_key
            .map(|token| token.trim().to_owned())
            .filter(|token| !token.is_empty());
        self
    }
}

/// Search parameters shared by every provider.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderSearchRequest {
    /// Free-text title (author/year hints already stripped); empty for pure
    /// by-id lookups.
    pub query: String,
    /// Query used for candidate scoring; when empty, [`Self::query`] is used.
    /// Carries `by author` / `(year)` hints that are stripped from the
    /// provider-facing [`Self::query`] but kept for match ranking.
    pub score_query: String,
    /// Local work kind hint (drives AniList formats + kind alignment).
    pub kind: Option<ReadWorkKind>,
    /// Maximum candidates to return; `0` means [`DEFAULT_LIMIT`].
    pub limit: usize,
    /// Explicit provider-native id from `provider:id` / a provider URL.
    pub provider_id: Option<String>,
    /// Normalized ISBN-10/13 when the query was an ISBN lookup.
    pub isbn: Option<String>,
}

impl ProviderSearchRequest {
    /// Request for a plain query string.
    #[must_use]
    pub fn new(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            score_query: String::new(),
            kind: None,
            limit: DEFAULT_LIMIT,
            provider_id: None,
            isbn: None,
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

/// Provider request failure. Messages never contain response bodies,
/// credentials or API keys.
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
    #[error("provider {provider} is not configured")]
    Config { provider: &'static str },
}

impl ProviderError {
    /// True when the failure was an SSRF/private-address rejection.
    #[must_use]
    pub fn is_ssrf(&self) -> bool {
        matches!(self, Self::Http { source, .. } if source.is_ssrf())
    }

    /// Short safe category for diagnostics (`provider_status.error`); never
    /// includes response bodies or credentials.
    #[must_use]
    pub fn category(&self) -> String {
        match self {
            Self::Http { source, .. } => {
                if source.is_ssrf() {
                    "ssrf_blocked".to_owned()
                } else if source.is_too_large() {
                    "response_too_large".to_owned()
                } else {
                    "request_failed".to_owned()
                }
            }
            Self::Status { status, .. } => format!("http_status_{status}"),
            Self::Parse { .. } => "parse".to_owned(),
            Self::Config { .. } => "missing_api_key".to_owned(),
        }
    }
}

/// Per-provider outcome of one search round (for `provider_status`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRun {
    pub provider: MetadataProviderId,
    pub ok: bool,
    pub candidates: usize,
    pub error: Option<String>,
}

/// Aggregated multi-provider search outcome.
#[derive(Debug, Clone, Default)]
pub struct ProviderSearchOutcome {
    pub candidates: Vec<IdentifyCandidate>,
    /// Providers that failed for an upstream/parse/SSRF reason. A missing
    /// optional API key is reported in `runs` (`missing_api_key`) but is not an
    /// upstream failure.
    pub failed: Vec<MetadataProviderId>,
    /// Every queried provider in configuration order.
    pub runs: Vec<ProviderRun>,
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
    let provider_id = req
        .provider_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    let isbn = req
        .isbn
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let (mut candidates, mode) = if let Some(id) = provider_id {
        let candidates = by_id(client, cfg, base, id, limit).await?;
        (candidates, LookupMode::Id(id))
    } else if let Some(isbn) = isbn {
        let candidates = by_isbn(client, cfg, base, isbn, limit).await?;
        (candidates, LookupMode::Isbn)
    } else {
        let candidates = search_text(client, cfg, base, req, limit).await?;
        (candidates, LookupMode::Text)
    };
    candidates.truncate(limit);
    let scoring_query = if req.score_query.trim().is_empty() {
        req.query.as_str()
    } else {
        req.score_query.as_str()
    };
    for candidate in &mut candidates {
        candidate.score = match mode {
            LookupMode::Id(id) if candidate.provider_id == id => 1.0,
            LookupMode::Isbn => 1.0,
            _ => matcher::score_candidate_with_context(
                scoring_query,
                candidate,
                req.kind,
                provider_id,
            ),
        };
    }
    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.provider_id.cmp(&b.provider_id))
    });
    Ok(candidates)
}

enum LookupMode<'a> {
    Text,
    Id(&'a str),
    Isbn,
}

/// Search every enabled provider in configuration order. Failures are recorded
/// in `failed`/`runs` and never abort the remaining providers.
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
            Ok(mut candidates) => {
                outcome.runs.push(ProviderRun {
                    provider: cfg.id,
                    ok: true,
                    candidates: candidates.len(),
                    error: None,
                });
                outcome.candidates.append(&mut candidates);
            }
            Err(err) => {
                let category = err.category();
                if matches!(err, ProviderError::Config { .. }) {
                    // Optional key not configured: report it, do not count it
                    // as an upstream failure or make a request.
                    tracing::info!(
                        provider = cfg.id.as_str(),
                        "metadata provider skipped: not configured"
                    );
                } else {
                    tracing::warn!(
                        provider = cfg.id.as_str(),
                        error = %err,
                        "metadata provider search failed"
                    );
                    outcome.failed.push(cfg.id);
                }
                outcome.runs.push(ProviderRun {
                    provider: cfg.id,
                    ok: false,
                    candidates: 0,
                    error: Some(category),
                });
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_providers::http::{
        encode_query, hardcover_token, hardcover_url, join_url, mangaupdates_base, ranobedb_base,
    };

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

    #[test]
    fn provider_base_urls_are_normalised() {
        assert_eq!(
            ranobedb_base("https://ranobedb.org"),
            "https://ranobedb.org/api/v0"
        );
        assert_eq!(
            ranobedb_base("https://ranobedb.org/"),
            "https://ranobedb.org/api/v0"
        );
        assert_eq!(
            ranobedb_base("https://ranobedb.org/api/v0"),
            "https://ranobedb.org/api/v0"
        );
        assert_eq!(
            ranobedb_base("https://ranobedb.org/api"),
            "https://ranobedb.org/api/v0"
        );
        assert_eq!(
            mangaupdates_base("https://api.mangaupdates.com"),
            "https://api.mangaupdates.com/v1"
        );
        assert_eq!(
            mangaupdates_base("https://api.mangaupdates.com/v1/"),
            "https://api.mangaupdates.com/v1"
        );
        assert_eq!(
            hardcover_url("https://api.hardcover.app"),
            "https://api.hardcover.app/v1/graphql"
        );
        assert_eq!(
            hardcover_url("https://api.hardcover.app/v1/graphql"),
            "https://api.hardcover.app/v1/graphql"
        );
        assert_eq!(
            join_url("https://openlibrary.org/", "/works/OL1W.json"),
            "https://openlibrary.org/works/OL1W.json"
        );
    }

    #[test]
    fn error_categories_are_safe_and_stable() {
        assert_eq!(
            ProviderError::Status {
                provider: "hardcover",
                status: 401
            }
            .category(),
            "http_status_401"
        );
        assert_eq!(
            ProviderError::Parse {
                provider: "anilist"
            }
            .category(),
            "parse"
        );
        assert_eq!(
            ProviderError::Config {
                provider: "hardcover"
            }
            .category(),
            "missing_api_key"
        );
    }

    #[test]
    fn api_key_config_trims_and_ignores_blank() {
        let config = ProviderConfig::new(MetadataProviderId::Hardcover, true, "https://x")
            .with_api_key(Some("  tok  ".to_owned()));
        assert_eq!(config.api_key.as_deref(), Some("tok"));
        let blank = ProviderConfig::new(MetadataProviderId::Hardcover, true, "https://x")
            .with_api_key(Some("   ".to_owned()));
        assert_eq!(blank.api_key, None);
        assert!(matches!(
            hardcover_token(&blank),
            Err(ProviderError::Config { .. })
        ));
    }
}
