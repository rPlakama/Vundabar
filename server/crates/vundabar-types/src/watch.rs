//! Watch Space DTOs: Films, Series, Anime, playback planning, trickplay.

use serde::{Deserialize, Serialize};

use crate::library::{CollectionRef, LibraryDto, PageInfo};
use crate::palette::PaletteScheme;

/// Kind of a Watch catalog entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchItemKind {
    Film,
    Episode,
    Extra,
}

impl WatchItemKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Film => "film",
            Self::Episode => "episode",
            Self::Extra => "extra",
        }
    }
}

/// Playback position for one account/item pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchProgressDto {
    pub position_ms: i64,
    pub duration_ms: i64,
    pub watched: bool,
    pub updated_at: i64,
}

/// Progress payload for `POST /api/v1/watch/items/:id/progress`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchProgressUpdate {
    pub position_ms: i64,
    #[serde(default)]
    pub duration_ms: Option<i64>,
    #[serde(default)]
    pub watched: Option<bool>,
}

/// Compact item card used by shelves, grids, search and lists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchItemCard {
    pub id: i64,
    pub library_id: i64,
    pub series_id: Option<i64>,
    pub kind: WatchItemKind,
    pub title: String,
    /// Series title for episodes, or `None` for films.
    pub subtitle: Option<String>,
    pub year: Option<i32>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub duration_ms: i64,
    pub overview: Option<String>,
    pub palette_seed: Option<u32>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub added_at: i64,
    pub progress: Option<WatchProgressDto>,
    pub favorite: bool,
    /** 0..100 completion for progress bars (0 when unstarted). */
    pub progress_pct: f64,
}

/// Series summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchSeriesSummary {
    pub id: i64,
    pub library_id: i64,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub rating: Option<f32>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub palette_seed: Option<u32>,
    pub season_count: i64,
    pub episode_count: i64,
    pub added_at: i64,
    pub updated_at: i64,
}

/// Season summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchSeasonSummary {
    pub id: i64,
    pub series_id: i64,
    pub season_number: i32,
    pub title: String,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
}

/// Person credit (cast/crew).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonCredit {
    pub name: String,
    pub role: String,
    pub character: Option<String>,
    pub ordering: i64,
}

/// One video/audio/subtitle/attachment stream of a media file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchStreamDto {
    /// Container stream index (ffprobe `index`).
    pub index: i32,
    pub kind: String,
    pub codec: String,
    pub profile: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub channels: Option<i32>,
    pub bitrate: Option<i64>,
    /// Video profile level (ffprobe `level`, e.g. 30 = 3.0) used by the Web
    /// player to build an MSE codec string such as `avc1.4D401E`.
    pub level: Option<i32>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_external: bool,
    pub hdr_format: Option<String>,
}

/// Chapter marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchChapterDto {
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub title: Option<String>,
}

/// Intro/outro/recap segment marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchSegmentDto {
    pub kind: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub source: String,
}

/// Primary media file attached to a watch item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchMediaFileDto {
    pub id: i64,
    pub container: String,
    pub duration_ms: i64,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub size_bytes: i64,
    pub label: Option<String>,
}

/// Detail payload for `GET /api/v1/watch/items/:id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchItemDetail {
    pub item: WatchItemCard,
    pub overview: Option<String>,
    pub rating: Option<f32>,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub studios: Vec<String>,
    pub people: Vec<PersonCredit>,
    pub series: Option<WatchSeriesSummary>,
    pub season: Option<WatchSeasonSummary>,
    pub media_file: Option<WatchMediaFileDto>,
    pub streams: Vec<WatchStreamDto>,
    pub chapters: Vec<WatchChapterDto>,
    pub segments: Vec<WatchSegmentDto>,
    pub palette: Option<PaletteScheme>,
    pub collections: Vec<CollectionRef>,
    pub playable: bool,
    /// For episodes: the next episode in the series (for "Next Up").
    pub next_episode: Option<WatchItemCard>,
}

/// Season group on the series detail page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchSeasonGroup {
    pub season: WatchSeasonSummary,
    pub episodes: Vec<WatchItemCard>,
}

/// Detail payload for `GET /api/v1/watch/series/:id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchSeriesDetail {
    pub series: WatchSeriesSummary,
    pub seasons: Vec<WatchSeasonGroup>,
    pub palette: Option<PaletteScheme>,
    pub favorite: bool,
    /// Next unwatched episode after the last watched one.
    pub next_up: Option<WatchItemCard>,
    pub similar: Vec<WatchItemCard>,
    pub collections: Vec<CollectionRef>,
}

