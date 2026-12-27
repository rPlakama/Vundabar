//! Pure, deterministic TrueHD/DTS + HDR10/HDR10+/Dolby Vision compatibility
//! decision engine.
//!
//! Zero I/O, zero Axum/SQLite coupling — 100% unit-testable across all combinations
//! of source formats, client capabilities, and server FFmpeg capabilities.

use vundabar_probe::dovi::dovi_fallback_hdr_format;
use vundabar_types::{FallbackStepDto, PlaybackInfoRequest, PlaybackPipelineHints};

use super::codec::{self, HwKind};
use super::ffmpeg_caps::ServerMediaCaps;
use super::media::StreamRow;

/// Target audio codec when Direct Stream / transcode re-encodes audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioTranscodeCodec {
    Eac3,
    Ac3,
    Opus,
    Aac,
}

impl AudioTranscodeCodec {
    #[must_use]
    pub const fn ffmpeg_encoder(self) -> &'static str {
        match self {
            Self::Eac3 => "eac3",
            Self::Ac3 => "ac3",
            Self::Opus => "libopus",
            Self::Aac => "aac",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Eac3 => "EAC3",
            Self::Ac3 => "AC3",
            Self::Opus => "Opus",
            Self::Aac => "AAC",
        }
    }
}

/// Exact parameters for audio transcoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioTarget {
    pub codec: AudioTranscodeCodec,
    pub channels: u8,
    pub bitrate_kbps: u32,
    pub sample_rate: u32,
    pub night_mode: bool,
    pub source_channels: u8,
}

impl Default for AudioTarget {
    fn default() -> Self {
        Self {
            codec: AudioTranscodeCodec::Aac,
            channels: 2,
            bitrate_kbps: 192,
            sample_rate: 48_000,
            night_mode: false,
            source_channels: 2,
        }
    }
}

/// Selected HDR→SDR tone-mapping backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TonemapBackend {
    VulkanPlacebo,
    Opencl,
    Vaapi,
    Zscale,
}

impl TonemapBackend {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VulkanPlacebo => "vulkan_placebo",
            Self::Opencl => "opencl",
            Self::Vaapi => "vaapi",
            Self::Zscale => "zscale",
        }
    }
}

/// Extra video compatibility transform applied during Remux / Transcode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VideoCompatAction {
    #[default]
    None,
    /// Strip Dolby Vision RPU/EL NALs (62-63) so HDR10 base layer plays cleanly.
    StripDoviToHdr10,
    /// Tone-map HDR/DV to BT.709 SDR during video transcode.
    TonemapToSdr(TonemapBackend),
}

/// Complete compatibility evaluation result consumed by `planner.rs`.
#[derive(Debug, Clone)]
pub struct CompatDecision {
    pub video_requires_transcode: bool,
    pub video_compat: VideoCompatAction,
    pub audio_requires_transcode: bool,
    pub audio_target: AudioTarget,
    pub hls_video_range: Option<&'static str>,
    pub pipeline: PlaybackPipelineHints,
    pub fallback_ladder: Vec<FallbackStepDto>,
}

