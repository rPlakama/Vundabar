//! Low-level FFmpeg helpers shared by subtitle and font attachment extraction:
//! bounded execution with no stdin, temporary-file cleanup, and pure argument
//! builders. Subtitle commands pass `-vn -an -dn` so FFmpeg never decodes or
//! buffers video/audio/data packets while demuxing a subtitle track out of a
//! multi-GB remux.

use std::path::Path as FsPath;
use std::process::Stdio;
use std::time::Duration;

use vundabar_types::ErrorCode;

use crate::error::{AppError, AppResult};

/// Upper bound on a subtitle file we are willing to read/convert.
pub(super) const MAX_SUBTITLE_BYTES: u64 = 8 * 1024 * 1024;
/// Bound on one ffmpeg extraction/conversion invocation. Demuxing a subtitle
/// track out of a multi-GB Blu-ray MKV can take far longer than the old 20 s
/// slot, so allow two minutes before surfacing a retryable 503.
pub(super) const FFMPEG_TIMEOUT: Duration = Duration::from_secs(120);

/// Captured result of a bounded FFmpeg run (stderr is always capped/truncated).
pub(super) struct FfmpegOutcome {
    pub(super) success: bool,
    pub(super) stderr: String,
}

/// Remove a temporary extraction artifact, ignoring an already-missing file.
pub(super) async fn remove_tmp(path: &FsPath) {
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => tracing::debug!(error = %err, "remove temporary extraction file"),
    }
}

/// Run ffmpeg with bounded time and no stdin; maps a missing binary to a typed
/// 503 and never leaks stderr to clients.
pub(super) async fn run_ffmpeg(args: &[String]) -> AppResult<FfmpegOutcome> {
    let mut command = tokio::process::Command::new(super::super::ffmpeg::ffmpeg_bin());
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = match command.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::new(
                ErrorCode::ServiceUnavailable,
                "ffmpeg is not available on this server",
            )
            .with_details(serde_json::json!({ "missing": "ffmpeg", "state": "unavailable" })));
        }
        Err(err) => {
            tracing::error!(error = %err, "spawn ffmpeg");
            return Err(AppError::internal("failed to run media extraction"));
        }
    };
    match tokio::time::timeout(FFMPEG_TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(output)) => Ok(FfmpegOutcome {
            success: output.status.success(),
            stderr: String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(400)
                .collect(),
        }),
        Ok(Err(err)) => {
            tracing::error!(error = %err, "wait for ffmpeg");
            Err(AppError::internal("failed to run media extraction"))
        }
        Err(_) => Err(AppError::new(
            ErrorCode::ServiceUnavailable,
            "media extraction timed out; retry shortly",
        )
        .with_details(serde_json::json!({ "retry_after_ms": 1000, "state": "timeout" }))),
    }
}

/// `(cache extension, ffmpeg muxer format, response MIME type)` for raw
/// subtitle extraction. ASS/SSA are handed to the `jassub` renderer untouched;
/// image codecs are exposed as raw `sup` bytes for completeness.
pub(super) fn raw_subtitle_spec(codec: &str) -> (&'static str, &'static str, &'static str) {
    match codec.trim().to_ascii_lowercase().as_str() {
        "ass" | "ssa" => ("ass", "ass", "text/x-ssa; charset=utf-8"),
        "subrip" | "srt" => ("srt", "srt", "application/x-subrip; charset=utf-8"),
        "webvtt" | "vtt" => ("vtt", "webvtt", "text/vtt; charset=utf-8"),
        "hdmv_pgs_subtitle" | "pgs" | "pgssub" | "hdmv_pgs" => {
            ("sup", "sup", "application/octet-stream")
        }
        _ => ("srt", "srt", "text/plain; charset=utf-8"),
    }
}