/// One library's horizontal row on Watch home / libraries views.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchLibraryShelf {
    pub library: LibraryDto,
    pub items: Vec<WatchItemCard>,
}

/// Watch home shelves (`GET /api/v1/watch/home`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchHomeDto {
    pub libraries: Vec<LibraryDto>,
    pub continue_watching: Vec<WatchItemCard>,
    pub next_up: Vec<WatchItemCard>,
    pub recently_added: Vec<WatchItemCard>,
    #[serde(default)]
    pub library_shelves: Vec<WatchLibraryShelf>,
}

/// Watch library listing (`GET /api/v1/watch/libraries/:id/items`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchItemsPage {
    pub library: LibraryDto,
    pub items: Vec<WatchItemCard>,
    pub page: PageInfo,
    /// Cursor for the next page (kept for symmetry with `page.next_cursor`).
    pub next_cursor: Option<String>,
}

/// Facet values available for a Watch library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchFacetsDto {
    pub genres: Vec<String>,
    pub years: Vec<i32>,
    pub studios: Vec<String>,
    pub people: Vec<String>,
    pub tags: Vec<String>,
}

/// Query parameters accepted by `GET /api/v1/watch/libraries/:id/items`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchItemsQuery {
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub order: Option<String>,
    #[serde(default)]
    pub unwatched: Option<bool>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub studio: Option<String>,
    #[serde(default)]
    pub person: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Playback negotiation tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackTier {
    /// Browser plays the original file directly over HTTP Range.
    DirectPlay,
    /// Container/codec remux into fMP4 HLS with stream copy.
    Remux,
    /// Video copied, audio transcoded to AAC.
    AudioTranscode,
    /// Hardware-accelerated video transcode into HLS.
    HwTranscode,
    /// Software video transcode into HLS.
    SwTranscode,
}

impl PlaybackTier {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DirectPlay => "direct_play",
            Self::Remux => "remux",
            Self::AudioTranscode => "audio_transcode",
            Self::HwTranscode => "hw_transcode",
            Self::SwTranscode => "sw_transcode",
        }
    }
}

/// Request body for `POST /api/v1/watch/items/:id/playback-info`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlaybackInfoRequest {
    #[serde(default)]
    pub audio_stream_index: Option<i32>,
    #[serde(default)]
    pub subtitle_stream_index: Option<i32>,
    #[serde(default)]
    pub start_position_ms: Option<i64>,
    #[serde(default)]
    pub max_height: Option<i32>,
    /// Client-probed video codecs (e.g. `["h264", "vp9", "av1", "hevc", "hevc_main10"]`).
    #[serde(default)]
    pub supported_video_codecs: Option<Vec<String>>,
    /// Client-probed audio codecs (e.g. `["aac", "opus", "mp3"]`).
    #[serde(default)]
    pub supported_audio_codecs: Option<Vec<String>>,
    /// Force server-side H.264 + AAC HLS transcoding (e.g. after client decode fallback).
    #[serde(default)]
    pub force_transcode: Option<bool>,
}

/// Subtitle track descriptor returned to the player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleTrackDto {
    pub index: i32,
    pub language: Option<String>,
    pub title: Option<String>,
    pub codec: String,
    /// `vtt` (the player consumes WebVTT for every track).
    pub format: String,
    pub is_default: bool,
    pub is_forced: bool,
    /// Same-origin URL serving WebVTT (`/api/v1/watch/subtitles/...`).
    pub url: String,
}

/// Embedded MKV font attachment exposed to the player for ASS subtitle styling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontAttachmentDto {
    pub index: i32,
    pub file_name: String,
    pub mime_type: String,
    pub url: String,
}

/// HLS session descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HlsInfoDto {
    pub session_id: String,
    pub master_url: String,
    pub playlist_url: String,
    /// `fmp4` or `mpegts`.
    pub segment_format: String,
    /// RFC 6381 codec string(s) for MediaSource, e.g. `avc1.4D401E,mp4a.40.2`.
    /// `None` when the codec is not MSE-compatible (the player then shows an
    /// actionable message instead of a cryptic playback error).
    pub codecs: Option<String>,
    pub expires_at: i64,
}

