//! Shared FFmpeg binary resolution, hardware/software encoder argument builders,
//! and full-timeline fMP4 HLS command assembly for Watch playback and offline
//! downloads.
//!
//! Centralizes the FFmpeg flags so `sessions.rs`, `vod_runner.rs`,
//! `download.rs`, `codec.rs` and `subtitles.rs` stay on a single source of
//! truth without flag drift.
//!
//! HLS timeline contract:
//! * Segments target [`HLS_SEGMENT_SECONDS`] (6 s) on the real movie timeline;
//!   the VOD playlist is pre-computed by [`hls_segment_plan`].
//! * A runner started at segment `N` seeks with `-ss N*6`, starts numbering at
//!   `-start_number N`, and keeps original timestamps (`-copyts
//!   -avoid_negative_ts disabled`; `-start_at_zero` for stream copy) so the
//!   segment's `tfdt` maps back onto the playlist's absolute time.
//! * `-hls_flags independent_segments+temp_file` makes completed segments
//!   appear atomically; FFmpeg's internal playlist is written to
//!   `{dir}/ffmpeg.m3u8` (never exposed to clients — the server serves the
//!   pre-computed VOD `stream.m3u8`).

use super::codec::{self, HwKind};
use super::sessions::{AudioMode, SessionPlan, VideoMode};

/// Default Linux VAAPI render node used for hardware encoding.
pub const VAAPI_DEVICE: &str = "/dev/dri/renderD128";

/// Target fMP4 HLS segment duration in seconds.
///
/// 6 s follows Jellyfin's battle-tested fMP4 VOD cadence: fewer segment
/// boundaries than 2–4 s while keeping the startup window and seek granularity
/// reasonable.
pub const HLS_SEGMENT_SECONDS: u32 = 6;

/// [`HLS_SEGMENT_SECONDS`] in milliseconds.
pub const HLS_SEGMENT_MS: i64 = 6_000;

/// Tiny end-of-container remainders below this threshold are folded into the
/// previous segment.
///
/// FFmpeg's fMP4 HLS muxer ends the final segment at the last decodable packet.
/// AAC priming routinely makes a container duration of e.g. `30.021 s` for
/// exactly `30.0 s` of video/audio; `ceil(duration / 6 s)` would declare a
/// `0.021 s` final segment that FFmpeg never writes (hls.js would request it
/// and fail at the end of playback). Folding tails up to 250 ms yields a
/// 30.0 s / 5-segment playlist that matches the produced files. Longer
/// remainders are real content and keep the exact `ceil` + remainder split.
pub const HLS_TINY_TAIL_FOLD_MS: i64 = 250;

/// Fallback hardware-encoder GOP in frames for a 6 s segment at 24 fps.
///
/// The database does not currently store a per-stream frame rate, so hardware
/// encoders (NVENC/QSV/VAAPI) use this default GOP; software `libx264` uses an
/// fps-independent `-force_key_frames` expression for exact 6 s IDRs.
pub const HLS_HW_GOP_FRAMES: u32 = 144;

/// Segment count and final-segment duration for a full-timeline VOD playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HlsSegmentPlan {
    /// Total number of `seg_NNNNN.m4s` entries (always at least 1).
    pub total_segments: u32,
    /// Duration of the final segment in milliseconds.
    pub last_duration_ms: i64,
}

/// Compute the VOD playlist's segment layout from the media duration.
///
/// See [`HLS_TINY_TAIL_FOLD_MS`] for the small-tail fold. `duration_ms <= 0`
/// is treated as a one-millisecond single-segment media (the planner normally
/// supplies a probed duration).
#[must_use]
pub fn hls_segment_plan(duration_ms: i64) -> HlsSegmentPlan {
    let duration = duration_ms.max(1);
    let remainder = duration % HLS_SEGMENT_MS;
    let fold_tail =
        duration > HLS_SEGMENT_MS && remainder > 0 && remainder <= HLS_TINY_TAIL_FOLD_MS;
    let effective = if fold_tail {
        duration - remainder
    } else {
        duration
    };
    let total_raw = ((effective + HLS_SEGMENT_MS - 1) / HLS_SEGMENT_MS).max(1);
    let total_segments = u32::try_from(total_raw).unwrap_or(u32::MAX);
    let last_duration_ms = (effective - (total_raw - 1) * HLS_SEGMENT_MS).max(1);
    HlsSegmentPlan {
        total_segments,
        last_duration_ms,
    }
}