/// Evaluate HDR/DV + TrueHD/DTS compatibility for one playback request.
#[must_use]
pub fn evaluate_compat(
    video: &StreamRow,
    selected_audio: Option<&StreamRow>,
    all_audio: &[&StreamRow],
    req: &PlaybackInfoRequest,
    server_caps: ServerMediaCaps,
) -> CompatDecision {
    let mut decision_codes = Vec::new();
    let mut compat_actions = Vec::new();
    let mut warning: Option<String> = None;

    let source_hdr = video.hdr_kind();
    let client_hdrs = normalized_set(req.supported_hdr_formats.as_deref());
    let client_dv_profiles = req.supported_dv_profiles.as_deref().unwrap_or(&[]);
    let client_has_hdr_info = req.supported_hdr_formats.is_some();
    let supports_dv_fallback = req.supports_dv_hdr10_fallback.unwrap_or(true);
    let supports_client_tonemap = req.supports_hdr_tonemapping.unwrap_or(false);

    let (video_requires_transcode, video_compat, effective_hdr, dv_fallback, hls_range) =
        evaluate_video_hdr(
            video,
            source_hdr.as_deref(),
            client_has_hdr_info,
            &client_hdrs,
            client_dv_profiles,
            supports_dv_fallback,
            supports_client_tonemap,
            server_caps,
            &mut decision_codes,
            &mut compat_actions,
            &mut warning,
        );

    let (audio_requires_transcode, audio_delivery, audio_target, recommended_audio_index) =
        evaluate_audio(
            selected_audio,
            all_audio,
            req,
            server_caps,
            &mut decision_codes,
            &mut compat_actions,
        );

    let badges = build_badges(video, selected_audio);
    let audio_output_channels = if audio_requires_transcode {
        Some(i32::from(audio_target.channels))
    } else {
        selected_audio.and_then(|a| a.channels)
    };

    let video_delivery = match (video_requires_transcode, video_compat) {
        (true, VideoCompatAction::TonemapToSdr(_)) => "tonemap",
        (true, _) => "transcode",
        (false, VideoCompatAction::StripDoviToHdr10) => "copy_strip_dovi",
        (false, _) => "direct",
    };

    let pipeline = PlaybackPipelineHints {
        effective_hdr_format: Some(effective_hdr.to_owned()),
        source_hdr_format: source_hdr.or_else(|| Some("sdr".to_owned())),
        dv_profile: video.dv_profile,
        dv_bl_compat_id: video.dv_bl_compat_id,
        dv_fallback_format: dv_fallback.map(str::to_owned),
        requires_tone_mapping: matches!(video_compat, VideoCompatAction::TonemapToSdr(_)),
        video_delivery: Some(video_delivery.to_owned()),
        audio_delivery: Some(audio_delivery.to_owned()),
        audio_output_channels,
        recommended_audio_index,
        preferred_decoder: Some("hw".to_owned()),
        badges,
        decision_codes,
        compat_actions,
        warning,
    };

    let fallback_ladder = build_fallback_ladder(video, selected_audio);

    CompatDecision {
        video_requires_transcode,
        video_compat,
        audio_requires_transcode,
        audio_target,
        hls_video_range: hls_range,
        pipeline,
        fallback_ladder,
    }
}

