//! Opt-in online metadata providers for the Watch space (AniList GraphQL and
//! TMDB-style REST search).
//!
//! Providers are strictly **opt-in**: the Watch scanner never calls them, so an
//! unreachable, slow or misconfigured provider can never block or delay a
//! scan. A caller (manual identify / future admin action) constructs a
//! [`WatchProviderClient`] and searches; results are mapped to
//! [`ProviderCandidate`]s and can be turned into [`NfoData`] via
//! [`candidate_to_nfo`].
//!
//! Every request goes through the shared SSRF-safe client (`http_safe`):
//! public providers use `HttpPolicy::strict`; only an explicitly configured
//! operator/self-hosted mock endpoint is allowlisted, and only when
//! `security.allow_private_provider_endpoints` is enabled. Candidate cover
//! URLs are **always** fetched with the strict client ([`fetch_cover`]) — an
//! attacker-controlled cover URL can never reach loopback/private ranges.
//! Errors are sanitized: no request URL (which may carry an API key) is ever
//! embedded in an error or log line.

use std::time::Duration;

use serde_json::Value;
use url::Url;

use crate::http_safe::{HttpError, HttpPolicy, MAX_IMAGE_BYTES, MAX_TEXT_BYTES, SafeHttpClient};
use crate::nfo::NfoData;

/// Default AniList GraphQL endpoint.
pub const ANILIST_ENDPOINT: &str = "https://graphql.anilist.co";
/// Default TMDB v3 REST base URL.
pub const TMDB_ENDPOINT: &str = "https://api.themoviedb.org/3";
/// Maximum candidates returned by one search.
pub const MAX_RESULTS: usize = 10;
/// Provider request timeout.
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(12);

const ANILIST_SEARCH_QUERY: &str = r#"query ($search: String, $page: Int, $perPage: Int) {
  Page(page: $page, perPage: $perPage) {
    media(search: $search, type: ANIME, sort: SEARCH_MATCH) {
      id
      title { romaji english native }
      startDate { year }
      description(asHtml: false)
      coverImage { large medium }
      bannerImage
      averageScore
      genres
    }
  }
}"#;

/// Supported Watch metadata providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchProvider {
    AniList,
    Tmdb,
    Imdb,
    TvMaze,
    Omdb,
    Jikan,
}

impl WatchProvider {
    /// Stable wire/config name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AniList => "anilist",
            Self::Tmdb => "tmdb",
            Self::Imdb => "imdb",
            Self::TvMaze => "tvmaze",
            Self::Omdb => "omdb",
            Self::Jikan => "jikan",
        }
    }

    /// Parse a config provider name (`anilist` | `tmdb` | `imdb` | `tvmaze` | `omdb` | `jikan`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "anilist" => Some(Self::AniList),
            "tmdb" => Some(Self::Tmdb),
            "imdb" => Some(Self::Imdb),
            "tvmaze" => Some(Self::TvMaze),
            "omdb" => Some(Self::Omdb),
            "jikan" => Some(Self::Jikan),
            _ => None,
        }
    }
}

/// Operator configuration for one provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchProviderConfig {
    pub provider: WatchProvider,
    /// GraphQL endpoint (AniList) or REST API base URL (TMDB).
    pub base_url: String,
    /// API key / bearer token; never logged or embedded in errors.
    pub api_key: Option<String>,
    /// Opt-in switch; disabled providers are never queried.
    pub enabled: bool,
}

impl WatchProviderConfig {
    /// Disabled AniList config with the public endpoint.
    #[must_use]
    pub fn anilist(api_key: Option<String>) -> Self {
        Self {
            provider: WatchProvider::AniList,
            base_url: ANILIST_ENDPOINT.to_owned(),
            api_key,
            enabled: false,
        }
    }

    /// Disabled TMDB config with the public endpoint.
    #[must_use]
    pub fn tmdb(api_key: Option<String>) -> Self {
        Self {
            provider: WatchProvider::Tmdb,
            base_url: TMDB_ENDPOINT.to_owned(),
            api_key,
            enabled: false,
        }
    }

    /// Enable or disable this provider (builder style).
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// One search result mapped to provider-neutral candidate metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderCandidate {
    /// `anilist` | `tmdb`.
    pub provider: String,
    /// Provider-native id (AniList media id / TMDB id).
    pub external_id: String,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    /// Normalized to the 0–10 scale used by NFO `<rating>`.
    pub rating: Option<f32>,
    pub genres: Vec<String>,
}

/// Fetched, validated cover image bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverImage {
    pub bytes: Vec<u8>,
    pub mime_type: &'static str,
}

