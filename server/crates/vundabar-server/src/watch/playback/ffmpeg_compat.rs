//! FFmpeg argument builders for the TrueHD/DTS + HDR10/Dolby Vision
//! Compatibility Pack (audio multi-channel transcode, DV Profile 7→HDR10
//! zero-reencode strip, and HDR/DV→SDR tone-mapping filters).

use super::compat_matrix::{AudioTarget, AudioTranscodeCodec, TonemapBackend};

/// Append audio encoding arguments for [`AudioTarget`].
///
/// Guarantees:
/// * Never emits `aresample=async=1` (preserves fMP4 segment alignment).
/// * Resamples to 48 kHz for EAC3/AC3/Opus (prevents 96/192 kHz TrueHD failure).
/// * Caps EAC3/AC3 at 6 channels (5.1) with `aformat=channel_layouts=5.1`.
/// * Applies ITU-R stereo downmix weights when collapsing 5.1/7.1 to 2.0, plus
///   optional night-mode DRC (`acompressor`).
/// * Adds `-mapping_family 1` + `-strict -2` for multichannel Opus in fMP4.
pub fn push_audio_target_args(args: &mut Vec<String>, target: AudioTarget) {
    let mut filters: Vec<String> = Vec::new();
    if target.channels == 2 && target.source_channels >= 6 {
        if target.source_channels >= 8 {
            filters.push(
                "pan=stereo|FL=0.5*FC+0.707*FL+0.707*BL+0.5*SL+0.5*LFE|FR=0.5*FC+0.707*FR+0.707*BR+0.5*SR+0.5*LFE".to_owned(),
            );
        } else {
            filters.push(
                "pan=stereo|FL=0.5*FC+0.707*FL+0.707*BL+0.5*LFE|FR=0.5*FC+0.707*FR+0.707*BR+0.5*LFE"
                    .to_owned(),
            );
        }
    } else if target.channels == 6 {
        filters.push("aformat=channel_layouts=5.1".to_owned());
    }
    if target.night_mode {
        filters
            .push("acompressor=threshold=-21dB:ratio=4:attack=5:release=100:makeup=2".to_owned());
    }
    if !filters.is_empty() {
        args.push("-af".to_owned());
        args.push(filters.join(","));
    }

    args.extend([
        "-c:a".to_owned(),
        target.codec.ffmpeg_encoder().to_owned(),
        "-b:a".to_owned(),
        format!("{}k", target.bitrate_kbps),
        "-ac".to_owned(),
        target.channels.to_string(),
        "-ar".to_owned(),
        target.sample_rate.to_string(),
    ]);

    if target.codec == AudioTranscodeCodec::Opus {
        if target.channels > 2 {
            args.extend(["-mapping_family".to_owned(), "1".to_owned()]);
        }
        args.extend(["-strict".to_owned(), "-2".to_owned()]);
    }
}

/// Append bitstream filter to strip Dolby Vision RPU/EL NALs (62–63) so a
/// Profile 7 HEVC stream plays cleanly as HDR10 without video re-encoding.
pub fn push_dovi_strip_args(args: &mut Vec<String>) {
    args.extend([
        "-bsf:v".to_owned(),
        "filter_units=remove_types=62-63".to_owned(),
    ]);
}

/// Build an HDR/DV→SDR tone-mapping filter fragment for `-vf` or `-filter_complex`.
///
/// Always outputs BT.709 SDR; when combined with PGS/VobSub subtitle burn-in,
/// callers must apply this fragment to `[0:V:0]` **before** `overlay`.
#[must_use]
pub fn tonemap_filter_fragment(
    backend: TonemapBackend,
    scale_height: Option<i32>,
    for_vaapi_output: bool,
) -> String {
    let scale = scale_height
        .map(|h| format!(":w=-2:h={h}"))
        .unwrap_or_default();
    match backend {
        TonemapBackend::VulkanPlacebo => {
            let fmt = if for_vaapi_output { "nv12" } else { "yuv420p" };
            format!(
                "libplacebo=tonemapping=bt.2390:apply_dolbyvision=true:colorspace=bt709:color_primaries=bt709:color_trc=bt709:format={fmt}{scale}"
            )
        }
        TonemapBackend::Opencl => {
            let post = scale_height
                .map(|h| format!(",scale_vaapi=w=-2:h={h}:format=nv12"))
                .unwrap_or_default();
            format!(
                "hwmap=derive_device=opencl,tonemap_opencl=tonemap=bt2390:desat=0:format=nv12:p=bt709:t=bt709:m=bt709,hwmap=derive_device=vaapi:reverse=1{post}"
            )
        }
        TonemapBackend::Vaapi => {
            let post = scale_height
                .map(|h| format!(",scale_vaapi=w=-2:h={h}:format=nv12"))
                .unwrap_or_default();
            format!("tonemap_vaapi=format=nv12:p=bt709:t=bt709:m=bt709{post}")
        }
        TonemapBackend::Zscale => {
            let pre_scale = scale_height
                .map(|h| format!("zscale=w=-2:h={h},"))
                .unwrap_or_default();
            format!(
                "{pre_scale}zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p"
            )
        }
    }
}

/// Append explicit BT.709 SDR output color metadata flags after tone mapping.
pub fn push_sdr_color_metadata_args(args: &mut Vec<String>) {
    args.extend([
        "-color_primaries".to_owned(),
        "bt709".to_owned(),
        "-color_trc".to_owned(),
        "bt709".to_owned(),
        "-colorspace".to_owned(),
        "bt709".to_owned(),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eac3_caps_at_5_1_and_48khz() {
        let mut args = Vec::new();
        push_audio_target_args(
            &mut args,
            AudioTarget {
                codec: AudioTranscodeCodec::Eac3,
                channels: 6,
                bitrate_kbps: 640,
                sample_rate: 48_000,
                night_mode: false,
                source_channels: 8,
            },
        );
        assert!(args.windows(2).any(|w| w == ["-c:a", "eac3"]));
        assert!(args.windows(2).any(|w| w == ["-ac", "6"]));
        assert!(args.windows(2).any(|w| w == ["-ar", "48000"]));
        assert!(!args.iter().any(|a| a.contains("aresample=async=1")));
    }

    #[test]
    fn opus_multichannel_includes_mapping_family_and_strict() {
        let mut args = Vec::new();
        push_audio_target_args(
            &mut args,
            AudioTarget {
                codec: AudioTranscodeCodec::Opus,
                channels: 6,
                bitrate_kbps: 384,
                sample_rate: 48_000,
                night_mode: true,
                source_channels: 6,
            },
        );
        assert!(args.windows(2).any(|w| w == ["-mapping_family", "1"]));
        assert!(args.windows(2).any(|w| w == ["-strict", "-2"]));
        assert!(args.iter().any(|a| a.contains("acompressor=")));
    }
}
