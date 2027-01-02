//! Listen (music) external metadata, manual Identify, and lyrics DTOs.

use serde::{Deserialize, Serialize};

use crate::read::{IdentifyProviderStatus, MetadataProviderId};

/// Candidate returned by Listen manual Identify (`GET /api/v1/listen/{albums|artists}/:id/identify`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenIdentifyCandidate {
    pub provider: MetadataProviderId,
    pub provider_id: String,
    /// Album title or artist name.
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disambiguation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mb_release_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mb_release_group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mb_artist_id: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub score: f32,
}

/// Response for Listen manual Identify search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenIdentifySearchResponse {
    pub query: String,
    pub candidates: Vec<ListenIdentifyCandidate>,
    pub providers_enabled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provider_status: Vec<IdentifyProviderStatus>,
}

/// Request to apply a Listen metadata candidate to an album or artist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenApplyIdentifyRequest {
    pub provider: MetadataProviderId,
    pub provider_id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub release_type: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub catalog_number: Option<String>,
    #[serde(default)]
    pub disambiguation: Option<String>,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub mb_release_id: Option<String>,
    #[serde(default)]
    pub mb_release_group_id: Option<String>,
    #[serde(default)]
    pub mb_artist_id: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
}

/// Result of applying Listen metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenApplyIdentifyResponse {
    pub updated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
}

/// Lyrics response for `GET /api/v1/listen/tracks/{id}/lyrics` (local `.lrc` or LRCLIB).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenLyricsDto {
    pub track_id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<MetadataProviderId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub instrumental: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain_lyrics: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced_lyrics: Option<String>,
}