#[allow(clippy::too_many_arguments, reason = "pure HDR/DV decision matrix")]
fn evaluate_video_hdr(
    video: &StreamRow,
    source_hdr: Option<&str>,
    client_has_hdr_info: bool,
    client_hdrs: &[String],
    client_dv_profiles: &[i32],
    supports_dv_fallback: bool,
    supports_client_tonemap: bool,
    caps: ServerMediaCaps,
    codes: &mut Vec<String>,
    actions: &mut Vec<String>,
    warning: &mut Option<String>,
) -> (
    bool,
    VideoCompatAction,
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
) {
    let Some(hdr) = source_hdr else {
        return (false, VideoCompatAction::None, "sdr", None, None);
    };

    let has_hdr = |name: &str| client_hdrs.iter().any(|h| h == name);
    let has_dv = has_hdr("dv") || has_hdr("dolby_vision");
    let has_hdr10 = has_hdr("hdr10") || has_hdr("hdr10_plus") || has_hdr("hdr10plus");
    let has_hlg = has_hdr("hlg");

    // Legacy callers that omit `supported_hdr_formats` entirely keep previous
    // passthrough behaviour except for DV Profile 5 which never plays on SDR.
    if !client_has_hdr_info && hdr != "dv_p5" {
        let effective = match hdr {
            "hlg" => "hlg",
            "hdr10_plus" => "hdr10_plus",
            "dv_p7" | "dv_p8_1" | "dv_p8_4" | "dv_p8" | "dolby_vision" => "dolby_vision",
            _ => "hdr10",
        };
        let fallback = video
            .dv_profile
            .and_then(|p| dovi_fallback_hdr_format(p, video.dv_bl_compat_id.unwrap_or(0)));
        let range = if matches!(hdr, "hlg" | "dv_p8_4") {
            Some("HLG")
        } else {
            Some("PQ")
        };
        return (false, VideoCompatAction::None, effective, fallback, range);
    }

    match hdr {
        "dv_p5" => {
            if has_dv && (client_dv_profiles.is_empty() || client_dv_profiles.contains(&5)) {
                codes.push("video_direct_dv_p5".to_owned());
                (
                    false,
                    VideoCompatAction::None,
                    "dolby_vision",
                    Some("none"),
                    Some("PQ"),
                )
            } else if caps.can_tonemap_dv_p5() {
                codes.push("dv_p5_incompatible_tonemap".to_owned());
                actions.push("tonemap_dv_p5_libplacebo".to_owned());
                (
                    true,
                    VideoCompatAction::TonemapToSdr(TonemapBackend::VulkanPlacebo),
                    "sdr",
                    Some("none"),
                    None,
                )
            } else {
                codes.push("unsupported_dv_profile_5".to_owned());
                *warning = Some(
                    "Dolby Vision Profile 5 requires a DV-capable client or Vundabar server-compat (libplacebo/Vulkan) for accurate color.".to_owned(),
                );
                (
                    false,
                    VideoCompatAction::None,
                    "dolby_vision",
                    Some("none"),
                    Some("PQ"),
                )
            }
        }
        "dv_p7" => {
            if has_dv && client_dv_profiles.contains(&7) {
                codes.push("video_direct_dv_p7".to_owned());
                (
                    false,
                    VideoCompatAction::None,
                    "dolby_vision",
                    Some("hdr10"),
                    Some("PQ"),
                )
            } else if has_hdr10 && supports_dv_fallback {
                codes.push("dv_p7_fallback_hdr10".to_owned());
                let action = if caps.has_filter_units {
                    actions.push("dv_p7_strip_hdr10".to_owned());
                    VideoCompatAction::StripDoviToHdr10
                } else {
                    VideoCompatAction::None
                };
                (false, action, "hdr10", Some("hdr10"), Some("PQ"))
            } else {
                select_hdr_to_sdr(supports_client_tonemap, caps, "dv_p7", codes, actions)
            }
        }
        "dv_p8_1" | "dv_p8" | "dolby_vision" => {
            let p = video.dv_profile.unwrap_or(8);
            if has_dv && (client_dv_profiles.is_empty() || client_dv_profiles.contains(&p)) {
                codes.push("video_direct_dv_p8".to_owned());
                (
                    false,
                    VideoCompatAction::None,
                    "dolby_vision",
                    Some("hdr10"),
                    Some("PQ"),
                )
            } else if has_hdr10 && supports_dv_fallback {
                codes.push("dv_p8_fallback_hdr10".to_owned());
                (
                    false,
                    VideoCompatAction::None,
                    "hdr10",
                    Some("hdr10"),
                    Some("PQ"),
                )
            } else {
                select_hdr_to_sdr(supports_client_tonemap, caps, "dv_p8", codes, actions)
            }
        }
        "dv_p8_4" => {
            if has_dv && (client_dv_profiles.is_empty() || client_dv_profiles.contains(&8)) {
                codes.push("video_direct_dv_p8_4".to_owned());
                (
                    false,
                    VideoCompatAction::None,
                    "dolby_vision",
                    Some("hlg"),
                    Some("HLG"),
                )
            } else if has_hlg && supports_dv_fallback {
                codes.push("dv_p8_4_fallback_hlg".to_owned());
                (
                    false,
                    VideoCompatAction::None,
                    "hlg",
                    Some("hlg"),
                    Some("HLG"),
                )
            } else {
                select_hdr_to_sdr(supports_client_tonemap, caps, "dv_p8_4", codes, actions)
            }
        }
        "hdr10" | "hdr10_plus" => {
            if has_hdr10 {
                codes.push("video_direct_hdr10".to_owned());
                let eff = if hdr == "hdr10_plus" && (has_hdr("hdr10_plus") || has_hdr("hdr10plus"))
                {
                    "hdr10_plus"
                } else {
                    "hdr10"
                };
                (false, VideoCompatAction::None, eff, None, Some("PQ"))
            } else {
                select_hdr_to_sdr(supports_client_tonemap, caps, "hdr10", codes, actions)
            }
        }
        "hlg" => {
            if has_hlg {
                codes.push("video_direct_hlg".to_owned());
                (false, VideoCompatAction::None, "hlg", None, Some("HLG"))
            } else {
                select_hdr_to_sdr(supports_client_tonemap, caps, "hlg", codes, actions)
            }
        }
        _ => (false, VideoCompatAction::None, "sdr", None, None),
    }
}

fn select_hdr_to_sdr(
    supports_client_tonemap: bool,
    caps: ServerMediaCaps,
    source_tag: &str,
    codes: &mut Vec<String>,
    actions: &mut Vec<String>,
) -> (
    bool,
    VideoCompatAction,
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
) {
    if supports_client_tonemap {
        codes.push(format!("{source_tag}_client_tonemap"));
        return (false, VideoCompatAction::None, "sdr", None, None);
    }
    let backend = best_tonemap_backend(caps);
    if let Some(backend) = backend {
        codes.push(format!("{source_tag}_server_tonemap"));
        actions.push(format!("tonemap_{}", backend.as_str()));
        (
            true,
            VideoCompatAction::TonemapToSdr(backend),
            "sdr",
            None,
            None,
        )
    } else {
        codes.push(format!("{source_tag}_no_server_tonemap"));
        (false, VideoCompatAction::None, "hdr10", None, Some("PQ"))
    }
}

