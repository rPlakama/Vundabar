//! In-house native Rust media playback engine for Android + host Linux tests.
//!
//! The engine is split into small focused modules:
//!
//! - [`queue`] — pure-Rust Listen/Watch queue state machine (web-parity).
//! - [`source`] / [`http`] — bounded local `pread` and HTTP Range sources.
//! - `demux_*` — streaming MP4, MKV, HLS fMP4 and audio container demuxers.
//! - [`ring`] — byte-budgeted PCM ring buffer.
//! - [`sync`] — audio-master clock + video scheduling / decode state machine.
//! - [`pipeline`] — cross-platform pipeline facade (Android NDK or host stub).
//! - [`engine`] — player lifecycle, fallback ladder, subtitles and auto-advance.

#[cfg(target_os = "android")]
pub mod android_pipeline;
pub mod audio_demux;
pub mod demux;
pub mod demux_adts;
pub mod demux_aiff;
pub mod demux_flac;
pub mod demux_hls;
pub mod demux_mkv;
pub mod demux_mp3;
pub mod demux_mp4;
pub mod demux_ogg;
pub mod demux_wav;
pub mod engine;
pub mod flac_bitstream;
pub mod hls;
pub mod host_pipeline;
pub mod http;
pub mod mkv_stream;
pub mod mp4_file;
pub mod ndk_media;
#[cfg(target_os = "android")]
pub mod ndk_ffi;
pub mod pipeline;
pub mod queue;
pub mod reader;
pub mod ring;
pub mod source;
pub mod subtitles;
pub mod sync;

#[cfg(test)]
#[path = "test_support.rs"]
pub(crate) mod test_support;

#[cfg(test)]
#[path = "fixtures_tests.rs"]
mod fixtures_tests;

use serde::{Deserialize, Serialize};

/// Deterministic playback lifecycle state mirrored to Jetpack Compose UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerState {
    Idle,
    Loading,
    Buffering,
    Playing,
    Paused,
    Ended,
    Error,
}

/// Ordered fallback ladder tried at most once per session on decode/stream failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FallbackTier {
    DirectPlayHw,
    DirectPlaySw,
    HlsRemux,
    HlsHwTranscode,
    HlsSwTranscode,
}

impl FallbackTier {
    /// Advance to the next fallback rung, or `None` when exhausted.
    #[must_use]
    pub fn next(self) -> Option<Self> {
        match self {
            Self::DirectPlayHw => Some(Self::DirectPlaySw),
            Self::DirectPlaySw => Some(Self::HlsRemux),
            Self::HlsRemux => Some(Self::HlsHwTranscode),
            Self::HlsHwTranscode => Some(Self::HlsSwTranscode),
            Self::HlsSwTranscode => None,
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::DirectPlayHw => "Direct Play (HW)",
            Self::DirectPlaySw => "Direct Play (SW)",
            Self::HlsRemux => "HLS Remux",
            Self::HlsHwTranscode => "HLS HW Transcode",
            Self::HlsSwTranscode => "HLS SW Transcode",
        }
    }
}

/// Track kind surfaced by the native MKV/MP4 demuxers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    Video,
    Audio,
    Subtitle,
}

/// One demuxed stream inside an MKV/MP4/HLS source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemuxTrack {
    pub track_number: u32,
    pub kind: TrackKind,
    pub codec_id: String,
    pub language: Option<String>,
    pub name: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    /// Primary codec configuration (`csd-0`): avcC/hvcC/esds, FLAC STREAMINFO,
    /// OpusHead, Vorbis identification header, etc.
    pub codec_private: Vec<u8>,
    /// Additional codec configuration entries mapped to `csd-1`, `csd-2`, ...
    /// (used by Opus delay/pre-roll and Vorbis comment/setup headers). Omitted
    /// from JSON when empty for backwards compatibility.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_codec_config: Vec<Vec<u8>>,
    pub is_default: bool,
}

