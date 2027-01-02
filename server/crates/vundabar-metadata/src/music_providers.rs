//! Opt-in external metadata providers for the Listen (music) space.
//!
//! Covers:
//! * **MusicBrainz** — releases, artists, MBIDs, labels, catalog numbers, years, genres
//! * **Cover Art Archive** — high-res cover URLs from MusicBrainz release/release-group MBIDs
//! * **LRCLIB** — synced & plain lyrics lookup
//! * **iTunes Search** — album metadata & high-res artwork fallback
//! * **TheAudioDB** — artist bios, album overviews & artwork (free key `2` or custom key)
//! * **Discogs** — release/label/catalog metadata (requires personal token)
//! * **Last.fm** — album/artist metadata, wiki summaries & tags (requires API key)
//!
//! Every request goes through [`SafeHttpClient`] (SSRF-safe DNS validation,
//! pinning, manual redirect re-validation, bounded body caps). MusicBrainz is
//! additionally serialized through [`RateGovernor`] at 60 RPM (1 req/sec).
//! Errors never embed API keys or authenticated URLs.

use std::sync::OnceLock;
use std::time::Duration;

use serde_json::Value;
use vundabar_types::{ListenIdentifyCandidate, MetadataProviderId};

use crate::governor::RateGovernor;
use crate::http_safe::{HttpError, SafeHttpClient, client_for_provider_with_timeout};
use crate::text::encode_query;

#[path = "music_providers_parsers.rs"]
mod parsers;
pub(crate) use parsers::{
    parse_cover_art_archive, parse_discogs_releases, parse_itunes_albums, parse_lastfm_albums,
    parse_lastfm_artist, parse_lrclib, parse_musicbrainz_artists, parse_musicbrainz_releases,
    parse_theaudiodb_albums, parse_theaudiodb_artists,
};
const MUSIC_TIMEOUT: Duration = Duration::from_secs(12);
const DEFAULT_LIMIT: usize = 10;
const MAX_LIMIT: usize = 25;
const THEAUDIODB_FREE_KEY: &str = "2";

/// Shared 1 req/s MusicBrainz rate governor across the process.
fn musicbrainz_governor() -> &'static RateGovernor {
    static GOV: OnceLock<RateGovernor> = OnceLock::new();
    GOV.get_or_init(|| RateGovernor::new(60))
}

/// Configuration for one Listen metadata provider.
#[derive(Clone, PartialEq, Eq)]
pub struct MusicProviderConfig {
    pub id: MetadataProviderId,
    pub enabled: bool,
    pub base_url: String,
    pub api_key: Option<String>,
}

impl std::fmt::Debug for MusicProviderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MusicProviderConfig")
            .field("id", &self.id)
            .field("enabled", &self.enabled)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

impl MusicProviderConfig {
    #[must_use]
    pub fn new(id: MetadataProviderId, enabled: bool, base_url: impl Into<String>) -> Self {
        Self {
            id,
            enabled,
            base_url: base_url.into(),
            api_key: None,
        }
    }

    #[must_use]
    pub fn with_api_key(mut self, api_key: Option<String>) -> Self {
        self.api_key = api_key
            .map(|token| token.trim().to_owned())
            .filter(|token| !token.is_empty());
        self
    }
}

