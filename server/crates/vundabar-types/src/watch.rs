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
    /// Optional client timestamp (Unix ms) for offline sync conflict checks;
    /// updates older than the server's stored `updated_at` are ignored unless
    /// `force_reset` is `true`.
    #[serde(default)]
    pub client_updated_at: Option<i64>,
    /// Explicitly allow resetting/overwriting newer server progress.
    #[serde(default)]
    pub force_reset: Option<bool>,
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

/// How the playback planner auto-selects a subtitle track when the request
/// does not name a valid explicit `subtitle_stream_index`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleMode {
    /// Only default/forced tracks: preferred-language default, preferred-language
    /// forced, overall default, overall forced. Tracks requiring burn-in are
    /// never auto-selected.
    #[default]
    Auto,
    /// Preferred-language track (default first), else a default/forced track,
    /// else the first text track. Tracks requiring burn-in are never
    /// auto-selected.
    Always,
    /// Preferred-language forced track, else any forced track, else none.
    Forced,
    /// Never auto-select a subtitle track; an explicit selection still applies.
    Off,
}

impl SubtitleMode {
    /// Wire name (`auto`, `always`, `forced`, `off`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Forced => "forced",
            Self::Off => "off",
        }
    }

    /// Parse a wire name case-insensitively.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "always" => Some(Self::Always),
            "forced" => Some(Self::Forced),
            "off" => Some(Self::Off),
            _ => None,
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
    /// Preferred audio track language, matched case-insensitively across
    /// ISO 639-1 / ISO 639-2 codes and BCP-47-like tags (e.g. `en`, `eng`,
    /// `pt-BR`). A valid explicit `audio_stream_index` still wins.
    #[serde(default)]
    pub preferred_audio_language: Option<String>,
    /// Preferred subtitle track language (same matching rules as audio).
    #[serde(default)]
    pub preferred_subtitle_language: Option<String>,
    /// Auto subtitle selection mode; omitted means [`SubtitleMode::Auto`].
    #[serde(default)]
    pub subtitle_mode: Option<SubtitleMode>,
    /// Prefer software H.264/AAC transcoding even when a hardware encoder is
    /// configured and available. `force_transcode` still forces transcoding.
    #[serde(default)]
    pub force_software_transcode: Option<bool>,
    /// Client-supported containers for Direct Play (e.g. `["mkv","mp4","webm","mov","ts"]`).
    /// When omitted, defaults to web-safe MP4/WebM only.
    #[serde(default)]
    pub supported_containers: Option<Vec<String>>,
    /// True when the client can switch non-default embedded audio streams natively
    /// during Direct Play without server remuxing (e.g. Android ExoPlayer/Rust player).
    #[serde(default)]
    pub supports_multi_audio_direct: Option<bool>,
    /// Client-supported HDR transfer formats (e.g. `["hdr10","hlg","dv"]`).
    #[serde(default)]
    pub supported_hdr_formats: Option<Vec<String>>,
    /// Optional bitrate cap in bits/sec; streams exceeding this transcode.
    #[serde(default)]
    pub max_bitrate_bps: Option<u64>,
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
    /// `true` when the codec is image-based and cannot be converted to WebVTT
    /// (it would need burn-in). The planner never auto-selects these tracks and
    /// an explicit selection returns a 422 `validation_failed` error.
    #[serde(default)]
    pub requires_burn_in: bool,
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
    /// Actual start offset (ms) for HLS sessions so clients compute `hls_start_ms + local_pos`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hls_start_ms: Option<i64>,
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

/// Response for `POST /api/v1/watch/playback/sessions/{session_id}/heartbeat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackSessionHeartbeatDto {
    pub session_id: String,
    /// Unix milliseconds at which the refreshed idle lease expires.
    pub expires_at: i64,
}

