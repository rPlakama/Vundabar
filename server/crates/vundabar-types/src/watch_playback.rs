//! Server-to-client playback pipeline hints and deterministic fallback ladder
//! DTOs returned inside [`crate::watch::PlaybackInfo`] (including Direct Play).

use serde::{Deserialize, Serialize};

/// Deterministic delivery & capability hints telling Web and Android clients
/// how to configure video HDR/DV output and audio passthrough/decoding.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackPipelineHints {
    /// Effective HDR format delivered to the client (`sdr`, `hdr10`,
    /// `hdr10_plus`, `hlg`, `dolby_vision`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_hdr_format: Option<String>,
    /// Original source HDR kind (`sdr`, `hdr10`, `hdr10_plus`, `hlg`,
    /// `dv_p5`, `dv_p7`, `dv_p8_1`, `dv_p8_4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_hdr_format: Option<String>,
    /// Source Dolby Vision profile when present (`5`, `7`, `8`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dv_profile: Option<i32>,
    /// Base-layer compatibility ID (`1` = HDR10, `4` = HLG, `6` = Blu-ray HDR10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dv_bl_compat_id: Option<i32>,
    /// Fallback HDR format when Dolby Vision RPU is stripped/ignored (`hdr10` | `hlg` | `none`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dv_fallback_format: Option<String>,
    /// True when the video stream is tone-mapped to SDR or requires client tone mapping.
    #[serde(default)]
    pub requires_tone_mapping: bool,
    /// Video delivery mode (`direct`, `copy`, `copy_strip_dovi`, `tonemap`, `transcode`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_delivery: Option<String>,
    /// Audio delivery mode (`passthrough`, `decode`, `downmix`, `transcode`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_delivery: Option<String>,
    /// Channel count delivered to the client (e.g. `2`, `6`, `8`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_output_channels: Option<i32>,
    /// Compatible same-language alternative audio track index when the default
    /// track requires transcoding (e.g. AC-3 5.1 alongside TrueHD Atmos).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_audio_index: Option<i32>,
    /// Preferred client decoder (`hw` | `sw` | `auto`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_decoder: Option<String>,
    /// Normalized UI badges (e.g. `["4K", "DV P8.1", "HDR10", "TrueHD Atmos"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub badges: Vec<String>,
    /// Machine-readable planner decision codes (for diagnostics & recovery).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decision_codes: Vec<String>,
    /// Applied compatibility actions (e.g. `["dv_p7_strip_hdr10", "audio_truehd_to_eac3_5_1"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compat_actions: Vec<String>,
    /// Non-fatal diagnostic warning (e.g. DV Profile 5 without server `libplacebo`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// One rung in the server-suggested client recovery ladder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackStepDto {
    pub step: String,
    pub reason: String,
}