/// Sanitized provider error. Never contains request URLs, API keys or response
/// bodies.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum ProviderError {
    #[error("provider is disabled")]
    Disabled,
    #[error("search query is empty")]
    InvalidQuery,
    #[error("provider configuration is invalid: {0}")]
    InvalidConfig(String),
    #[error("provider endpoint was blocked by the SSRF policy")]
    Blocked,
    #[error("provider response exceeded the size cap")]
    TooLarge,
    #[error("provider request failed: {0}")]
    Http(String),
    #[error("provider returned HTTP status {0}")]
    Status(u16),
    #[error("provider response could not be parsed: {0}")]
    Parse(String),
    #[error("candidate image is not a supported raster image")]
    UnsupportedImage,
}

pub(crate) fn sanitize_http_error(err: &HttpError) -> ProviderError {
    if err.is_ssrf() {
        return ProviderError::Blocked;
    }
    if err.is_too_large() {
        return ProviderError::TooLarge;
    }
    match err {
        HttpError::InvalidUrl(_) => ProviderError::Http("invalid provider URL".to_owned()),
        HttpError::BlockedScheme(_) => ProviderError::Blocked,
        HttpError::BlockedAddress { .. } => ProviderError::Blocked,
        HttpError::Unresolvable(_) => {
            ProviderError::Http("provider host could not be resolved".to_owned())
        }
        HttpError::TooManyRedirects(_) => {
            ProviderError::Http("provider redirected too many times".to_owned())
        }
        HttpError::TooLarge { .. } => ProviderError::TooLarge,
        HttpError::Request(_) => ProviderError::Http("provider request failed".to_owned()),
    }
}

/// Client for one configured provider.
#[derive(Debug, Clone)]
pub struct WatchProviderClient {
    http: SafeHttpClient,
    config: WatchProviderConfig,
}

