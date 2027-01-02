//! Extended video/audio technical metadata extracted by `ffprobe`, `mkv`, and `mp4`.
//!
//! Keeps `ffprobe.rs` well under the 800-LOC budget while centralizing HDR10,
//! HDR10+, Dolby Vision, bit depth, frame rate, and TrueHD/DTS audio profile
//! classification.

use serde_json::Value;

use crate::dovi::DoviInfo;
use crate::ffprobe::StreamKind;

/// Schema version stored in `watch_media_files.probe_version`.
/// Bumping this triggers automatic incremental re-probing on scan and lazy
/// re-probing on playback for pre-existing rows.
pub const PROBE_SCHEMA_VERSION: i32 = 3;

/// Extended per-stream technical metadata persisted in `watch_streams`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamTechMeta {
    pub color_primaries: Option<String>,
    pub color_transfer: Option<String>,
    pub color_space: Option<String>,
    pub color_range: Option<String>,
    pub pix_fmt: Option<String>,
    pub bit_depth: Option<i32>,
    pub dv_profile: Option<i32>,
    pub dv_level: Option<i32>,
    pub dv_bl_compat_id: Option<i32>,
    pub dv_rpu_present: Option<bool>,
    pub dv_el_present: Option<bool>,
    pub dv_bl_present: Option<bool>,
    pub hdr_max_cll: Option<i32>,
    pub hdr_max_fall: Option<i32>,
    pub frame_rate: Option<String>,
    pub channel_layout: Option<String>,
    pub sample_rate: Option<i32>,
    pub audio_bit_depth: Option<i32>,
    pub audio_profile: Option<String>,
    pub spatial_format: Option<String>,
    pub is_lossless: Option<bool>,
}

impl StreamTechMeta {
    /// Populate Dolby Vision fields from a parsed [`DoviInfo`].
    pub fn apply_dovi(&mut self, info: DoviInfo) {
        self.dv_profile = Some(i32::from(info.profile));
        self.dv_level = Some(i32::from(info.level));
        self.dv_bl_compat_id = Some(i32::from(info.bl_compat_id));
        self.dv_rpu_present = Some(info.rpu_present);
        self.dv_el_present = Some(info.el_present);
        self.dv_bl_present = Some(info.bl_present);
    }
}

/// Extract `(hdr_format, StreamTechMeta)` from one `ffprobe` stream JSON object.
#[must_use]
pub fn extract_ffprobe_tech_meta(
    raw: &Value,
    kind: StreamKind,
    codec: &str,
    profile: Option<&str>,
    channels: Option<i32>,
) -> (Option<String>, StreamTechMeta) {
    let mut tech = StreamTechMeta::default();
    let mut hdr_format: Option<String> = None;

    match kind {
        StreamKind::Video => {
            tech.color_primaries = clean_str(raw, "color_primaries");
            tech.color_transfer = clean_str(raw, "color_transfer");
            tech.color_space = clean_str(raw, "color_space");
            tech.color_range = clean_str(raw, "color_range");
            tech.pix_fmt = clean_str(raw, "pix_fmt");
            tech.bit_depth = int_i32(raw, "bits_per_raw_sample")
                .filter(|&b| b > 0)
                .or_else(|| tech.pix_fmt.as_deref().and_then(bit_depth_from_pix_fmt));
            tech.frame_rate = clean_str(raw, "avg_frame_rate")
                .filter(|r| !r.starts_with("0/"))
                .or_else(|| clean_str(raw, "r_frame_rate").filter(|r| !r.starts_with("0/")));

            let mut has_hdr10_plus = false;
            if let Some(items) = raw.get("side_data_list").and_then(Value::as_array) {
                for item in items {
                    let dtype = clean_str(item, "side_data_type")
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if dtype.contains("dovi") || dtype.contains("dolby vision") {
                        if let Some(p) = int_i32(item, "dv_profile") {
                            tech.dv_profile = Some(p);
                        }
                        if let Some(l) = int_i32(item, "dv_level") {
                            tech.dv_level = Some(l);
                        }
                        if let Some(c) = int_i32(item, "dv_bl_signal_compatibility_id") {
                            tech.dv_bl_compat_id = Some(c);
                        }
                        tech.dv_rpu_present =
                            bool_flag(item, "rpu_present_flag").or(tech.dv_rpu_present);
                        tech.dv_el_present =
                            bool_flag(item, "el_present_flag").or(tech.dv_el_present);
                        tech.dv_bl_present =
                            bool_flag(item, "bl_present_flag").or(tech.dv_bl_present);
                        hdr_format = Some("dolby_vision".to_owned());
                    } else if dtype.contains("2094-40") || dtype.contains("hdr10+") {
                        has_hdr10_plus = true;
                    } else if dtype.contains("content light level") {
                        tech.hdr_max_cll = int_i32(item, "max_content").filter(|&v| v > 0);
                        tech.hdr_max_fall = int_i32(item, "max_average").filter(|&v| v > 0);
                    }
                }
            }

            if hdr_format.is_none() {
                let trc = tech
                    .color_transfer
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                hdr_format = match trc.as_str() {
                    "smpte2084" if has_hdr10_plus => Some("hdr10_plus".to_owned()),
                    "smpte2084" => Some("hdr10".to_owned()),
                    "arib-std-b67" => Some("hlg".to_owned()),
                    _ => None,
                };
            }
        }
        StreamKind::Audio => {
            tech.channel_layout = clean_str(raw, "channel_layout")
                .or_else(|| channels.and_then(default_channel_layout).map(str::to_owned));
            tech.sample_rate = int_i32(raw, "sample_rate").filter(|&r| r > 0);
            tech.audio_bit_depth = int_i32(raw, "bits_per_raw_sample")
                .or_else(|| int_i32(raw, "bits_per_sample"))
                .filter(|&b| b > 0);
            let (audio_profile, spatial, lossless) = classify_audio(codec, profile);
            tech.audio_profile = audio_profile.map(str::to_owned);
            tech.spatial_format = spatial.map(str::to_owned);
            tech.is_lossless = Some(lossless);
        }
        StreamKind::Subtitle | StreamKind::Attachment | StreamKind::Other => {}
    }

    (hdr_format, tech)
}