/// One encoded access unit emitted by a demuxer.
#[derive(Debug, Clone)]
pub struct DemuxPacket {
    pub track_number: u32,
    pub kind: TrackKind,
    pub pts_us: i64,
    pub duration_us: i64,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// Active subtitle cue rendered by Jetpack Compose over the `SurfaceView`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveSubtitleCue {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

/// Opening parameters passed from Kotlin into [`engine::RustPlayerEngine::open`].
#[derive(Clone, Serialize, Deserialize)]
pub struct OpenMediaRequest {
    pub item_id: i64,
    pub url: String,
    pub is_hls: bool,
    pub is_local_file: bool,
    #[serde(default)]
    pub tier: Option<String>,
    #[serde(default)]
    pub codecs: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub auth_header_name: Option<String>,
    #[serde(default)]
    pub auth_header_value: Option<String>,
    #[serde(default)]
    pub csrf_token: Option<String>,
    #[serde(default)]
    pub start_position_ms: i64,
    #[serde(default)]
    pub hls_start_ms: i64,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub prefer_software_decode: bool,
}

impl std::fmt::Debug for OpenMediaRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenMediaRequest")
            .field("item_id", &self.item_id)
            .field("url", &self.url)
            .field("is_hls", &self.is_hls)
            .field("is_local_file", &self.is_local_file)
            .field("auth_header_name", &self.auth_header_name)
            .field("auth_header_value", &self.auth_header_value.as_ref().map(|_| "[redacted]"))
            .field("csrf_token", &self.csrf_token.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

/// Repeat mode for the audio queue; mirrors `REPEAT_MODES` in
/// `web/js/listen/audio_engine.js` (`off` -> `all` -> `one` -> `off`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    /// Wire / snapshot string representation.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::All => "all",
            Self::One => "one",
        }
    }

    /// Parse the wire string; unknown or non-string values fall back to `off`
    /// exactly like the web queue's `normalizeRepeat`.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "all" => Self::All,
            "one" => Self::One,
            _ => Self::Off,
        }
    }

    /// Next mode in the `off -> all -> one -> off` cycle.
    #[must_use]
    pub fn cycled(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

/// One queued Watch or Listen item exchanged over the JNI
/// `nativeQueueCommand` contract. Unknown JSON fields are ignored; optional
/// fields default to `None` / `false` / `0` so older or leaner producers stay
/// compatible.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueItem {
    #[serde(default)]
    pub item_id: i64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub is_hls: bool,
    #[serde(default)]
    pub is_local_file: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub tier: Option<String>,
    #[serde(default)]
    pub codecs: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub auth_header_name: Option<String>,
    #[serde(default)]
    pub auth_header_value: Option<String>,
    #[serde(default)]
    pub csrf_token: Option<String>,
    #[serde(default)]
    pub start_position_ms: i64,
    #[serde(default)]
    pub hls_start_ms: i64,
    #[serde(default)]
    pub prefer_software_decode: bool,
}

impl std::fmt::Debug for QueueItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueueItem")
            .field("item_id", &self.item_id)
            .field("title", &self.title)
            .field("is_hls", &self.is_hls)
            .field("is_local_file", &self.is_local_file)
            .field("auth_header_name", &self.auth_header_name)
            .field("auth_header_value", &self.auth_header_value.as_ref().map(|_| "[redacted]"))
            .field("csrf_token", &self.csrf_token.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

impl QueueItem {
    /// Convert a queued media item into the legacy `OpenMediaRequest` shape
    /// consumed by the native pump.
    #[must_use]
    pub fn to_open_request(&self) -> OpenMediaRequest {
        OpenMediaRequest {
            item_id: self.item_id,
            url: self.url.clone(),
            is_hls: self.is_hls,
            is_local_file: self.is_local_file,
            tier: self.tier.clone(),
            codecs: self.codecs.clone(),
            session_id: self.session_id.clone(),
            base_url: self.base_url.clone(),
            auth_header_name: self.auth_header_name.clone(),
            auth_header_value: self.auth_header_value.clone(),
            csrf_token: self.csrf_token.clone(),
            start_position_ms: self.start_position_ms,
            hls_start_ms: self.hls_start_ms,
            duration_ms: self.duration_ms,
            prefer_software_decode: self.prefer_software_decode,
        }
    }

    /// Build a queue item from the legacy Watch `nativeOpen` request so both
    /// entry points share one engine/queue implementation.
    #[must_use]
    pub fn from_open_request(req: &OpenMediaRequest) -> Self {
        Self {
            item_id: req.item_id,
            url: req.url.clone(),
            is_hls: req.is_hls,
            is_local_file: req.is_local_file,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            cover_url: None,
            duration_ms: req.duration_ms,
            mime_type: None,
            tier: req.tier.clone(),
            codecs: req.codecs.clone(),
            session_id: req.session_id.clone(),
            base_url: req.base_url.clone(),
            auth_header_name: req.auth_header_name.clone(),
            auth_header_value: req.auth_header_value.clone(),
            csrf_token: req.csrf_token.clone(),
            start_position_ms: req.start_position_ms,
            hls_start_ms: req.hls_start_ms,
            prefer_software_decode: req.prefer_software_decode,
        }
    }
}

fn default_queue_index() -> i32 {
    -1
}

fn default_repeat_string() -> String {
    RepeatMode::Off.as_str().to_owned()
}

/// Live UI & Stats-for-Nerds snapshot polled/emitted to Jetpack Compose.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerSnapshot {
    pub state: PlayerState,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub buffered_ms: i64,
    pub buffered_ahead_ms: i64,
    pub rate: f32,
    pub volume: f32,
    pub muted: bool,
    pub video_width: u32,
    pub video_height: u32,
    pub video_codec: String,
    pub audio_codec: String,
    pub tier: String,
    pub fallback_rung: FallbackTier,
    pub hls_session_id: Option<String>,
    pub dropped_frames: u64,
    pub selected_audio_track: Option<u32>,
    pub selected_subtitle_track: Option<u32>,
    pub tracks: Vec<DemuxTrack>,
    pub active_subtitles: Vec<ActiveSubtitleCue>,
    pub error: Option<String>,
    pub surface_attached: bool,
    pub using_native_ndk: bool,
    /// Index into the raw queue `items` list (not the shuffle order); `-1` when
    /// the queue is empty.
    #[serde(default = "default_queue_index")]
    pub queue_index: i32,
    #[serde(default)]
    pub queue_len: u32,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default = "default_repeat_string")]
    pub repeat: String,
    #[serde(default)]
    pub current_title: String,
    #[serde(default)]
    pub current_artist: String,
    #[serde(default)]
    pub current_album: String,
    #[serde(default)]
    pub current_cover_url: Option<String>,
    #[serde(default)]
    pub is_audio_only: bool,
}