/// Safe music provider error (never contains response bodies or credentials).
#[derive(Debug, thiserror::Error)]
pub enum MusicProviderError {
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

impl MusicProviderError {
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

/// Lyrics payload returned by LRCLIB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsLookupResult {
    pub instrumental: bool,
    pub plain_lyrics: Option<String>,
    pub synced_lyrics: Option<String>,
}

/// True when `id` belongs to the Listen/music metadata provider set.
#[must_use]
pub fn is_music_provider(id: MetadataProviderId) -> bool {
    matches!(
        id,
        MetadataProviderId::Musicbrainz
            | MetadataProviderId::Coverartarchive
            | MetadataProviderId::Lrclib
            | MetadataProviderId::Itunes
            | MetadataProviderId::Theaudiodb
            | MetadataProviderId::Discogs
            | MetadataProviderId::Lastfm
    )
}

fn build_client(user_agent: &str, base_url: &str, allow_private: bool) -> SafeHttpClient {
    client_for_provider_with_timeout(user_agent, base_url, allow_private, MUSIC_TIMEOUT)
}

async fn get_json(
    client: &SafeHttpClient,
    provider: &'static str,
    url: &str,
    extra_headers: &[(&str, &str)],
) -> Result<Value, MusicProviderError> {
    let mut headers = Vec::with_capacity(extra_headers.len() + 1);
    headers.push(("accept", "application/json"));
    headers.extend_from_slice(extra_headers);
    let response = client
        .get(url, &headers)
        .await
        .map_err(|source| MusicProviderError::Http { provider, source })?;
    if !response.is_success() {
        return Err(MusicProviderError::Status {
            provider,
            status: response.status,
        });
    }
    response
        .json::<Value>()
        .map_err(|_| MusicProviderError::Parse { provider })
}

fn is_valid_mbid(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && trimmed.len() <= 64
        && trimmed.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

fn score_text_match(
    query: &str,
    candidate: &str,
    artist_hint: Option<&str>,
    artist: Option<&str>,
) -> f32 {
    let q = query.trim().to_lowercase();
    let c = candidate.trim().to_lowercase();
    if q.is_empty() || c.is_empty() {
        return 0.0;
    }
    let mut score = if q == c {
        0.92
    } else if c.contains(&q) || q.contains(&c) {
        0.72
    } else {
        let q_words: Vec<&str> = q.split_whitespace().collect();
        let hits = q_words.iter().filter(|w| c.contains(**w)).count();
        if q_words.is_empty() {
            0.0
        } else {
            0.5 * (hits as f32 / q_words.len() as f32)
        }
    };
    if let (Some(hint), Some(actual)) = (artist_hint, artist) {
        let h = hint.trim().to_lowercase();
        let a = actual.trim().to_lowercase();
        if !h.is_empty() && !a.is_empty() && (a == h || a.contains(&h) || h.contains(&a)) {
            score = (score + 0.08).min(1.0);
        }
    }
    score
}

/// Search albums/releases across one enabled music metadata provider.
pub async fn search_album(
    user_agent: &str,
    cfg: &MusicProviderConfig,
    query: &str,
    artist_hint: Option<&str>,
    limit: usize,
    allow_private: bool,
) -> Result<Vec<ListenIdentifyCandidate>, MusicProviderError> {
    let limit = if limit == 0 {
        DEFAULT_LIMIT
    } else {
        limit.min(MAX_LIMIT)
    };
    let base = cfg.base_url.trim().trim_end_matches('/');
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let client = build_client(user_agent, base, allow_private);
    let mut candidates = match cfg.id {
        MetadataProviderId::Musicbrainz => {
            musicbrainz_search_releases(&client, base, q, artist_hint, limit).await?
        }
        MetadataProviderId::Itunes => {
            itunes_search_albums(&client, base, q, artist_hint, limit).await?
        }
        MetadataProviderId::Theaudiodb => {
            theaudiodb_search_albums(&client, cfg, base, q, artist_hint, limit).await?
        }
        MetadataProviderId::Discogs => {
            discogs_search_releases(&client, cfg, base, q, limit).await?
        }
        MetadataProviderId::Lastfm => lastfm_search_albums(&client, cfg, base, q, limit).await?,
        MetadataProviderId::Coverartarchive | MetadataProviderId::Lrclib => return Ok(Vec::new()),
        _ => {
            return Err(MusicProviderError::Config {
                provider: cfg.id.as_str(),
            });
        }
    };
    for cand in &mut candidates {
        if cand.score <= 0.0 {
            cand.score = score_text_match(q, &cand.title, artist_hint, cand.artist.as_deref());
        }
    }
    candidates.truncate(limit);
    Ok(candidates)
}

/// Search artists across one enabled music metadata provider.
pub async fn search_artist(
    user_agent: &str,
    cfg: &MusicProviderConfig,
    query: &str,
    limit: usize,
    allow_private: bool,
) -> Result<Vec<ListenIdentifyCandidate>, MusicProviderError> {
    let limit = if limit == 0 {
        DEFAULT_LIMIT
    } else {
        limit.min(MAX_LIMIT)
    };
    let base = cfg.base_url.trim().trim_end_matches('/');
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let client = build_client(user_agent, base, allow_private);
    let mut candidates = match cfg.id {
        MetadataProviderId::Musicbrainz => {
            musicbrainz_search_artists(&client, base, q, limit).await?
        }
        MetadataProviderId::Theaudiodb => {
            theaudiodb_search_artists(&client, cfg, base, q, limit).await?
        }
        MetadataProviderId::Lastfm => lastfm_search_artists(&client, cfg, base, q, limit).await?,
        MetadataProviderId::Coverartarchive
        | MetadataProviderId::Lrclib
        | MetadataProviderId::Itunes
        | MetadataProviderId::Discogs => return Ok(Vec::new()),
        _ => {
            return Err(MusicProviderError::Config {
                provider: cfg.id.as_str(),
            });
        }
    };
    for cand in &mut candidates {
        if cand.score <= 0.0 {
            cand.score = score_text_match(q, &cand.title, None, None);
        }
    }
    candidates.truncate(limit);
    Ok(candidates)
}

/// Look up a front cover image URL from Cover Art Archive by MusicBrainz release or release-group MBID.
pub async fn fetch_cover_art_url(
    user_agent: &str,
    cfg: &MusicProviderConfig,
    mb_release_id: Option<&str>,
    mb_release_group_id: Option<&str>,
    allow_private: bool,
) -> Result<Option<String>, MusicProviderError> {
    let base = cfg.base_url.trim().trim_end_matches('/');
    let client = build_client(user_agent, base, allow_private);
    let targets = [
        mb_release_id.map(|id| ("release", id)),
        mb_release_group_id.map(|id| ("release-group", id)),
    ];
    for (kind, raw_id) in targets.into_iter().flatten() {
        if !is_valid_mbid(raw_id) {
            continue;
        }
        let url = format!("{base}/{kind}/{}", raw_id.trim());
        let response = client
            .get(&url, &[("accept", "application/json")])
            .await
            .map_err(|source| MusicProviderError::Http {
                provider: "coverartarchive",
                source,
            })?;
        if response.status == 404 {
            continue;
        }
        if !response.is_success() {
            return Err(MusicProviderError::Status {
                provider: "coverartarchive",
                status: response.status,
            });
        }
        let value: Value = response.json().map_err(|_| MusicProviderError::Parse {
            provider: "coverartarchive",
        })?;
        if let Some(cover) = parse_cover_art_archive(&value) {
            return Ok(Some(cover));
        }
    }
    Ok(None)
}

/// Look up plain/synced lyrics from LRCLIB.
pub async fn fetch_lyrics(
    user_agent: &str,
    cfg: &MusicProviderConfig,
    artist: &str,
    title: &str,
    album: Option<&str>,
    duration_ms: i64,
    allow_private: bool,
) -> Result<Option<LyricsLookupResult>, MusicProviderError> {
    let base = cfg.base_url.trim().trim_end_matches('/');
    let client = build_client(user_agent, base, allow_private);
    let mut url = format!(
        "{base}/api/get?track_name={}&artist_name={}",
        encode_query(title),
        encode_query(artist)
    );
    if let Some(album) = album.map(str::trim).filter(|s| !s.is_empty()) {
        url.push_str("&album_name=");
        url.push_str(&encode_query(album));
    }
    if duration_ms > 0 {
        let secs = (duration_ms / 1000).max(1);
        url.push_str("&duration=");
        url.push_str(&secs.to_string());
    }
    let response = client
        .get(&url, &[("accept", "application/json")])
        .await
        .map_err(|source| MusicProviderError::Http {
            provider: "lrclib",
            source,
        })?;
    if response.status == 404 {
        return Ok(None);
    }
    if !response.is_success() {
        return Err(MusicProviderError::Status {
            provider: "lrclib",
            status: response.status,
        });
    }
    let value: Value = response
        .json()
        .map_err(|_| MusicProviderError::Parse { provider: "lrclib" })?;
    Ok(parse_lrclib(&value))
}

// ---------------------------------------------------------------------------
// Provider HTTP adapters
// ---------------------------------------------------------------------------

async fn musicbrainz_search_releases(
    client: &SafeHttpClient,
    base: &str,
    query: &str,
    artist_hint: Option<&str>,
    limit: usize,
) -> Result<Vec<ListenIdentifyCandidate>, MusicProviderError> {
    musicbrainz_governor().acquire().await;
    let mb_query = if let Some(artist) = artist_hint.map(str::trim).filter(|s| !s.is_empty()) {
        format!("release:\"{query}\" AND artist:\"{artist}\"")
    } else {
        query.to_owned()
    };
    let url = format!(
        "{base}/ws/2/release/?query={}&fmt=json&limit={limit}",
        encode_query(&mb_query)
    );
    let value = get_json(client, "musicbrainz", &url, &[]).await?;
    Ok(parse_musicbrainz_releases(&value, limit))
}

async fn musicbrainz_search_artists(
    client: &SafeHttpClient,
    base: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<ListenIdentifyCandidate>, MusicProviderError> {
    musicbrainz_governor().acquire().await;
    let url = format!(
        "{base}/ws/2/artist/?query={}&fmt=json&limit={limit}",
        encode_query(query)
    );
    let value = get_json(client, "musicbrainz", &url, &[]).await?;
    Ok(parse_musicbrainz_artists(&value, limit))
}

async fn itunes_search_albums(
    client: &SafeHttpClient,
    base: &str,
    query: &str,
    artist_hint: Option<&str>,
    limit: usize,
) -> Result<Vec<ListenIdentifyCandidate>, MusicProviderError> {
    let term = match artist_hint.map(str::trim).filter(|s| !s.is_empty()) {
        Some(artist) => format!("{artist} {query}"),
        None => query.to_owned(),
    };
    let url = format!(
        "{base}/search?term={}&entity=album&limit={limit}",
        encode_query(&term)
    );
    let value = get_json(client, "itunes", &url, &[]).await?;
    Ok(parse_itunes_albums(&value, limit))
}

fn theaudiodb_key(cfg: &MusicProviderConfig) -> &str {
    cfg.api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(THEAUDIODB_FREE_KEY)
}

async fn theaudiodb_search_albums(
    client: &SafeHttpClient,
    cfg: &MusicProviderConfig,
    base: &str,
    query: &str,
    artist_hint: Option<&str>,
    limit: usize,
) -> Result<Vec<ListenIdentifyCandidate>, MusicProviderError> {
    let key = theaudiodb_key(cfg);
    let mut url = format!("{base}/{key}/searchalbum.php?a={}", encode_query(query));
    if let Some(artist) = artist_hint.map(str::trim).filter(|s| !s.is_empty()) {
        url.push_str("&s=");
        url.push_str(&encode_query(artist));
    }
    let value = get_json(client, "theaudiodb", &url, &[]).await?;
    Ok(parse_theaudiodb_albums(&value, limit))
}

async fn theaudiodb_search_artists(
    client: &SafeHttpClient,
    cfg: &MusicProviderConfig,
    base: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<ListenIdentifyCandidate>, MusicProviderError> {
    let key = theaudiodb_key(cfg);
    let url = format!("{base}/{key}/search.php?s={}", encode_query(query));
    let value = get_json(client, "theaudiodb", &url, &[]).await?;
    Ok(parse_theaudiodb_artists(&value, limit))
}

async fn discogs_search_releases(
    client: &SafeHttpClient,
    cfg: &MusicProviderConfig,
    base: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<ListenIdentifyCandidate>, MusicProviderError> {
    let token = cfg
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(MusicProviderError::Config {
            provider: "discogs",
        })?;
    let auth = format!("Discogs token={token}");
    let url = format!(
        "{base}/database/search?q={}&type=release&per_page={limit}",
        encode_query(query)
    );
    let value = get_json(client, "discogs", &url, &[("authorization", &auth)]).await?;
    Ok(parse_discogs_releases(&value, limit))
}

async fn lastfm_search_albums(
    client: &SafeHttpClient,
    cfg: &MusicProviderConfig,
    base: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<ListenIdentifyCandidate>, MusicProviderError> {
    let api_key = cfg
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(MusicProviderError::Config { provider: "lastfm" })?;
    let url = format!(
        "{base}/?method=album.search&album={}&api_key={}&format=json&limit={limit}",
        encode_query(query),
        encode_query(api_key)
    );
    let value = get_json(client, "lastfm", &url, &[]).await?;
    Ok(parse_lastfm_albums(&value, limit))
}

async fn lastfm_search_artists(
    client: &SafeHttpClient,
    cfg: &MusicProviderConfig,
    base: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<ListenIdentifyCandidate>, MusicProviderError> {
    let api_key = cfg
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(MusicProviderError::Config { provider: "lastfm" })?;
    let url = format!(
        "{base}/?method=artist.getinfo&artist={}&api_key={}&format=json",
        encode_query(query),
        encode_query(api_key)
    );
    let value = get_json(client, "lastfm", &url, &[]).await?;
    Ok(parse_lastfm_artist(&value)
        .into_iter()
        .take(limit)
        .collect())
}

#[cfg(test)]
#[path = "music_providers_tests.rs"]
mod tests;