/// Classify `(audio_profile, spatial_format, is_lossless)` from codec + profile.
#[must_use]
pub fn classify_audio(
    codec: &str,
    profile: Option<&str>,
) -> (Option<&'static str>, Option<&'static str>, bool) {
    let c = codec.trim().to_ascii_lowercase();
    let p = profile.unwrap_or_default().trim().to_ascii_lowercase();
    match c.as_str() {
        "truehd" => {
            if p.contains("atmos") {
                (Some("truehd_atmos"), Some("atmos"), true)
            } else {
                (Some("truehd"), None, true)
            }
        }
        "eac3" | "ec-3" => {
            if p.contains("atmos") || p.contains("joc") {
                (Some("eac3_joc"), Some("atmos"), false)
            } else {
                (Some("eac3"), None, false)
            }
        }
        "ac3" | "ac-3" => (Some("ac3"), None, false),
        "dts" | "dca" => {
            if p.contains("dts:x") || p.contains("dts-x") || p.contains("uhd") {
                (Some("dts_x"), Some("dts_x"), true)
            } else if p.contains("ma") {
                (Some("dts_hd_ma"), None, true)
            } else if p.contains("hra") {
                (Some("dts_hd_hra"), None, false)
            } else if p.contains("express") {
                (Some("dts_express"), None, false)
            } else {
                (Some("dts_core"), None, false)
            }
        }
        "flac" => (Some("flac"), None, true),
        "alac" => (Some("alac"), None, true),
        "wavpack" | "wv" => (Some("wavpack"), None, true),
        "ape" | "monkeysaudio" => (Some("ape"), None, true),
        "dsd" | "dsf" | "dff" | "dsd_lsbf" | "dsd_msbf" => (Some("dsd"), None, true),
        "pcm" => (Some("pcm"), None, true),
        other if other.starts_with("pcm_") => (Some("pcm"), None, true),
        "aiff" => (Some("aiff"), None, true),
        "wmalossless" => (Some("wmalossless"), None, true),
        "wmapro" | "wmav2" | "wmav1" | "wma" => (Some("wma"), None, false),
        "opus" => (Some("opus"), None, false),
        "vorbis" => (Some("vorbis"), None, false),
        "mp3" | "mpeg" => (Some("mp3"), None, false),
        "aac" => (Some("aac"), None, false),
        _ => (None, None, false),
    }
}

/// Derive bit depth from an FFmpeg `pix_fmt` string (e.g. `yuv420p10le` → `10`).
#[must_use]
pub fn bit_depth_from_pix_fmt(pix_fmt: &str) -> Option<i32> {
    let lower = pix_fmt.to_ascii_lowercase();
    if lower.contains("12le") || lower.contains("12be") || lower.contains("p12") {
        Some(12)
    } else if lower.contains("10le")
        || lower.contains("10be")
        || lower.contains("p010")
        || lower.contains("p10")
    {
        Some(10)
    } else if lower.contains("yuv420p")
        || lower.contains("nv12")
        || lower.contains("yuv444p")
        || lower.contains("yuv422p")
    {
        Some(8)
    } else {
        None
    }
}

