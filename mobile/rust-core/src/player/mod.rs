//! In-house native Rust video playback engine for Android + host Linux tests.

pub mod demux_mkv;
pub mod demux_mp4;
pub mod engine;
pub mod hls;
pub mod ndk_media;
pub mod subtitles;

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
    pub codec_private: Vec<u8>,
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
#[derive(Debug, Clone, Serialize, Deserialize)]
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
}