fn base_args() -> Vec<String> {
    ["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]
        .map(str::to_owned)
        .to_vec()
}

/// Build FFmpeg args converting an embedded (`-map 0:<stream>`) or external
/// subtitle input to WebVTT, with every non-subtitle stream disabled.
pub(super) fn vtt_extract_args(
    input: &str,
    embedded_stream: Option<i32>,
    output: &str,
) -> Vec<String> {
    let mut args = base_args();
    args.extend(["-i".to_owned(), input.to_owned()]);
    if let Some(stream_index) = embedded_stream {
        args.extend(["-map".to_owned(), format!("0:{stream_index}")]);
    }
    args.extend(["-vn", "-an", "-dn", "-c:s", "webvtt", "-f", "webvtt"].map(str::to_owned));
    args.push(output.to_owned());
    args
}

/// Build FFmpeg args extracting one embedded subtitle stream untouched
/// (`-c:s copy`) into its native raw format, with non-subtitle streams off.
pub(super) fn raw_extract_args(
    input: &str,
    stream_index: i32,
    format: &str,
    output: &str,
) -> Vec<String> {
    batch_raw_extract_args(input, &[(stream_index, format, output)])
}

/// Build one single-pass FFmpeg command extracting multiple embedded subtitle
/// streams (`(stream_index, muxer_format, output_path)`) untouched with
/// `-c:s copy` and `-flush_packets 1`, so multi-GB MKVs are scanned once.
pub(super) fn batch_raw_extract_args(input: &str, outputs: &[(i32, &str, &str)]) -> Vec<String> {
    let mut args = base_args();
    args.extend(["-i".to_owned(), input.to_owned()]);
    for &(stream_index, format, output) in outputs {
        args.extend([
            "-map".to_owned(),
            format!("0:{stream_index}"),
            "-vn".to_owned(),
            "-an".to_owned(),
            "-dn".to_owned(),
            "-c:s".to_owned(),
            "copy".to_owned(),
            "-flush_packets".to_owned(),
            "1".to_owned(),
            "-f".to_owned(),
            format.to_owned(),
            output.to_owned(),
        ]);
    }
    args
}

/// Build FFmpeg args dumping one MKV attachment to `output` with `-t 0` so
/// FFmpeg exits immediately after reading the container header without
/// decoding video or audio frames.
pub(super) fn attachment_extract_args(
    attachment_index: i32,
    output: &str,
    input: &str,
) -> Vec<String> {
    batch_attachment_extract_args(&[(attachment_index, output)], input)
}

/// Build one single-pass FFmpeg command dumping multiple MKV font attachments
/// (`(attachment_index, output_path)`) from the container header using `-t 0`
/// so zero video/audio packets are decoded.
pub(super) fn batch_attachment_extract_args(
    attachments: &[(i32, &str)],
    input: &str,
) -> Vec<String> {
    let mut args = base_args();
    for &(attachment_index, output) in attachments {
        args.push(format!("-dump_attachment:t:{attachment_index}"));
        args.push(output.to_owned());
    }
    args.extend([
        "-i".to_owned(),
        input.to_owned(),
        "-t".to_owned(),
        "0".to_owned(),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ]);
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_seq(args: &[String], needle: &[&str]) -> bool {
        args.windows(needle.len())
            .any(|window| window.iter().zip(needle).all(|(arg, want)| arg == want))
    }

    #[test]
    fn extraction_timeout_allows_slow_bluray_remuxes() {
        assert_eq!(FFMPEG_TIMEOUT, Duration::from_secs(120));
    }

    #[test]
    fn vtt_args_disable_non_subtitle_streams_and_map_embedded_track() {
        let args = vtt_extract_args("/library/film.mkv", Some(3), "/cache/out.vtt");
        assert!(has_seq(&args, &["-i", "/library/film.mkv"]), "{args:?}");
        assert!(has_seq(&args, &["-map", "0:3"]), "{args:?}");
        assert!(has_seq(&args, &["-vn", "-an", "-dn"]), "{args:?}");
        assert!(
            has_seq(&args, &["-c:s", "webvtt", "-f", "webvtt"]),
            "{args:?}"
        );
        assert_eq!(args.last().map(String::as_str), Some("/cache/out.vtt"));
    }

    #[test]
    fn vtt_args_for_external_subtitle_still_disable_other_streams() {
        let args = vtt_extract_args("/library/film.en.srt", None, "/cache/out.vtt");
        assert!(!args.iter().any(|arg| arg == "-map"), "{args:?}");
        assert!(has_seq(&args, &["-vn", "-an", "-dn"]), "{args:?}");
        assert!(
            has_seq(&args, &["-c:s", "webvtt", "-f", "webvtt"]),
            "{args:?}"
        );
    }

    #[test]
    fn raw_args_copy_requested_format_and_disable_non_subtitle_streams() {
        let args = raw_extract_args("/library/film.mkv", 4, "ass", "/cache/out.raw.ass");
        assert!(has_seq(&args, &["-i", "/library/film.mkv"]), "{args:?}");
        assert!(has_seq(&args, &["-map", "0:4"]), "{args:?}");
        assert!(has_seq(&args, &["-vn", "-an", "-dn"]), "{args:?}");
        assert!(
            has_seq(&args, &["-c:s", "copy", "-flush_packets", "1", "-f", "ass"]),
            "{args:?}"
        );
        assert_eq!(args.last().map(String::as_str), Some("/cache/out.raw.ass"));
    }

    #[test]
    fn batch_raw_args_map_every_subtitle_stream_in_one_pass() {
        let args = batch_raw_extract_args(
            "/library/episode.mkv",
            &[
                (2, "ass", "/cache/2.raw.ass"),
                (3, "srt", "/cache/3.raw.srt"),
            ],
        );
        assert_eq!(args.iter().filter(|a| a.as_str() == "-i").count(), 1);
        assert!(has_seq(&args, &["-map", "0:2"]), "{args:?}");
        assert!(has_seq(&args, &["-map", "0:3"]), "{args:?}");
        assert!(
            has_seq(&args, &["-f", "ass", "/cache/2.raw.ass"]),
            "{args:?}"
        );
        assert!(
            has_seq(&args, &["-f", "srt", "/cache/3.raw.srt"]),
            "{args:?}"
        );
    }

    #[test]
    fn attachment_args_dump_with_t_zero_to_skip_decoding() {
        let args = attachment_extract_args(0, "/cache/font.ttf", "/library/film.mkv");
        assert!(
            has_seq(&args, &["-dump_attachment:t:0", "/cache/font.ttf"]),
            "{args:?}"
        );
        assert!(has_seq(&args, &["-i", "/library/film.mkv"]), "{args:?}");
        assert!(has_seq(&args, &["-t", "0", "-f", "null", "-"]), "{args:?}");
        assert!(
            !args
                .iter()
                .any(|arg| matches!(arg.as_str(), "-vn" | "-an" | "-dn")),
            "attachment dump must not disable every stream: {args:?}"
        );
    }

    #[test]
    fn batch_attachment_args_dump_all_attachments_before_input() {
        let args = batch_attachment_extract_args(
            &[(0, "/cache/a.ttf"), (1, "/cache/b.otf")],
            "/library/episode.mkv",
        );
        assert!(
            has_seq(&args, &["-dump_attachment:t:0", "/cache/a.ttf"]),
            "{args:?}"
        );
        assert!(
            has_seq(&args, &["-dump_attachment:t:1", "/cache/b.otf"]),
            "{args:?}"
        );
        assert!(
            has_seq(
                &args,
                &["-i", "/library/episode.mkv", "-t", "0", "-f", "null", "-"]
            ),
            "{args:?}"
        );
    }

    #[test]
    fn raw_subtitle_spec_maps_codecs_to_format_and_mime() {
        assert_eq!(
            raw_subtitle_spec("ass"),
            ("ass", "ass", "text/x-ssa; charset=utf-8")
        );
        assert_eq!(
            raw_subtitle_spec("SSA"),
            ("ass", "ass", "text/x-ssa; charset=utf-8")
        );
        assert_eq!(
            raw_subtitle_spec("subrip"),
            ("srt", "srt", "application/x-subrip; charset=utf-8")
        );
        assert_eq!(
            raw_subtitle_spec("webvtt"),
            ("vtt", "webvtt", "text/vtt; charset=utf-8")
        );
        let pgs = raw_subtitle_spec("hdmv_pgs_subtitle");
        assert_eq!((pgs.0, pgs.2), ("sup", "application/octet-stream"));
    }
}