/// Default human-readable channel layout when a container omits `channel_layout`.
#[must_use]
pub fn default_channel_layout(channels: i32) -> Option<&'static str> {
    match channels {
        1 => Some("mono"),
        2 => Some("stereo"),
        6 => Some("5.1"),
        8 => Some("7.1"),
        _ => None,
    }
}

/// Map ISO/IEC 23091-4 / Matroska `Primaries` integer to FFmpeg string.
#[must_use]
pub fn mkv_primaries_name(code: u64) -> Option<&'static str> {
    match code {
        1 => Some("bt709"),
        9 => Some("bt2020"),
        12 => Some("smpte432"),
        _ => None,
    }
}

/// Map ISO/IEC 23091-4 / Matroska `TransferCharacteristics` integer to FFmpeg string.
#[must_use]
pub fn mkv_transfer_name(code: u64) -> Option<&'static str> {
    match code {
        1 => Some("bt709"),
        16 => Some("smpte2084"),
        18 => Some("arib-std-b67"),
        _ => None,
    }
}

/// Map ISO/IEC 23091-4 / Matroska `MatrixCoefficients` integer to FFmpeg string.
#[must_use]
pub fn mkv_matrix_name(code: u64) -> Option<&'static str> {
    match code {
        1 => Some("bt709"),
        9 => Some("bt2020nc"),
        10 => Some("bt2020c"),
        _ => None,
    }
}

fn clean_str(value: &Value, key: &str) -> Option<String> {
    let text = match value.get(key)? {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    if text.is_empty() || text.eq_ignore_ascii_case("unknown") {
        None
    } else {
        Some(text)
    }
}

fn int_i32(value: &Value, key: &str) -> Option<i32> {
    match value.get(key)? {
        Value::Number(n) => n.as_i64().and_then(|v| i32::try_from(v).ok()),
        Value::String(s) => s.trim().parse::<i32>().ok(),
        _ => None,
    }
}

fn bool_flag(value: &Value, key: &str) -> Option<bool> {
    match value.get(key)? {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => Some(n.as_i64().unwrap_or(0) != 0),
        Value::String(s) => Some(matches!(s.trim(), "1" | "true" | "TRUE")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classifies_truehd_atmos_dts_x_and_eac3_joc() {
        assert_eq!(
            classify_audio("truehd", Some("Dolby TrueHD + Dolby Atmos")),
            (Some("truehd_atmos"), Some("atmos"), true)
        );
        assert_eq!(
            classify_audio("dts", Some("DTS-HD MA + DTS:X")),
            (Some("dts_x"), Some("dts_x"), true)
        );
        assert_eq!(
            classify_audio("dts", Some("DTS-HD MA")),
            (Some("dts_hd_ma"), None, true)
        );
        assert_eq!(
            classify_audio("eac3", Some("Dolby Digital Plus + Dolby Atmos")),
            (Some("eac3_joc"), Some("atmos"), false)
        );
        assert_eq!(classify_audio("mp3", None), (Some("mp3"), None, false));
        assert_eq!(
            classify_audio("vorbis", None),
            (Some("vorbis"), None, false)
        );
        assert_eq!(
            classify_audio("wavpack", None),
            (Some("wavpack"), None, true)
        );
        assert_eq!(classify_audio("ape", None), (Some("ape"), None, true));
        assert_eq!(classify_audio("dsd_lsbf", None), (Some("dsd"), None, true));
    }

    #[test]
    fn extracts_dv_profile_8_1_and_clli_from_ffprobe_json() {
        let raw = json!({
            "color_primaries": "bt2020",
            "color_transfer": "smpte2084",
            "color_space": "bt2020nc",
            "pix_fmt": "yuv420p10le",
            "avg_frame_rate": "24000/1001",
            "side_data_list": [
                {
                    "side_data_type": "DOVI configuration record",
                    "dv_profile": 8,
                    "dv_level": 6,
                    "rpu_present_flag": 1,
                    "el_present_flag": 0,
                    "bl_present_flag": 1,
                    "dv_bl_signal_compatibility_id": 1
                },
                {
                    "side_data_type": "Content light level metadata",
                    "max_content": 1000,
                    "max_average": 400
                }
            ]
        });
        let (hdr, tech) =
            extract_ffprobe_tech_meta(&raw, StreamKind::Video, "hevc", Some("Main 10"), None);
        assert_eq!(hdr.as_deref(), Some("dolby_vision"));
        assert_eq!(tech.bit_depth, Some(10));
        assert_eq!(tech.dv_profile, Some(8));
        assert_eq!(tech.dv_bl_compat_id, Some(1));
        assert_eq!(tech.hdr_max_cll, Some(1000));
        assert_eq!(tech.frame_rate.as_deref(), Some("24000/1001"));
    }
}
