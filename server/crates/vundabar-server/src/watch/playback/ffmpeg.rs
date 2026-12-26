//! Shared FFmpeg binary resolution, hardware/software encoder argument builders,
//! and fMP4 HLS command assembly for Watch playback and offline downloads.
//!
//! Centralizes the FFmpeg flags so `sessions.rs`, `download.rs`, `codec.rs`,
//! and `subtitles.rs` stay on a single source of truth without flag drift.

use super::codec::{self, HwKind};
use super::sessions::{AudioMode, SessionPlan, VideoMode};

/// Default Linux VAAPI render node used for hardware encoding.
pub const VAAPI_DEVICE: &str = "/dev/dri/renderD128";

/// Target fMP4 HLS segment duration in seconds.
///
/// 4 seconds keeps startup latency low while halving segment-boundary cuts
/// compared to 2-second segments (fewer MSE `buffered` seam opportunities).
pub const HLS_SEGMENT_SECONDS: u32 = 4;

/// Resolve the `ffmpeg` executable path, honoring `VUNDABAR_FFMPEG`.
#[must_use]
pub fn ffmpeg_bin() -> String {
    std::env::var("VUNDABAR_FFMPEG")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "ffmpeg".to_owned())
}

/// Append `-vaapi_device <node>` before `-i` when VAAPI is selected.
pub fn push_vaapi_device(args: &mut Vec<String>, hw: Option<HwKind>) {
    if matches!(hw, Some(HwKind::Vaapi)) {
        args.extend(["-vaapi_device", VAAPI_DEVICE].map(str::to_owned));
    }
}

/// Append H.264 hardware or software video encoding arguments.
///
/// When `for_hls` is true, aligns closed-GOP IDR keyframes to
/// [`HLS_SEGMENT_SECONDS`] without conflicting `-g` / `-force_key_frames`
/// combinations across encoders:
/// - `libx264`: `open_gop=0`, `-sc_threshold 0`, and time-based
///   `-force_key_frames expr:gte(t,n_forced*<HLS_SEGMENT_SECONDS>)` so 23.976,
///   24, 25, 29.97, 30, 50 and 60 fps sources all split cleanly on exact
///   segment boundaries without stub fragments.
/// - `h264_nvenc` / `h264_qsv` / `h264_vaapi`: fixed IDR cadence (`-g 96` /
///   `-keyint_min 96`, `-forced-idr 1` on NVENC, `-idr_interval 0` on VAAPI)
///   without expression `-force_key_frames` (which produces non-IDR I-frames
///   on NVENC/QSV).
pub fn push_video_encode_args(
    args: &mut Vec<String>,
    hw: Option<HwKind>,
    scale_height: Option<i32>,
    for_hls: bool,
) {
    let scale = scale_height.map(|height| format!("scale=-2:{height}"));
    match hw {
        None => {
            if let Some(scale) = scale {
                args.extend(["-vf".to_owned(), scale]);
            }
            args.extend(
                [
                    "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p",
                ]
                .map(str::to_owned),
            );
            if for_hls {
                args.extend([
                    "-sc_threshold".to_owned(),
                    "0".to_owned(),
                    "-x264-params".to_owned(),
                    "open_gop=0".to_owned(),
                    "-force_key_frames".to_owned(),
                    format!("expr:gte(t,n_forced*{HLS_SEGMENT_SECONDS})"),
                ]);
            }
        }
        Some(HwKind::Vaapi) => {
            let filter = match scale {
                Some(scale) => format!("{scale},format=nv12,hwupload"),
                None => "format=nv12,hwupload".to_owned(),
            };
            args.extend([
                "-vf".to_owned(),
                filter,
                "-c:v".to_owned(),
                "h264_vaapi".to_owned(),
                "-qp".to_owned(),
                "23".to_owned(),
            ]);
            if for_hls {
                args.extend(
                    ["-g", "96", "-keyint_min", "96", "-idr_interval", "0"].map(str::to_owned),
                );
            }
        }
        Some(HwKind::Qsv) => {
            if let Some(scale) = scale {
                args.extend(["-vf".to_owned(), scale]);
            }
            args.extend(
                [
                    "-c:v",
                    "h264_qsv",
                    "-pix_fmt",
                    "nv12",
                    "-preset",
                    "veryfast",
                    "-global_quality",
                    "23",
                ]
                .map(str::to_owned),
            );
            if for_hls {
                args.extend(["-g", "96", "-keyint_min", "96"].map(str::to_owned));
            }
        }
        Some(HwKind::Nvenc) => {
            if let Some(scale) = scale {
                args.extend(["-vf".to_owned(), scale]);
            }
            args.extend(
                [
                    "-c:v",
                    "h264_nvenc",
                    "-pix_fmt",
                    "yuv420p",
                    "-preset",
                    "p4",
                    "-cq",
                    "23",
                    "-b:v",
                    "0",
                ]
                .map(str::to_owned),
            );
            if for_hls {
                args.extend(
                    [
                        "-g",
                        "96",
                        "-keyint_min",
                        "96",
                        "-forced-idr",
                        "1",
                        "-no-scenecut",
                        "1",
                    ]
                    .map(str::to_owned),
                );
            }
        }
    }
}