/// Playback plan returned by `POST /api/v1/watch/items/:id/playback-info`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaybackInfo {
    pub item_id: i64,
    pub media_file_id: i64,
    pub tier: PlaybackTier,
    /// Human-readable reason for the chosen tier (Stats-for-Nerds + debugging).
    pub reason: String,
    pub duration_ms: i64,
    pub direct_url: Option<String>,
    pub hls_url: Option<String>,
    pub hls: Option<HlsInfoDto>,
    pub video_streams: Vec<WatchStreamDto>,
    pub audio_streams: Vec<WatchStreamDto>,
    pub subtitle_streams: Vec<WatchStreamDto>,
    pub selected_audio_index: Option<i32>,
    pub selected_subtitle_index: Option<i32>,
    pub subtitle_tracks: Vec<SubtitleTrackDto>,
    pub fonts: Vec<FontAttachmentDto>,
    pub chapters: Vec<WatchChapterDto>,
    pub segments: Vec<WatchSegmentDto>,
    pub session_id: Option<String>,
}

/// Active playback session descriptor (`GET /api/v1/watch/playback/sessions`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackSessionDto {
    pub id: String,
    pub item_id: i64,
    pub media_file_id: i64,
    pub tier: PlaybackTier,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub expires_at: i64,
    pub running: bool,
}

/// Trickplay tile descriptor inside a manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrickplayTileDto {
    pub index: i64,
    pub start_ms: i64,
    pub url: String,
}

/// Manifest for `GET /api/v1/watch/items/:id/trickplay`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrickplayManifestDto {
    pub item_id: i64,
    pub media_file_id: i64,
    pub available: bool,
    pub generated: bool,
    pub interval_secs: i64,
    pub tile_width: i32,
    pub tile_height: i32,
    pub cols: i32,
    pub rows: i32,
    pub count: i64,
    pub tiles: Vec<TrickplayTileDto>,
}

/// Request body for `POST /api/v1/watch/items/:id/progress` (alias kept for
/// readability in clients) and `POST .../played`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayedRequest {
    pub watched: bool,
}

/// Request body for favorite toggles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FavoriteRequest {
    pub favorite: bool,
}

/// Request body for `POST /api/v1/watch/items/:id/collection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchCollectionToggleRequest {
    pub collection_id: i64,
    pub add: bool,
}

/// User watch list (`/watch/likes`, `/watch/history`, `/watch/continue`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchListDto {
    pub items: Vec<WatchItemCard>,
    pub page: PageInfo,
}

/// Patch-ish request for scanning a library (`POST /api/v1/admin/libraries/:id/scan`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanRequest {
    #[serde(default)]
    pub library_id: Option<i64>,
    #[serde(default)]
    pub force: Option<bool>,
}

/// Response returned immediately by scan trigger endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanAccepted {
    pub scan_id: String,
    pub libraries: Vec<i64>,
}

/// Candidate returned by Watch manual Identify (`GET /api/v1/watch/{items|series}/:id/identify`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchIdentifyCandidate {
    pub provider: crate::read::MetadataProviderId,
    pub provider_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<f32>,
    #[serde(default)]
    pub genres: Vec<String>,
}

/// Response for Watch manual Identify search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchIdentifySearchResponse {
    pub query: String,
    pub candidates: Vec<WatchIdentifyCandidate>,
    pub providers: Vec<crate::read::IdentifyProviderStatus>,
}

/// Request to apply a Watch metadata candidate (poster, banner/backdrop, overview, rating, genres).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchApplyIdentifyRequest {
    pub provider: crate::read::MetadataProviderId,
    pub provider_id: String,
    pub title: String,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub poster_url: Option<String>,
    #[serde(default)]
    pub backdrop_url: Option<String>,
    #[serde(default)]
    pub rating: Option<f32>,
    #[serde(default)]
    pub genres: Vec<String>,
}

/// Result of applying Watch metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchApplyIdentifyResponse {
    pub updated: bool,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_tier_wire_names() {
        let t = PlaybackTier::DirectPlay;
        assert_eq!(
            serde_json::to_string(&t).ok().as_deref(),
            Some("\"direct_play\"")
        );
        assert_eq!(t.as_str(), "direct_play");
    }

    #[test]
    fn item_card_round_trips() {
        let card = WatchItemCard {
            id: 4,
            library_id: 1,
            series_id: Some(2),
            kind: WatchItemKind::Episode,
            title: "Pilot".into(),
            subtitle: Some("Show".into()),
            year: Some(2020),
            season_number: Some(1),
            episode_number: Some(1),
            duration_ms: 1_500_000,
            overview: None,
            palette_seed: Some(0xff336699),
            poster_url: Some("/api/v1/watch/artwork/2/poster".into()),
            backdrop_url: None,
            added_at: 100,
            progress: None,
            favorite: false,
            progress_pct: 0.0,
        };
        let text = serde_json::to_string(&card);
        assert!(text.is_ok());
        if let Ok(text) = text {
            let back: Result<WatchItemCard, _> = serde_json::from_str(&text);
            assert_eq!(back.ok(), Some(card));
        }
    }
}
