//! Shared native `mpv` playback DTOs exchanged between Rust and the WebView bridge.

use serde::{Deserialize, Serialize};
use vundabar_types::WatchSegmentDto;

/// Track exposed by `mpv`'s `track-list` JSON property.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpvTrack {
    pub id: i64,
    pub kind: String,
    pub lang: Option<String>,
    pub title: Option<String>,
    pub codec: Option<String>,
    pub selected: bool,
}

/// Chapter exposed by `mpv` / Vundabar detail metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpvChapter {
    pub index: i64,
    pub title: String,
    pub start_ms: i64,
}

/// Live native `mpv` playback state pushed to the injected controls overlay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NowPlayingState {
    pub item_id: i64,
    pub title: String,
    pub paused: bool,
    pub position_ms: i64,
    pub duration_ms: i64,
    #[serde(default = "default_volume")]
    pub volume: f64,
    #[serde(default)]
    pub muted: bool,
    #[serde(default = "default_speed")]
    pub speed: f64,
    #[serde(default)]
    pub sub_delay_secs: f64,
    #[serde(default)]
    pub audio_tracks: Vec<MpvTrack>,
    #[serde(default)]
    pub sub_tracks: Vec<MpvTrack>,
    #[serde(default)]
    pub selected_aid: Option<i64>,
    #[serde(default)]
    pub selected_sid: Option<i64>,
    #[serde(default)]
    pub chapters: Vec<MpvChapter>,
    #[serde(default)]
    pub current_chapter: Option<i64>,
    #[serde(default)]
    pub skip_segments: Vec<WatchSegmentDto>,
    #[serde(default)]
    pub playback_mode: String,
    #[serde(default)]
    pub fallback_hls_url: Option<String>,
    #[serde(default)]
    pub next_item_id: Option<i64>,
    #[serde(default)]
    pub next_item_title: Option<String>,
    #[serde(default)]
    pub auto_play_next: bool,
    #[serde(default)]
    pub last_error: Option<String>,
}

fn default_volume() -> f64 {
    100.0
}

fn default_speed() -> f64 {
    1.0
}