#[must_use]
pub fn best_tonemap_backend(caps: ServerMediaCaps) -> Option<TonemapBackend> {
    if caps.can_tonemap_dv_p5() {
        Some(TonemapBackend::VulkanPlacebo)
    } else if caps.has_tonemap_opencl && caps.has_opencl && caps.has_dri_render_node {
        Some(TonemapBackend::Opencl)
    } else if caps.has_tonemap_vaapi && caps.has_vaapi && caps.has_dri_render_node {
        Some(TonemapBackend::Vaapi)
    } else if caps.has_zscale && caps.has_tonemap {
        Some(TonemapBackend::Zscale)
    } else {
        None
    }
}

/// Ensure a selected tone-map backend is compatible with the encoder path and
/// subtitle burn-in overlay. Hardware VAAPI-surface filters (`Opencl`, `Vaapi`)
/// cannot feed software `overlay` and cannot run when no VAAPI device is active.
#[must_use]
pub fn resolve_compatible_tonemap(
    backend: TonemapBackend,
    hw: Option<HwKind>,
    burn_in: bool,
    caps: Option<ServerMediaCaps>,
) -> TonemapBackend {
    let vaapi_ok = matches!(hw, Some(HwKind::Vaapi)) && !burn_in;
    if !vaapi_ok && matches!(backend, TonemapBackend::Opencl | TonemapBackend::Vaapi) {
        if caps.is_some_and(ServerMediaCaps::can_tonemap_dv_p5) {
            TonemapBackend::VulkanPlacebo
        } else {
            TonemapBackend::Zscale
        }
    } else {
        backend
    }
}

fn evaluate_audio(
    selected: Option<&StreamRow>,
    all_audio: &[&StreamRow],
    req: &PlaybackInfoRequest,
    caps: ServerMediaCaps,
    codes: &mut Vec<String>,
    actions: &mut Vec<String>,
) -> (bool, &'static str, AudioTarget, Option<i32>) {
    let Some(audio) = selected else {
        return (false, "decode", AudioTarget::default(), None);
    };

    let pref = req
        .audio_decode_preference
        .as_deref()
        .unwrap_or("auto")
        .trim()
        .to_ascii_lowercase();
    let force_server_audio = pref == "force_server_transcode";
    let passthrough_list = normalized_set(req.audio_passthrough_codecs.as_deref());
    let norm_codec_owned = codec::normalize_audio_codec(&audio.codec);
    let norm_codec = norm_codec_owned.as_str();
    let profile = audio.audio_profile.as_deref().unwrap_or(norm_codec);

    let can_passthrough = !force_server_audio
        && (passthrough_list
            .iter()
            .any(|c| c == norm_codec || c == profile));
    let can_decode = !force_server_audio
        && codec::is_client_audio_codec_supported(
            &audio.codec,
            req.supported_audio_codecs.as_deref(),
        );

    let max_ch = req.max_audio_channels.unwrap_or(2).clamp(2, 8);
    let src_ch = audio.channels.unwrap_or(2).clamp(1, 8);
    let night_mode = req.audio_night_mode.unwrap_or(false);

    if can_passthrough {
        codes.push(format!("audio_{norm_codec}_passthrough"));
        return (false, "passthrough", AudioTarget::default(), None);
    }
    if can_decode {
        let delivery = if src_ch > max_ch { "downmix" } else { "decode" };
        codes.push(format!("audio_{norm_codec}_{delivery}"));
        return (false, delivery, AudioTarget::default(), None);
    }

    // Look for a compatible same-language fallback track (e.g. AC-3 5.1 next to TrueHD Atmos).
    let recommended = all_audio
        .iter()
        .find(|cand| {
            cand.stream_index != audio.stream_index
                && same_lang(cand.language.as_deref(), audio.language.as_deref())
                && codec::is_client_audio_codec_supported(
                    &cand.codec,
                    req.supported_audio_codecs.as_deref(),
                )
        })
        .map(|cand| cand.stream_index);

    let target = pick_audio_target(req, caps, src_ch, max_ch, night_mode);
    codes.push(format!("audio_{norm_codec}_transcode"));
    actions.push(format!(
        "audio_{}_to_{}_{}ch",
        norm_codec,
        target.codec.label().to_ascii_lowercase(),
        target.channels
    ));
    (true, "transcode", target, recommended)
}