impl WatchProviderClient {
    /// Build a client for `config`.
    ///
    /// * `allow_private_provider_endpoints == false` (default): **strict**
    ///   policy; a loopback/LAN `base_url` is rejected by the SSRF guard.
    /// * `true` (operator explicitly opted in): the configured base URL's
    ///   exact `host:port` authority is allowlisted; nothing else becomes
    ///   private-address reachable.
    pub fn from_config(
        user_agent: impl Into<String>,
        config: &WatchProviderConfig,
        allow_private_provider_endpoints: bool,
    ) -> Result<Self, ProviderError> {
        let parsed = Url::parse(config.base_url.trim())
            .map_err(|_| ProviderError::InvalidConfig("base_url is not a valid URL".to_owned()))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(ProviderError::InvalidConfig(
                "base_url must be http(s)".to_owned(),
            ));
        }
        let mut normalized = config.clone();
        normalized.base_url = config.base_url.trim().trim_end_matches('/').to_owned();
        let user_agent = user_agent.into();
        let policy = if allow_private_provider_endpoints {
            let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
            let port = parsed
                .port_or_known_default()
                .unwrap_or(if parsed.scheme() == "https" { 443 } else { 80 });
            HttpPolicy::operator(user_agent, vec![format!("{host}:{port}")], MAX_TEXT_BYTES)
                .with_timeout(PROVIDER_TIMEOUT)
        } else {
            HttpPolicy::strict(user_agent).with_timeout(PROVIDER_TIMEOUT)
        };
        Ok(Self {
            http: SafeHttpClient::new(policy),
            config: normalized,
        })
    }

    /// The provider this client talks to.
    #[must_use]
    pub fn provider(&self) -> WatchProvider {
        self.config.provider
    }

    /// Search the provider for `query` (optionally hinting `year`).
    pub async fn search(
        &self,
        query: &str,
        year: Option<i32>,
    ) -> Result<Vec<ProviderCandidate>, ProviderError> {
        self.search_kind(query, year, false).await
    }

    /// Search the provider for a film (`is_series = false`) or series (`is_series = true`).
    pub async fn search_kind(
        &self,
        query: &str,
        year: Option<i32>,
        is_series: bool,
    ) -> Result<Vec<ProviderCandidate>, ProviderError> {
        if !self.config.enabled {
            return Err(ProviderError::Disabled);
        }
        let query = query.trim();
        if query.is_empty() {
            return Err(ProviderError::InvalidQuery);
        }
        match self.config.provider {
            WatchProvider::AniList => self.search_anilist(query).await,
            WatchProvider::Tmdb => self.search_tmdb(query, year, is_series).await,
            WatchProvider::Imdb => {
                crate::watch_providers_extra::search_imdb(
                    &self.http,
                    &self.config.base_url,
                    query,
                    year,
                    is_series,
                )
                .await
            }
            WatchProvider::TvMaze => {
                crate::watch_providers_extra::search_tvmaze(
                    &self.http,
                    &self.config.base_url,
                    query,
                )
                .await
            }
            WatchProvider::Omdb => {
                crate::watch_providers_extra::search_omdb(
                    &self.http,
                    &self.config.base_url,
                    self.config.api_key.as_deref(),
                    query,
                    year,
                    is_series,
                )
                .await
            }
            WatchProvider::Jikan => {
                crate::watch_providers_extra::search_jikan(&self.http, &self.config.base_url, query)
                    .await
            }
        }
    }

    /// Direct external-ID lookup (short-circuits fuzzy title search when an
    /// embedded or chained provider ID is available).
    pub async fn lookup_by_ids(
        &self,
        ids: &crate::watch_hygiene::EmbeddedProviderIds,
        is_series: bool,
    ) -> Result<Vec<ProviderCandidate>, ProviderError> {
        if !self.config.enabled {
            return Err(ProviderError::Disabled);
        }
        match self.config.provider {
            WatchProvider::Tmdb => {
                if let Some(tmdb_id) = ids.tmdb.as_deref() {
                    return self.fetch_tmdb_by_id(tmdb_id, is_series).await;
                }
                if let Some(imdb_id) = ids.imdb.as_deref() {
                    return self.find_tmdb_by_imdb(imdb_id, is_series).await;
                }
                Ok(Vec::new())
            }
            WatchProvider::Omdb => {
                if let Some(imdb_id) = ids.imdb.as_deref() {
                    return crate::watch_providers_extra::lookup_omdb_by_imdb(
                        &self.http,
                        &self.config.base_url,
                        self.config.api_key.as_deref(),
                        imdb_id,
                    )
                    .await;
                }
                Ok(Vec::new())
            }
            WatchProvider::TvMaze => {
                if let Some(imdb_id) = ids.imdb.as_deref() {
                    return crate::watch_providers_extra::lookup_tvmaze_by_imdb(
                        &self.http,
                        &self.config.base_url,
                        imdb_id,
                    )
                    .await;
                }
                Ok(Vec::new())
            }
            WatchProvider::AniList | WatchProvider::Imdb | WatchProvider::Jikan => Ok(Vec::new()),
        }
    }

    async fn fetch_tmdb_by_id(
        &self,
        tmdb_id: &str,
        is_series: bool,
    ) -> Result<Vec<ProviderCandidate>, ProviderError> {
        let kind = if is_series { "tv" } else { "movie" };
        let mut url = Url::parse(&format!("{}/{kind}/{tmdb_id}", self.config.base_url))
            .map_err(|_| ProviderError::InvalidConfig("base_url is not a valid URL".to_owned()))?;
        if let Some(key) = self.config.api_key.as_deref().filter(|k| !k.is_empty()) {
            url.query_pairs_mut().append_pair("api_key", key);
        }
        let response = self
            .http
            .get(url.as_str(), &[("accept", "application/json")])
            .await
            .map_err(|err| sanitize_http_error(&err))?;
        if !response.is_success() {
            return Err(ProviderError::Status(response.status));
        }
        let root: Value = serde_json::from_slice(&response.body)
            .map_err(|err| ProviderError::Parse(format!("invalid JSON: {err}")))?;
        Ok(parse_tmdb_item(&root).into_iter().collect())
    }

    async fn find_tmdb_by_imdb(
        &self,
        imdb_id: &str,
        is_series: bool,
    ) -> Result<Vec<ProviderCandidate>, ProviderError> {
        let mut url = Url::parse(&format!("{}/find/{imdb_id}", self.config.base_url))
            .map_err(|_| ProviderError::InvalidConfig("base_url is not a valid URL".to_owned()))?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(key) = self.config.api_key.as_deref().filter(|k| !k.is_empty()) {
                pairs.append_pair("api_key", key);
            }
            pairs.append_pair("external_source", "imdb_id");
        }
        let response = self
            .http
            .get(url.as_str(), &[("accept", "application/json")])
            .await
            .map_err(|err| sanitize_http_error(&err))?;
        if !response.is_success() {
            return Err(ProviderError::Status(response.status));
        }
        let root: Value = serde_json::from_slice(&response.body)
            .map_err(|err| ProviderError::Parse(format!("invalid JSON: {err}")))?;
        let key = if is_series {
            "tv_results"
        } else {
            "movie_results"
        };
        let Some(arr) = root.get(key).and_then(Value::as_array) else {
            return Ok(Vec::new());
        };
        Ok(arr
            .iter()
            .take(MAX_RESULTS)
            .filter_map(parse_tmdb_item)
            .collect())
    }

    async fn search_anilist(&self, query: &str) -> Result<Vec<ProviderCandidate>, ProviderError> {
        let body = serde_json::json!({
            "query": ANILIST_SEARCH_QUERY,
            "variables": { "search": query, "page": 1, "perPage": MAX_RESULTS },
        });
        let response = self
            .http
            .post_json(
                &self.config.base_url,
                &[("accept", "application/json")],
                &body,
            )
            .await
            .map_err(|err| sanitize_http_error(&err))?;
        if !response.is_success() {
            return Err(ProviderError::Status(response.status));
        }
        parse_anilist_search_bytes(&response.body)
    }

    async fn search_tmdb(
        &self,
        query: &str,
        year: Option<i32>,
        is_series: bool,
    ) -> Result<Vec<ProviderCandidate>, ProviderError> {
        let endpoint = if is_series {
            "search/tv"
        } else {
            "search/movie"
        };
        let mut url = Url::parse(&format!("{}/{endpoint}", self.config.base_url))
            .map_err(|_| ProviderError::InvalidConfig("base_url is not a valid URL".to_owned()))?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(key) = self.config.api_key.as_deref().filter(|k| !k.is_empty()) {
                pairs.append_pair("api_key", key);
            }
            pairs.append_pair("query", query);
            pairs.append_pair("page", "1");
            pairs.append_pair("include_adult", "false");
            if let Some(year) = year {
                pairs.append_pair(
                    if is_series {
                        "first_air_date_year"
                    } else {
                        "year"
                    },
                    &year.to_string(),
                );
            }
        }
        let response = self
            .http
            .get(url.as_str(), &[("accept", "application/json")])
            .await
            .map_err(|err| sanitize_http_error(&err))?;
        if !response.is_success() {
            return Err(ProviderError::Status(response.status));
        }
        parse_tmdb_search_bytes(&response.body)
    }
}