/// Segment index containing `position_ms` (0-based, never negative).
#[must_use]
pub fn segment_for_position_ms(position_ms: i64) -> u32 {
    u32::try_from(position_ms.max(0) / HLS_SEGMENT_MS).unwrap_or(u32::MAX)
}

/// Clamped first segment for a session started at `start_ms`.
#[must_use]
pub fn initial_segment_for(start_ms: i64, total_segments: u32) -> u32 {
    segment_for_position_ms(start_ms).min(total_segments.saturating_sub(1))
}

/// Absolute start timestamp (ms) of segment `index` for `-ss` and logging.
#[must_use]
pub fn segment_start_ms(index: u32) -> i64 {
    i64::from(index).saturating_mul(HLS_SEGMENT_MS)
}

/// Environment override for the `ffmpeg` binary.
pub const FFMPEG_ENV: &str = "VUNDABAR_FFMPEG";

/// Resolve the `ffmpeg` executable path, honoring `VUNDABAR_FFMPEG`.
#[must_use]
pub fn ffmpeg_bin() -> String {
    std::env::var(FFMPEG_ENV)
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
/// [`HLS_SEGMENT_SECONDS`]:
/// - `libx264`: `open_gop=0`, `-sc_threshold 0`, and time-based
///   `-force_key_frames expr:gte(t,n_forced*6)` so 23.976, 24, 25, 29.97, 30,
///   50 and 60 fps sources all split cleanly on exact segment boundaries
///   without stub fragments.
/// - `h264_nvenc` / `h264_qsv` / `h264_vaapi`: fixed IDR cadence
///   ([`HLS_HW_GOP_FRAMES`], `-forced-idr 1` on NVENC, `-idr_interval 0` on
///   VAAPI) without expression `-force_key_frames` (which produces non-IDR
///   I-frames on NVENC/QSV).
///
/// `external_filter` means the caller already supplies the video filter chain
/// through `-filter_complex` (burn-in overlay); no `-vf` is emitted in that
/// case, so scale/format/upload steps live in the complex filter instead.
pub fn push_video_encode_args(
    args: &mut Vec<String>,
    hw: Option<HwKind>,
    scale_height: Option<i32>,
    for_hls: bool,
) {
    push_video_encode_args_with_filters(args, hw, scale_height, for_hls, false);
}

/// [`push_video_encode_args`] with explicit control over whether a
/// `-filter_complex` graph already owns the video filter chain.
pub fn push_video_encode_args_with_filters(
    args: &mut Vec<String>,
    hw: Option<HwKind>,
    scale_height: Option<i32>,
    for_hls: bool,
    external_filter: bool,
) {
    push_video_encode_args_for_segment(args, hw, scale_height, for_hls, external_filter, 0);
}

fn push_video_encode_args_for_segment(
    args: &mut Vec<String>,
    hw: Option<HwKind>,
    scale_height: Option<i32>,
    for_hls: bool,
    external_filter: bool,
    start_seconds: u64,
) {
    let scale = scale_height.map(|height| format!("scale=-2:{height}"));
    let push_scale_filter = |args: &mut Vec<String>| {
        if !external_filter && let Some(scale) = scale.as_ref() {
            args.extend(["-vf".to_owned(), scale.clone()]);
        }
    };
    match hw {
        None => {
            push_scale_filter(args);
            args.extend(
                [
                    "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p",
                ]
                .map(str::to_owned),
            );
            if for_hls {
                // With `-ss <start_seconds> -copyts`, `t` starts at `start_seconds`,
                // so anchoring `force_key_frames` avoids bursting `start_segment`
                // consecutive IDRs at the start of a seeked software transcode.
                let kf_expr = if start_seconds > 0 {
                    format!("expr:gte(t,{start_seconds}+n_forced*{HLS_SEGMENT_SECONDS})")
                } else {
                    format!("expr:gte(t,n_forced*{HLS_SEGMENT_SECONDS})")
                };
                args.extend([
                    "-sc_threshold".to_owned(),
                    "0".to_owned(),
                    "-x264-params".to_owned(),
                    "open_gop=0".to_owned(),
                    "-force_key_frames".to_owned(),
                    kf_expr,
                ]);
            }
        }
        Some(HwKind::Vaapi) => {
            if !external_filter {
                let filter = match scale.as_ref() {
                    Some(scale) => format!("{scale},format=nv12,hwupload"),
                    None => "format=nv12,hwupload".to_owned(),
                };
                args.extend(["-vf".to_owned(), filter]);
            }
            args.extend([
                "-c:v".to_owned(),
                "h264_vaapi".to_owned(),
                "-qp".to_owned(),
                "23".to_owned(),
            ]);
            if for_hls {
                let gop = HLS_HW_GOP_FRAMES.to_string();
                args.extend([
                    "-g".to_owned(),
                    gop.clone(),
                    "-keyint_min".to_owned(),
                    gop,
                    "-idr_interval".to_owned(),
                    "0".to_owned(),
                ]);
            }
        }
        Some(HwKind::Qsv) => {
            push_scale_filter(args);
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
                let gop = HLS_HW_GOP_FRAMES.to_string();
                args.extend(["-g".to_owned(), gop.clone(), "-keyint_min".to_owned(), gop]);
            }
        }
        Some(HwKind::Nvenc) => {
            push_scale_filter(args);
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
                let gop = HLS_HW_GOP_FRAMES.to_string();
                args.extend([
                    "-g".to_owned(),
                    gop.clone(),
                    "-keyint_min".to_owned(),
                    gop,
                    "-forced-idr".to_owned(),
                    "1".to_owned(),
                    "-no-scenecut".to_owned(),
                    "1".to_owned(),
                ]);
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

/// Build HLS FFmpeg args starting at the segment implied by `plan.start_ms`.
///
/// The on-demand runner restarts at arbitrary segments with
/// [`build_hls_ffmpeg_args_at`].
#[must_use]
pub fn build_hls_ffmpeg_args(plan: &SessionPlan, dir: &str) -> Vec<String> {
    let start_segment = segment_for_position_ms(plan.start_ms);
    build_hls_ffmpeg_args_at(plan, dir, start_segment)
}

/// Build HLS FFmpeg args for one runner run starting at `start_segment`.
///
/// `-ss start_segment*6` seeks to the segment's movie-time boundary,
/// `-start_number start_segment` names the first output `seg_{N}.m4s`, and
/// `-copyts` keeps segment timestamps on the real timeline (hls.js remaps the
/// playlist start onto the segment `tfdt`).
#[must_use]
pub fn build_hls_ffmpeg_args_at(plan: &SessionPlan, dir: &str, start_segment: u32) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    args.extend(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"].map(str::to_owned));
    let hw = match plan.video {
        VideoMode::Hw(kind) => Some(kind),
        VideoMode::Copy | VideoMode::Sw => None,
    };
    let burn_in = plan.burn_in_subtitle_ordinal;
    let tonemap_backend = match plan.video_compat {
        super::compat_matrix::VideoCompatAction::TonemapToSdr(b) => Some(
            super::compat_matrix::resolve_compatible_tonemap(b, hw, burn_in.is_some(), None),
        ),
        _ => None,
    };
    push_vaapi_device(&mut args, hw);
    if tonemap_backend == Some(super::compat_matrix::TonemapBackend::VulkanPlacebo) {
        args.extend([
            "-init_hw_device".to_owned(),
            "vulkan=vk:0".to_owned(),
            "-filter_hw_device".to_owned(),
            "vk".to_owned(),
        ]);
    }

    // `-noaccurate_seek` is an input option and must precede `-ss`/`-i`.
    // When copying video while transcoding audio, FFmpeg's default accurate
    // seek discards audio up to the seek point while video starts at the
    // earlier keyframe, producing video-only head segments.
    if start_segment > 0 && plan.video == VideoMode::Copy && plan.audio.is_transcode() {
        args.push("-noaccurate_seek".to_owned());
    }
    let start_ms = segment_start_ms(start_segment);
    if start_ms > 0 {
        args.extend([
            "-ss".to_owned(),
            format!("{}.{:03}", start_ms / 1000, start_ms % 1000),
        ]);
    }
    args.push("-i".to_owned());
    args.push(plan.source_path.to_string_lossy().into_owned());

    let custom_video_filter = burn_in.is_some() || tonemap_backend.is_some();
    if let Some(ordinal) = burn_in {
        // Tone mapping (if active) runs on `[0:V:0]` BEFORE subtitle overlay
        // so SDR white subtitle pixels are never dimmed by HDR tone mapping.
        let mut filter = if let Some(backend) = tonemap_backend {
            let tm = super::ffmpeg_compat::tonemap_filter_fragment(backend, None, false);
            format!("[0:V:0]{tm}[tm];[tm][0:s:{ordinal}]overlay=eof_action=pass")
        } else {
            format!("[0:V:0][0:s:{ordinal}]overlay=eof_action=pass")
        };
        if let Some(height) = plan.scale_height {
            filter.push_str(&format!(",scale=-2:{height}"));
        }
        if matches!(hw, Some(HwKind::Vaapi)) {
            filter.push_str(",format=nv12,hwupload");
        }
        filter.push_str("[v]");
        args.extend([
            "-filter_complex".to_owned(),
            filter,
            "-map".to_owned(),
            "[v]".to_owned(),
        ]);
    } else if let Some(backend) = tonemap_backend {
        let for_vaapi = matches!(hw, Some(HwKind::Vaapi));
        let mut vf =
            super::ffmpeg_compat::tonemap_filter_fragment(backend, plan.scale_height, for_vaapi);
        if for_vaapi
            && matches!(
                backend,
                super::compat_matrix::TonemapBackend::VulkanPlacebo
                    | super::compat_matrix::TonemapBackend::Zscale
            )
        {
            vf.push_str(",format=nv12,hwupload");
        }
        args.extend(["-map".to_owned(), "0:V:0".to_owned(), "-vf".to_owned(), vf]);
    } else {
        args.extend(["-map", "0:V:0"].map(str::to_owned));
    }
    if let Some(ordinal) = plan.audio_ordinal {
        args.push("-map".to_owned());
        args.push(format!("0:a:{ordinal}"));
    }
    args.extend(["-dn", "-map_chapters", "-1"].map(str::to_owned));
    if burn_in.is_none() {
        // Keep the subtitle stream available as an overlay input when burning
        // in; otherwise no subtitle output is wanted.
        args.push("-sn".to_owned());
    }

    match plan.video {
        VideoMode::Copy => {
            args.extend(["-c:v", "copy"].map(str::to_owned));
            if plan.video_compat == super::compat_matrix::VideoCompatAction::StripDoviToHdr10 {
                super::ffmpeg_compat::push_dovi_strip_args(&mut args);
            }
            if codec::normalize_video_codec(&plan.source_video_codec) == Some("hevc") {
                args.extend(["-tag:v", "hvc1"].map(str::to_owned));
            }
        }
        VideoMode::Sw | VideoMode::Hw(_) => {
            let start_seconds =
                u64::from(start_segment).saturating_mul(u64::from(HLS_SEGMENT_SECONDS));
            push_video_encode_args_for_segment(
                &mut args,
                hw,
                plan.scale_height,
                true,
                custom_video_filter,
                start_seconds,
            );
            if tonemap_backend.is_some() {
                super::ffmpeg_compat::push_sdr_color_metadata_args(&mut args);
            }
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
            AudioMode::Transcode(target) => {
                super::ffmpeg_compat::push_audio_target_args(&mut args, target);
            }
        },
        None => args.push("-an".to_owned()),
    }

    // Real-timeline timestamps: input `-ss` + `-copyts` leaves each segment on
    // the movie clock. `-start_at_zero` is kept for the copy path to match
    // Jellyfin's remux behaviour; hls.js maps the playlist start time onto the
    // fragment `tfdt` (including B-frame DTS offsets).
    args.extend(["-copyts", "-avoid_negative_ts", "disabled"].map(str::to_owned));
    if plan.video == VideoMode::Copy {
        args.push("-start_at_zero".to_owned());
    }

    let segment_pattern = format!("{dir}/seg_%05d.m4s");
    let internal_playlist = format!("{dir}/ffmpeg.m3u8");
    args.extend([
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
        "-start_number".to_owned(),
        start_segment.to_string(),
        "-hls_segment_filename".to_owned(),
        segment_pattern,
        internal_playlist,
    ]);
    args
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::watch::playback::compat_matrix::AudioTarget;

    fn sample_plan(video: VideoMode, audio: AudioMode, start_ms: i64) -> SessionPlan {
        SessionPlan {
            source_path: PathBuf::from("/media/show.mkv"),
            audio_ordinal: Some(0),
            start_ms,
            duration_ms: 36_000,
            video,
            audio,
            source_video_codec: "h264".to_owned(),
            source_audio_codec: Some("flac".to_owned()),
            scale_height: None,
            width: Some(1920),
            height: Some(1080),
            bandwidth_bps: 8_000_000,
            codecs: Some("avc1.640028,mp4a.40.2".to_owned()),
            burn_in_subtitle_ordinal: None,
            video_compat: crate::watch::playback::compat_matrix::VideoCompatAction::None,
            video_range: None,
        }
    }

    fn has_pair(args: &[String], first: &str, second: &str) -> bool {
        args.windows(2).any(|w| w == [first, second])
    }

    fn pair_value<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
        args.windows(2).find(|w| w[0] == key).map(|w| w[1].as_str())
    }

    #[test]
    fn segment_plan_folds_only_tiny_audio_priming_tails() {
        let p = hls_segment_plan(30_021);
        assert_eq!((p.total_segments, p.last_duration_ms), (5, 6_000));
        let p = hls_segment_plan(30_000);
        assert_eq!((p.total_segments, p.last_duration_ms), (5, 6_000));
        let p = hls_segment_plan(36_521);
        assert_eq!((p.total_segments, p.last_duration_ms), (7, 521));
        let p = hls_segment_plan(1_521);
        assert_eq!((p.total_segments, p.last_duration_ms), (1, 1_521));
        let p = hls_segment_plan(40_000);
        assert_eq!((p.total_segments, p.last_duration_ms), (7, 4_000));
        let p = hls_segment_plan(180_021);
        assert_eq!((p.total_segments, p.last_duration_ms), (30, 6_000));
        let p = hls_segment_plan(36_250);
        assert_eq!((p.total_segments, p.last_duration_ms), (6, 6_000));
        let p = hls_segment_plan(36_251);
        assert_eq!((p.total_segments, p.last_duration_ms), (7, 251));
        let p = hls_segment_plan(6_001);
        assert_eq!((p.total_segments, p.last_duration_ms), (1, 6_000));
        let p = hls_segment_plan(0);
        assert_eq!((p.total_segments, p.last_duration_ms), (1, 1));
    }

    #[test]
    fn segment_index_helpers_clamp_to_plan() {
        assert_eq!(segment_for_position_ms(-50), 0);
        assert_eq!(segment_for_position_ms(0), 0);
        assert_eq!(segment_for_position_ms(5_999), 0);
        assert_eq!(segment_for_position_ms(6_000), 1);
        assert_eq!(segment_for_position_ms(36_521), 6);
        assert_eq!(initial_segment_for(12_500, 7), 2);
        assert_eq!(initial_segment_for(999_999, 7), 6);
        assert_eq!(initial_segment_for(0, 1), 0);
        assert_eq!(initial_segment_for(0, 0), 0);
        assert_eq!(segment_start_ms(2), 12_000);
    }

    #[test]
    fn copy_args_use_segment_clock_start_number_copyts_and_internal_playlist() {
        let plan = sample_plan(
            VideoMode::Copy,
            AudioMode::Transcode(AudioTarget::default()),
            12_500,
        );
        let args = build_hls_ffmpeg_args(&plan, "/tmp/session");
        assert_eq!(pair_value(&args, "-ss"), Some("12.000"));
        assert_eq!(pair_value(&args, "-start_number"), Some("2"));
        assert_eq!(pair_value(&args, "-hls_time"), Some("6"));
        assert!(args.contains(&"-noaccurate_seek".to_owned()));
        assert!(args.contains(&"-copyts".to_owned()));
        assert!(has_pair(&args, "-avoid_negative_ts", "disabled"));
        assert!(args.contains(&"-start_at_zero".to_owned()));
        assert!(has_pair(
            &args,
            "-hls_segment_options",
            "movflags=+frag_discont+skip_sidx"
        ));
        assert!(has_pair(
            &args,
            "-hls_flags",
            "independent_segments+temp_file"
        ));
        assert!(has_pair(&args, "-hls_fmp4_init_filename", "init.mp4"));
        assert!(
            pair_value(&args, "-hls_segment_filename")
                .is_some_and(|v| v.ends_with("/seg_%05d.m4s"))
        );
        assert_eq!(
            args.last().map(String::as_str),
            Some("/tmp/session/ffmpeg.m3u8")
        );
        assert!(!args.iter().any(|arg| arg.contains("stream.m3u8")));
        assert!(!args.iter().any(|arg| arg == "-readrate"));
        assert!(!args.iter().any(|arg| arg.contains("aresample=async=1")));
    }

    #[test]
    fn build_args_derives_start_segment_from_plan_start_ms_and_omits_ss_at_zero() {
        let plan = sample_plan(
            VideoMode::Sw,
            AudioMode::Transcode(AudioTarget::default()),
            0,
        );
        let args = build_hls_ffmpeg_args(&plan, "/tmp/s");
        assert_eq!(pair_value(&args, "-start_number"), Some("0"));
        assert!(!args.contains(&"-ss".to_owned()));
        assert!(!args.contains(&"-noaccurate_seek".to_owned()));

        let plan = sample_plan(
            VideoMode::Sw,
            AudioMode::Transcode(AudioTarget::default()),
            13_000,
        );
        let args = build_hls_ffmpeg_args(&plan, "/tmp/s");
        assert_eq!(pair_value(&args, "-ss"), Some("12.000"));
        assert_eq!(pair_value(&args, "-start_number"), Some("2"));
    }

    #[test]
    fn sw_transcodes_emit_closed_idr_on_exact_six_second_boundaries() {
        let sw = build_hls_ffmpeg_args(
            &sample_plan(
                VideoMode::Sw,
                AudioMode::Transcode(AudioTarget::default()),
                0,
            ),
            "/tmp/s",
        );
        assert!(has_pair(&sw, "-x264-params", "open_gop=0"));
        assert!(has_pair(&sw, "-force_key_frames", "expr:gte(t,n_forced*6)"));
        assert!(!sw.contains(&"-g".to_owned()));
        assert!(has_pair(&sw, "-fps_mode", "passthrough"));

        let seeked = build_hls_ffmpeg_args_at(
            &sample_plan(
                VideoMode::Sw,
                AudioMode::Transcode(AudioTarget::default()),
                90_000,
            ),
            "/tmp/s",
            15,
        );
        assert!(has_pair(
            &seeked,
            "-force_key_frames",
            "expr:gte(t,90+n_forced*6)"
        ));
    }

    #[test]
    fn hardware_transcodes_use_six_second_gop_and_encoder_idr_flags() {
        let nvenc = build_hls_ffmpeg_args(
            &sample_plan(
                VideoMode::Hw(HwKind::Nvenc),
                AudioMode::Transcode(AudioTarget::default()),
                0,
            ),
            "/tmp/n",
        );
        assert!(has_pair(&nvenc, "-forced-idr", "1"));
        assert!(has_pair(&nvenc, "-b:v", "0"));
        assert_eq!(pair_value(&nvenc, "-g"), Some("144"));
        assert_eq!(pair_value(&nvenc, "-keyint_min"), Some("144"));
        assert!(!nvenc.contains(&"-force_key_frames".to_owned()));

        let qsv = build_hls_ffmpeg_args(
            &sample_plan(
                VideoMode::Hw(HwKind::Qsv),
                AudioMode::Transcode(AudioTarget::default()),
                0,
            ),
            "/tmp/q",
        );
        assert_eq!(pair_value(&qsv, "-g"), Some("144"));
        assert!(!qsv.contains(&"-forced-idr".to_owned()));

        let vaapi = build_hls_ffmpeg_args(
            &sample_plan(
                VideoMode::Hw(HwKind::Vaapi),
                AudioMode::Transcode(AudioTarget::default()),
                0,
            ),
            "/tmp/v",
        );
        assert_eq!(pair_value(&vaapi, "-g"), Some("144"));
        assert!(has_pair(&vaapi, "-vf", "format=nv12,hwupload"));
        assert!(has_pair(&vaapi, "-idr_interval", "0"));
    }

    #[test]
    fn hevc_aliases_tag_hvc1_and_opus_copy_sets_strict_experimental() {
        let mut plan = sample_plan(VideoMode::Copy, AudioMode::Copy, 0);
        plan.source_video_codec = "hev1".to_owned();
        plan.source_audio_codec = Some("opus".to_owned());
        let args = build_hls_ffmpeg_args(&plan, "/tmp/h");
        assert!(has_pair(&args, "-tag:v", "hvc1"));
        assert!(has_pair(&args, "-strict", "-2"));
    }

    #[test]
    fn burn_in_sw_overlays_image_subtitles_with_scale_and_no_vf_or_sn() {
        let mut plan = sample_plan(
            VideoMode::Sw,
            AudioMode::Transcode(AudioTarget::default()),
            0,
        );
        plan.scale_height = Some(720);
        plan.burn_in_subtitle_ordinal = Some(0);
        let args = build_hls_ffmpeg_args(&plan, "/tmp/b");
        assert_eq!(
            pair_value(&args, "-filter_complex"),
            Some("[0:V:0][0:s:0]overlay=eof_action=pass,scale=-2:720[v]")
        );
        assert!(has_pair(&args, "-map", "[v]"));
        assert!(has_pair(&args, "-map", "0:a:0"));
        assert!(!args.contains(&"-vf".to_owned()));
        assert!(!args.contains(&"-sn".to_owned()));
        assert!(args.contains(&"-dn".to_owned()));
        assert!(has_pair(&args, "-c:v", "libx264"));
    }

    #[test]
    fn burn_in_vaapi_uploads_overlay_to_hardware_frames() {
        let mut plan = sample_plan(
            VideoMode::Hw(HwKind::Vaapi),
            AudioMode::Transcode(AudioTarget::default()),
            12_000,
        );
        plan.burn_in_subtitle_ordinal = Some(1);
        let args = build_hls_ffmpeg_args(&plan, "/tmp/br");
        assert_eq!(
            pair_value(&args, "-filter_complex"),
            Some("[0:V:0][0:s:1]overlay=eof_action=pass,format=nv12,hwupload[v]")
        );
        assert!(has_pair(&args, "-map", "[v]"));
        assert!(has_pair(&args, "-c:v", "h264_vaapi"));
        assert!(!args.contains(&"-vf".to_owned()));
        assert!(args.contains(&"-vaapi_device".to_owned()));
        // Commas in `[0:V:0][0:s:1]` are just filter syntax; verify -sn is off
        // and audio mapping remains.
        assert!(has_pair(&args, "-map", "0:a:0"));
        assert_eq!(pair_value(&args, "-ss"), Some("12.000"));
    }

    #[test]
    fn hls_playlist_output_is_the_internal_ffmpeg_file_not_client_stream() {
        let args = build_hls_ffmpeg_args(
            &sample_plan(
                VideoMode::Sw,
                AudioMode::Transcode(AudioTarget::default()),
                0,
            ),
            "/tmp/x",
        );
        assert_eq!(args.last().map(String::as_str), Some("/tmp/x/ffmpeg.m3u8"));
        assert!(!args.iter().any(|arg| arg.ends_with("stream.m3u8")));
    }
}