fn pick_audio_target(
    req: &PlaybackInfoRequest,
    caps: ServerMediaCaps,
    src_ch: i32,
    max_ch: i32,
    night_mode: bool,
) -> AudioTarget {
    let client_audio = normalized_set(req.supported_audio_codecs.as_deref());
    let supports = |c: &str| client_audio.iter().any(|x| x == c);
    let desired_ch = src_ch.min(max_ch).clamp(2, 8);
    let source_channels = u8::try_from(src_ch.clamp(1, 8)).unwrap_or(2);

    if desired_ch >= 6 && supports("eac3") && caps.has_eac3 {
        return AudioTarget {
            codec: AudioTranscodeCodec::Eac3,
            channels: 6, // FFmpeg native eac3 encoder caps at 5.1 (6ch).
            bitrate_kbps: 640,
            sample_rate: 48_000,
            night_mode,
            source_channels,
        };
    }
    if desired_ch >= 6 && supports("ac3") && caps.has_ac3 {
        return AudioTarget {
            codec: AudioTranscodeCodec::Ac3,
            channels: 6,
            bitrate_kbps: 640,
            sample_rate: 48_000,
            night_mode,
            source_channels,
        };
    }
    if desired_ch >= 6 && supports("opus") && caps.has_libopus {
        let ch = if desired_ch >= 8 { 8 } else { 6 };
        return AudioTarget {
            codec: AudioTranscodeCodec::Opus,
            channels: ch,
            bitrate_kbps: if ch >= 8 { 512 } else { 384 },
            sample_rate: 48_000,
            night_mode,
            source_channels,
        };
    }
    let aac_ch = if desired_ch >= 6 { 6 } else { 2 };
    AudioTarget {
        codec: AudioTranscodeCodec::Aac,
        channels: aac_ch,
        bitrate_kbps: if aac_ch >= 6 { 384 } else { 192 },
        sample_rate: 48_000,
        night_mode,
        source_channels,
    }
}

fn build_badges(video: &StreamRow, audio: Option<&StreamRow>) -> Vec<String> {
    let mut badges = Vec::new();
    if let Some(h) = video.height {
        if h >= 2000 {
            badges.push("4K".to_owned());
        } else if h >= 1000 {
            badges.push("1080p".to_owned());
        } else if h >= 700 {
            badges.push("720p".to_owned());
        }
    }
    if let Some(hdr) = video.hdr_kind() {
        match hdr.as_str() {
            "dv_p5" => badges.push("DV P5".to_owned()),
            "dv_p7" => {
                badges.push("DV P7".to_owned());
                badges.push("HDR10".to_owned());
            }
            "dv_p8_1" => {
                badges.push("DV P8.1".to_owned());
                badges.push("HDR10".to_owned());
            }
            "dv_p8_4" => {
                badges.push("DV P8.4".to_owned());
                badges.push("HLG".to_owned());
            }
            "dolby_vision" | "dv_p8" => badges.push("Dolby Vision".to_owned()),
            "hdr10_plus" => badges.push("HDR10+".to_owned()),
            "hdr10" => badges.push("HDR10".to_owned()),
            "hlg" => badges.push("HLG".to_owned()),
            _ => {}
        }
    }
    if let Some(a) = audio {
        match a.audio_profile.as_deref() {
            Some("truehd_atmos") => badges.push("TrueHD Atmos".to_owned()),
            Some("truehd") => badges.push("TrueHD".to_owned()),
            Some("dts_x") => badges.push("DTS:X".to_owned()),
            Some("dts_hd_ma") => badges.push("DTS-HD MA".to_owned()),
            Some("dts_hd_hra") => badges.push("DTS-HD HRA".to_owned()),
            Some("eac3_joc") => badges.push("DD+ Atmos".to_owned()),
            _ => {}
        }
    }
    badges
}

fn build_fallback_ladder(video: &StreamRow, audio: Option<&StreamRow>) -> Vec<FallbackStepDto> {
    let mut steps = Vec::new();
    if matches!(
        video.hdr_kind().as_deref(),
        Some("dv_p7" | "dv_p8_1" | "dv_p8_4")
    ) {
        steps.push(FallbackStepDto {
            step: "dv_hdr10_fallback".to_owned(),
            reason: "strip_rpu_use_hdr_base_layer".to_owned(),
        });
    }
    if audio.is_some() {
        steps.push(FallbackStepDto {
            step: "audio_transcode".to_owned(),
            reason: "preserve_video_copy_transcode_audio".to_owned(),
        });
    }
    steps.push(FallbackStepDto {
        step: "hw_transcode".to_owned(),
        reason: "h264_tonemap_aac".to_owned(),
    });
    steps.push(FallbackStepDto {
        step: "sw_transcode".to_owned(),
        reason: "libx264_tonemap_aac".to_owned(),
    });
    steps
}

fn normalized_set(list: Option<&[String]>) -> Vec<String> {
    list.unwrap_or(&[])
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn same_lang(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
        _ => false,
    }
}

#[cfg(test)]
#[path = "compat_matrix_tests.rs"]
mod tests;