/// Parse an AniList GraphQL search response into candidates (pure; unit-tested
/// offline).
pub fn parse_anilist_search(json: &str) -> Result<Vec<ProviderCandidate>, ProviderError> {
    parse_anilist_search_bytes(json.as_bytes())
}

pub(crate) fn parse_anilist_search_bytes(
    json: &[u8],
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let root: Value = serde_json::from_slice(json)
        .map_err(|err| ProviderError::Parse(format!("invalid JSON: {err}")))?;
    if let Some(errors) = root.get("errors").and_then(Value::as_array)
        && !errors.is_empty()
    {
        return Err(ProviderError::Parse(
            "provider returned GraphQL errors".to_owned(),
        ));
    }
    let Some(media) = root.pointer("/data/Page/media").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in media.iter().take(MAX_RESULTS) {
        let Some(external_id) = json_id(item.get("id")) else {
            continue;
        };
        let title_node = item.get("title");
        let romaji = node_str(title_node, "romaji");
        let english = node_str(title_node, "english");
        let native = node_str(title_node, "native");
        let Some(title) = english
            .clone()
            .or_else(|| romaji.clone())
            .or(native.clone())
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
        else {
            continue;
        };
        let original_title = romaji
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case(&title));
        let year = item
            .pointer("/startDate/year")
            .and_then(Value::as_i64)
            .and_then(|y| i32::try_from(y).ok())
            .filter(|y| (1880..=2100).contains(y));
        let overview = item
            .get("description")
            .and_then(Value::as_str)
            .map(strip_markup)
            .filter(|t| !t.is_empty());
        let poster_url = node_str(item.get("coverImage"), "large")
            .or_else(|| node_str(item.get("coverImage"), "medium"))
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty());
        let backdrop_url = item
            .get("bannerImage")
            .and_then(Value::as_str)
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty());
        let rating = item
            .get("averageScore")
            .and_then(Value::as_f64)
            .map(|score| (score / 10.0).clamp(0.0, 10.0) as f32);
        let genres = string_array(item.get("genres"));
        out.push(ProviderCandidate {
            provider: WatchProvider::AniList.as_str().to_owned(),
            external_id,
            title,
            original_title,
            year,
            overview,
            poster_url,
            backdrop_url,
            rating,
            genres,
        });
    }
    Ok(out)
}

/// Parse a TMDB-style `/search/movie` response into candidates (pure).
pub fn parse_tmdb_search(json: &str) -> Result<Vec<ProviderCandidate>, ProviderError> {
    parse_tmdb_search_bytes(json.as_bytes())
}