/// Append stereo AAC 192 kbps audio encoding arguments (no `aresample=async=1`,
/// which drops/inserts samples on MKV 1 ms timestamp jitter and creates fMP4
/// segment boundary gaps).
pub fn push_aac_audio_args(args: &mut Vec<String>) {
    args.extend(["-c:a", "aac", "-b:a", "192k", "-ac", "2"].map(str::to_owned));
}

/// Build the complete FFmpeg argument vector for an fMP4 HLS transcode/remux
/// session.
#[must_use]
pub fn build_hls_ffmpeg_args(plan: &SessionPlan, dir: &str) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    args.extend(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"].map(str::to_owned));
    let hw = match plan.video {
        VideoMode::Hw(kind) => Some(kind),
        VideoMode::Copy | VideoMode::Sw => None,
    };
    push_vaapi_device(&mut args, hw);
    args.extend(["-fflags", "+genpts"].map(str::to_owned));

    // Pace stream-copy remuxing at 10x realtime so large Blu-ray MKVs do not
    // saturate tmpfs/disk I/O and starve segment reads.
    if plan.video == VideoMode::Copy {
        args.extend(["-readrate", "10"].map(str::to_owned));
    }

    if plan.start_ms > 0 {
        // When copying video while transcoding audio to AAC, FFmpeg's default
        // accurate seek discards audio up to `start_ms` while video starts at
        // the earlier keyframe, producing 2–10 s of video-only segments whose
        // MSE A/V buffered intersection starts several seconds late.
        // `-noaccurate_seek` aligns both streams to the same keyframe.
        if plan.video == VideoMode::Copy && plan.audio == AudioMode::Aac {
            args.push("-noaccurate_seek".to_owned());
        }
        args.extend([
            "-ss".to_owned(),
            format!("{}.{:03}", plan.start_ms / 1000, plan.start_ms % 1000),
        ]);
    }
    args.push("-i".to_owned());
    args.push(plan.source_path.to_string_lossy().into_owned());
    args.extend(["-map", "0:V:0"].map(str::to_owned));
    if let Some(ordinal) = plan.audio_ordinal {
        args.push("-map".to_owned());
        args.push(format!("0:a:{ordinal}"));
    }
    args.extend(["-sn", "-dn", "-map_chapters", "-1"].map(str::to_owned));

    match plan.video {
        VideoMode::Copy => {
            args.extend(["-c:v", "copy"].map(str::to_owned));
            if codec::normalize_video_codec(&plan.source_video_codec) == Some("hevc") {
                args.extend(["-tag:v", "hvc1"].map(str::to_owned));
            }
        }
        VideoMode::Sw | VideoMode::Hw(_) => {
            push_video_encode_args(&mut args, hw, plan.scale_height, true);
            args.extend(["-fps_mode", "passthrough"].map(str::to_owned));
        }
    }

    match plan.audio_ordinal {
        Some(_) => match plan.audio {
            AudioMode::Copy => {
                args.extend(["-c:a", "copy"].map(str::to_owned));
                if plan
                    .source_audio_codec
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case("opus"))
                {
                    args.extend(["-strict", "-2"].map(str::to_owned));
                }
            }
            AudioMode::Aac => push_aac_audio_args(&mut args),
        },
        None => args.push("-an".to_owned()),
    }

    let segment_pattern = format!("{dir}/seg_%05d.m4s");
    let playlist = format!("{dir}/stream.m3u8");
    args.extend([
        "-avoid_negative_ts".to_owned(),
        "make_zero".to_owned(),
        "-max_muxing_queue_size".to_owned(),
        "2048".to_owned(),
        "-max_delay".to_owned(),
        "5000000".to_owned(),
        "-f".to_owned(),
        "hls".to_owned(),
        "-hls_time".to_owned(),
        HLS_SEGMENT_SECONDS.to_string(),
        "-hls_playlist_type".to_owned(),
        "event".to_owned(),
        "-hls_list_size".to_owned(),
        "0".to_owned(),
        "-hls_segment_type".to_owned(),
        "fmp4".to_owned(),
        // Prevent FFmpeg from rewriting Open-GOP/B-frame boundary PTS via
        // `sidx` boxes and preserve real per-track `tfdt` offsets across
        // fragments (matches Jellyfin's fMP4 HLS muxer flags).
        "-hls_segment_options".to_owned(),
        "movflags=+frag_discont+skip_sidx".to_owned(),
        "-hls_flags".to_owned(),
        "independent_segments+temp_file".to_owned(),
        "-hls_fmp4_init_filename".to_owned(),
        "init.mp4".to_owned(),
        "-hls_segment_filename".to_owned(),
        segment_pattern,
        playlist,
    ]);
    args
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn sample_plan(video: VideoMode, audio: AudioMode, start_ms: i64) -> SessionPlan {
        SessionPlan {
            source_path: PathBuf::from("/media/show.mkv"),
            audio_ordinal: Some(0),
            start_ms,
            video,
            audio,
            source_video_codec: "h264".to_owned(),
            source_audio_codec: Some("flac".to_owned()),
            scale_height: None,
            width: Some(1920),
            height: Some(1080),
            bandwidth_bps: 8_000_000,
            codecs: Some("avc1.640028,mp4a.40.2".to_owned()),
        }
    }

    #[test]
    fn hls_fmp4_includes_frag_discont_skip_sidx_and_no_async_resample() {
        let plan = sample_plan(VideoMode::Copy, AudioMode::Aac, 65_000);
        let args = build_hls_ffmpeg_args(&plan, "/tmp/session");
        assert!(
            args.windows(2)
                .any(|w| w == ["-hls_segment_options", "movflags=+frag_discont+skip_sidx"])
        );
        assert!(args.windows(2).any(|w| w == ["-readrate", "10"]));
        assert!(args.contains(&"-noaccurate_seek".to_owned()));
        assert!(!args.iter().any(|arg| arg.contains("aresample=async=1")));
        assert!(
            args.windows(2)
                .any(|w| w == ["-max_muxing_queue_size", "2048"])
        );
    }

    #[test]
    fn sw_and_nvenc_transcodes_emit_closed_idr_without_conflicting_gop() {
        let sw = build_hls_ffmpeg_args(&sample_plan(VideoMode::Sw, AudioMode::Aac, 0), "/tmp/s");
        assert!(sw.windows(2).any(|w| w == ["-x264-params", "open_gop=0"]));
        assert!(
            sw.windows(2)
                .any(|w| w == ["-force_key_frames", "expr:gte(t,n_forced*4)"])
        );
        assert!(!sw.contains(&"-g".to_owned()));
        assert!(sw.windows(2).any(|w| w == ["-fps_mode", "passthrough"]));

        let nvenc = build_hls_ffmpeg_args(
            &sample_plan(VideoMode::Hw(HwKind::Nvenc), AudioMode::Aac, 0),
            "/tmp/n",
        );
        assert!(nvenc.windows(2).any(|w| w == ["-forced-idr", "1"]));
        assert!(nvenc.windows(2).any(|w| w == ["-b:v", "0"]));
        assert!(!nvenc.contains(&"-force_key_frames".to_owned()));
    }

    #[test]
    fn hevc_aliases_tag_hvc1_and_opus_copy_sets_strict_experimental() {
        let mut plan = sample_plan(VideoMode::Copy, AudioMode::Copy, 0);
        plan.source_video_codec = "hev1".to_owned();
        plan.source_audio_codec = Some("opus".to_owned());
        let args = build_hls_ffmpeg_args(&plan, "/tmp/h");
        assert!(args.windows(2).any(|w| w == ["-tag:v", "hvc1"]));
        assert!(args.windows(2).any(|w| w == ["-strict", "-2"]));
    }
}
