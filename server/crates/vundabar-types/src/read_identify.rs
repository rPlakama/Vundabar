//! External-metadata DTOs: providers, manual Identify, the admin review
//! queue's apply request, and the auto-match / do-not-match lock requests.
//!
//! Re-exported from `vundabar_types::read` (and the crate root) so the public
//! path is unchanged.

use serde::{Deserialize, Serialize};

use crate::read::ReadWorkCard;

// ---------------------------------------------------------------------------
// External metadata & manual identify
// ---------------------------------------------------------------------------

/// Metadata provider identifiers (opt-in, shared across Watch, Read and Listen spaces).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataProviderId {
    Anilist,
    Mangadex,
    Mangaupdates,
    Ranobedb,
    Openlibrary,
    Hardcover,
    Tmdb,
    Imdb,
    Tvmaze,
    Omdb,
    Jikan,
    Musicbrainz,
    Coverartarchive,
    Lrclib,
    Itunes,
    Theaudiodb,
    Discogs,
    Lastfm,
}

impl MetadataProviderId {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anilist => "anilist",
            Self::Mangadex => "mangadex",
            Self::Mangaupdates => "mangaupdates",
            Self::Ranobedb => "ranobedb",
            Self::Openlibrary => "openlibrary",
            Self::Hardcover => "hardcover",
            Self::Tmdb => "tmdb",
            Self::Imdb => "imdb",
            Self::Tvmaze => "tvmaze",
            Self::Omdb => "omdb",
            Self::Jikan => "jikan",
            Self::Musicbrainz => "musicbrainz",
            Self::Coverartarchive => "coverartarchive",
            Self::Lrclib => "lrclib",
            Self::Itunes => "itunes",
            Self::Theaudiodb => "theaudiodb",
            Self::Discogs => "discogs",
            Self::Lastfm => "lastfm",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "anilist" => Some(Self::Anilist),
            "mangadex" => Some(Self::Mangadex),
            "mangaupdates" => Some(Self::Mangaupdates),
            "ranobedb" => Some(Self::Ranobedb),
            "openlibrary" => Some(Self::Openlibrary),
            "hardcover" => Some(Self::Hardcover),
            "tmdb" => Some(Self::Tmdb),
            "imdb" => Some(Self::Imdb),
            "tvmaze" => Some(Self::Tvmaze),
            "omdb" => Some(Self::Omdb),
            "jikan" => Some(Self::Jikan),
            "musicbrainz" => Some(Self::Musicbrainz),
            "coverartarchive" => Some(Self::Coverartarchive),
            "lrclib" => Some(Self::Lrclib),
            "itunes" => Some(Self::Itunes),
            "theaudiodb" => Some(Self::Theaudiodb),
            "discogs" => Some(Self::Discogs),
            "lastfm" => Some(Self::Lastfm),
            _ => None,
        }
    }

    /// True when the provider requires an API key/token to query upstream.
    #[must_use]
    pub fn requires_api_key(self) -> bool {
        matches!(
            self,
            Self::Hardcover | Self::Tmdb | Self::Omdb | Self::Discogs | Self::Lastfm
        )
    }
}

/// A candidate returned by manual Identify search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IdentifyCandidate {
    pub provider: MetadataProviderId,
    pub provider_id: String,
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub cover_url: Option<String>,
    pub score: f32,
    /// Provider-reported media format hint as lowercase tokens (`manga`,
    /// `novel`, `one_shot`, `book`, ...); used for media-kind alignment so a
    /// light novel is not matched by a manga entry of the same title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_hint: Option<String>,
    /// True when the provider returned this candidate only through its
    /// title-format fallback (e.g. AniList NOVEL search empty → MANGA/ONE_SHOT
    /// retry for webtoon/light-novel entries catalogued as manga). The kind
    /// mismatch penalty is waived for such provider-owned fallbacks while
    /// `format_hint` still reports the real medium.
    #[serde(default, skip_serializing_if = "is_false")]
    pub media_fallback: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Per-provider outcome of one Identify search. `error` is a short safe
/// category (`http_status_401`, `timeout`, `ssrf_blocked`, `parse`,
/// `missing_api_key`, `request_failed`), never a body or credential.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentifyProviderStatus {
    pub provider: MetadataProviderId,
    pub candidates: u32,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Response for `GET /api/v1/read/works/:id/identify?q=...`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IdentifySearchResponse {
    pub work_id: i64,
    pub query: String,
    pub candidates: Vec<IdentifyCandidate>,
    /// True when at least one provider is enabled; false means the UI should
    /// point the admin at the provider settings.
    pub providers_enabled: bool,
    /// Providers that were queried and failed (timeout/HTTP/parse/SSRF/missing
    /// key). Optional for backwards compatibility; empty when all succeeded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_providers: Vec<MetadataProviderId>,
    /// Per-provider result for diagnostics (`ok`, candidate count, safe error
    /// category). Omitted when no provider was queried.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provider_status: Vec<IdentifyProviderStatus>,
}

/// Apply an external metadata candidate to a local work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApplyIdentifyRequest {
    pub provider: MetadataProviderId,
    pub provider_id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// Candidate authors (`identify` candidates carry them); applied on admin
    /// approval when present.
    #[serde(default)]
    pub authors: Option<Vec<String>>,
    /// When `true` and the caller is an admin, apply immediately instead of
    /// leaving the candidate pending in the review queue.
    #[serde(default)]
    pub apply_immediately: bool,
}

/// Body for `POST /api/v1/admin/metadata/match` (trigger an opt-in auto-match
/// sweep). All fields optional: `work_id` targets one work, `library_id`
/// targets a library, neither targets the first `limit` eligible works.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetadataMatchRequest {
    #[serde(default)]
    pub work_id: Option<i64>,
    #[serde(default)]
    pub library_id: Option<i64>,
    /// Maximum works to inspect in this sweep (1–100, default 20).
    #[serde(default)]
    pub limit: Option<u32>,
    /// When `true`, re-match already-matched items (still respecting locks).
    #[serde(default)]
    pub rematch: bool,
}

/// Response for `POST /api/v1/admin/metadata/match`: the background job id
/// (`metadata-match-…`, progress over SSE `job_progress`) and selected count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetadataMatchAccepted {
    pub job_id: String,
    pub works: u32,
}

/// Body for `PATCH /api/v1/admin/metadata/locks` — mark works as
/// *Do Not Match* (`locked: true`) or clear the lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetadataLocksUpdate {
    pub work_ids: Vec<i64>,
    pub locked: bool,
}

/// Response for `GET /api/v1/admin/metadata/locks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetadataLocksResponse {
    pub work_ids: Vec<i64>,
}

/// Result of applying metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApplyIdentifyResponse {
    pub work: ReadWorkCard,
    pub applied: bool,
    /// True when the change was queued for admin review instead of applied.
    pub queued_for_review: bool,
}