pub(crate) fn parse_tmdb_search_bytes(
    json: &[u8],
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let root: Value = serde_json::from_slice(json)
        .map_err(|err| ProviderError::Parse(format!("invalid JSON: {err}")))?;
    let Some(results) = root.get("results").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    Ok(results
        .iter()
        .take(MAX_RESULTS)
        .filter_map(parse_tmdb_item)
        .collect())
}

fn parse_tmdb_item(item: &Value) -> Option<ProviderCandidate> {
    let external_id = json_id(item.get("id"))?;
    let title = item
        .get("title")
        .or_else(|| item.get("name"))
        .and_then(Value::as_str)
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())?;
    let original_title = item
        .get("original_title")
        .or_else(|| item.get("original_name"))
        .and_then(Value::as_str)
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case(&title));
    let date = item
        .get("release_date")
        .or_else(|| item.get("first_air_date"))
        .and_then(Value::as_str);
    let year = date
        .and_then(|d| d.get(..4))
        .and_then(|y| y.parse::<i32>().ok())
        .filter(|y| (1880..=2100).contains(y));
    let overview = item
        .get("overview")
        .and_then(Value::as_str)
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty());
    let poster_url = tmdb_image_url(item.get("poster_path"), "w500");
    let backdrop_url = tmdb_image_url(item.get("backdrop_path"), "w1280");
    let rating = item
        .get("vote_average")
        .and_then(Value::as_f64)
        .filter(|v| *v > 0.0)
        .map(|v| v.clamp(0.0, 10.0) as f32);
    let genres = item
        .get("genres")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|g| g.get("name").and_then(Value::as_str))
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty())
                .take(16)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Some(ProviderCandidate {
        provider: WatchProvider::Tmdb.as_str().to_owned(),
        external_id,
        title,
        original_title,
        year,
        overview,
        poster_url,
        backdrop_url,
        rating,
        genres,
    })
}

/// Map a provider candidate onto NFO-shaped metadata (precedence: manual
/// identify overrides local NFO fields when the operator approves it).
#[must_use]
pub fn candidate_to_nfo(candidate: &ProviderCandidate) -> NfoData {
    NfoData {
        title: Some(candidate.title.clone()),
        original_title: candidate.original_title.clone(),
        year: candidate.year,
        plot: candidate.overview.clone(),
        rating: candidate.rating,
        genres: candidate.genres.clone(),
        ..NfoData::default()
    }
}

/// Validate raw cover bytes as a raster image (SVG is rejected).
pub fn validate_cover_image(bytes: &[u8]) -> Result<&'static str, ProviderError> {
    match crate::http_safe::sniff_image_mime(bytes) {
        Some(mime) if crate::http_safe::is_raster_image_mime(mime) => Ok(mime),
        _ => Err(ProviderError::UnsupportedImage),
    }
}

/// Fetch candidate cover art through the **strict** SSRF-safe client. Never
/// pass an operator-allowlisted client here: candidate URLs are untrusted.
pub async fn fetch_cover(http: &SafeHttpClient, url: &str) -> Result<CoverImage, ProviderError> {
    let response = http
        .get(url, &[("accept", "image/*")])
        .await
        .map_err(|err| sanitize_http_error(&err))?;
    if !response.is_success() {
        return Err(ProviderError::Status(response.status));
    }
    if response.body.len() > MAX_IMAGE_BYTES {
        return Err(ProviderError::TooLarge);
    }
    let mime_type = validate_cover_image(&response.body)?;
    Ok(CoverImage {
        bytes: response.body,
        mime_type,
    })
}

fn node_str(node: Option<&Value>, key: &str) -> Option<String> {
    node?.get(key)?.as_str().map(str::to_owned)
}

fn json_id(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Number(number) => Some(number.to_string()),
        Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_owned()),
        _ => None,
    }
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .take(16)
                .collect()
        })
        .unwrap_or_default()
}

fn tmdb_image_url(path: Option<&Value>, size: &str) -> Option<String> {
    let raw = path?.as_str()?.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with("http://") || raw.starts_with("https://") {
        return Some(raw.to_owned());
    }
    let trimmed = raw.trim_start_matches('/');
    Some(format!("https://image.tmdb.org/t/p/{size}/{trimmed}"))
}

/// Strip simple HTML markup (`<br>`, `<i>`, ...) and decode the handful of
/// entities AniList descriptions use, collapsing whitespace.
fn strip_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !out.ends_with(' ') && !out.is_empty() {
                    out.push(' ');
                }
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
#[path = "watch_providers_tests.rs"]
mod tests;