/// Per-account playback preferences (`GET|PUT /api/v1/watch/playback/preferences`).
///
/// Omitted fields fall back to the defaults below when deserializing a
/// preference payload: no language preferences, [`SubtitleMode::Auto`] and
/// `auto_play_next = true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackPreferencesDto {
    /// Preferred audio language tag (normalized lowercase BCP-47-like, e.g.
    /// `en`, `eng`, `pt-br`); `None` means no preference.
    #[serde(default)]
    pub audio_language: Option<String>,
    /// Preferred subtitle language tag; `None` means no preference.
    #[serde(default)]
    pub subtitle_language: Option<String>,
    /// Subtitle auto-selection mode (default [`SubtitleMode::Auto`]).
    #[serde(default)]
    pub subtitle_mode: SubtitleMode,
    /// Automatically play the next episode when the current one finishes.
    #[serde(default = "default_auto_play_next")]
    pub auto_play_next: bool,
}

fn default_auto_play_next() -> bool {
    true
}

impl Default for PlaybackPreferencesDto {
    fn default() -> Self {
        Self {
            audio_language: None,
            subtitle_language: None,
            subtitle_mode: SubtitleMode::Auto,
            auto_play_next: true,
        }
    }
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
    fn subtitle_mode_wire_names_and_default() {
        assert_eq!(SubtitleMode::default(), SubtitleMode::Auto);
        for (mode, name) in [
            (SubtitleMode::Auto, "auto"),
            (SubtitleMode::Always, "always"),
            (SubtitleMode::Forced, "forced"),
            (SubtitleMode::Off, "off"),
        ] {
            let text = serde_json::to_string(&mode);
            assert_eq!(text.ok(), Some(format!("\"{name}\"")));
            assert_eq!(SubtitleMode::parse(name), Some(mode));
            assert_eq!(mode.as_str(), name);
        }
        assert_eq!(SubtitleMode::parse("ALWAYS"), Some(SubtitleMode::Always));
        assert_eq!(SubtitleMode::parse("sometimes"), None);
    }

    #[test]
    fn playback_info_request_accepts_new_optional_fields() {
        let parsed: Result<PlaybackInfoRequest, _> = serde_json::from_str(
            r#"{"audio_stream_index":2,"preferred_audio_language":"ja","preferred_subtitle_language":"eng","subtitle_mode":"forced","force_software_transcode":true}"#,
        );
        let req = parsed.ok();
        assert_eq!(
            req,
            Some(PlaybackInfoRequest {
                audio_stream_index: Some(2),
                preferred_audio_language: Some("ja".into()),
                preferred_subtitle_language: Some("eng".into()),
                subtitle_mode: Some(SubtitleMode::Forced),
                force_software_transcode: Some(true),
                ..PlaybackInfoRequest::default()
            })
        );
        // Older clients omitting the new fields still parse.
        let old: Result<PlaybackInfoRequest, _> = serde_json::from_str(r#"{"max_height":720}"#);
        let old = old.ok();
        assert_eq!(
            old,
            Some(PlaybackInfoRequest {
                max_height: Some(720),
                ..PlaybackInfoRequest::default()
            })
        );
    }

    #[test]
    fn subtitle_track_requires_burn_in_defaults_false_for_old_payloads() {
        let parsed: Result<SubtitleTrackDto, _> = serde_json::from_str(
            r#"{"index":3,"language":"eng","title":null,"codec":"subrip","format":"vtt","is_default":false,"is_forced":false,"url":"/api/v1/watch/subtitles/2/3"}"#,
        );
        assert!(parsed.is_ok());
        assert_eq!(parsed.ok().map(|track| track.requires_burn_in), Some(false));
    }

    #[test]
    fn preferences_round_trip_and_defaults() {
        let defaults = PlaybackPreferencesDto::default();
        assert_eq!(defaults.audio_language, None);
        assert_eq!(defaults.subtitle_language, None);
        assert_eq!(defaults.subtitle_mode, SubtitleMode::Auto);
        assert!(defaults.auto_play_next);
        assert_eq!(
            serde_json::from_str::<PlaybackPreferencesDto>("{}").ok(),
            Some(defaults.clone())
        );
        let prefs = PlaybackPreferencesDto {
            audio_language: Some("ja".into()),
            subtitle_language: Some("pt-br".into()),
            subtitle_mode: SubtitleMode::Forced,
            auto_play_next: false,
        };
        let text = serde_json::to_string(&prefs);
        assert!(text.is_ok());
        if let Ok(text) = text {
            assert_eq!(
                serde_json::from_str::<PlaybackPreferencesDto>(&text).ok(),
                Some(prefs)
            );
        }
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
