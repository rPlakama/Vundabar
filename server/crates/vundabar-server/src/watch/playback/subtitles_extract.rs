//! Low-level FFmpeg helpers shared by subtitle and font attachment extraction:
//! bounded execution with no stdin, temporary-file cleanup, and pure argument
//! builders. Subtitle commands pass `-vn -an -dn` so FFmpeg never decodes or
//! buffers video/audio/data packets while demuxing a subtitle track out of a
//! multi-GB remux.

use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use bytes::Bytes;
use tokio::sync::Semaphore;
use vundabar_types::ErrorCode;

use crate::error::{AppError, AppResult};

use super::super::external::SubtitleTrack;
use super::super::media::MediaFileRow;
use super::temp_extract_path;

/// Upper bound on a subtitle file we are willing to read/convert.
pub(super) const MAX_SUBTITLE_BYTES: u64 = 8 * 1024 * 1024;
/// Bound on one ffmpeg extraction/conversion invocation. Demuxing a subtitle
/// track out of a multi-GB Blu-ray MKV can take far longer than the old 20 s
/// slot, so allow two minutes before surfacing a retryable 503.
pub(super) const FFMPEG_TIMEOUT: Duration = Duration::from_secs(120);
/// Caps concurrent subtitle/font FFmpeg subprocesses across all HTTP requests
/// and background pre-warm tasks to prevent tail-latency spikes and OOM.
pub(super) const MAX_CONCURRENT_SUBTITLE_FFMPEG: usize = 3;

static SUBTITLE_FFMPEG_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

fn ffmpeg_semaphore() -> Arc<Semaphore> {
    Arc::clone(
        SUBTITLE_FFMPEG_SEMAPHORE
            .get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_SUBTITLE_FFMPEG))),
    )
}

fn extraction_timeout_error() -> AppError {
    AppError::new(
        ErrorCode::ServiceUnavailable,
        "media extraction timed out; retry shortly",
    )
    .with_details(serde_json::json!({ "retry_after_ms": 1000, "state": "timeout" }))
}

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

/// Return `304 Not Modified` when `If-None-Match` matches `etag`.
pub(crate) fn not_modified_if_match(
    request_headers: &HeaderMap,
    etag: Option<&HeaderValue>,
    content_type: &'static str,
    cache_control: &'static str,
) -> Option<Response> {
    let tag = etag?;
    let tag_str = tag.to_str().ok()?;
    if !crate::http::response::etag_matches(request_headers, tag_str) {
        return None;
    }
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::NOT_MODIFIED;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::ETAG, tag.clone());
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Some(response)
}

/// Read a regular file into memory strictly capped at `max_bytes`.
pub(super) async fn read_bounded_bytes(path: &FsPath, max_bytes: u64) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt as _;
    let err_limit = || std::io::Error::new(std::io::ErrorKind::InvalidData, "file exceeds limit");
    let file = tokio::fs::File::open(path).await?;
    let meta = file.metadata().await?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    if meta.len() > max_bytes {
        return Err(err_limit());
    }
    let mut buf = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .await?;
    if u64::try_from(buf.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(err_limit());
    }
    Ok(buf)
}

pub(super) async fn read_bounded_string(path: &FsPath, max_bytes: u64) -> std::io::Result<String> {
    String::from_utf8(read_bounded_bytes(path, max_bytes).await?)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))
}

/// Open a regular non-empty file for streaming via `ReaderStream`, returning
/// `(file, len, mtime_ms)` from a single `fstat`.
pub(crate) async fn open_streamable_file(
    path: &FsPath,
) -> std::io::Result<Option<(tokio::fs::File, u64, Option<i64>)>> {
    let file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let meta = file.metadata().await?;
    Ok((meta.is_file() && meta.len() > 0)
        .then(|| (file, meta.len(), crate::db::file_mtime_ms(&meta))))
}

/// Run ffmpeg with bounded concurrency, bounded time and no stdin; maps a
/// missing binary or timeout to a typed 503 and never leaks stderr to clients.
pub(super) async fn run_ffmpeg(args: &[String]) -> AppResult<FfmpegOutcome> {
    let sem = ffmpeg_semaphore();
    let _permit = match tokio::time::timeout(FFMPEG_TIMEOUT, sem.acquire_owned()).await {
        Ok(Ok(permit)) => permit,
        Ok(Err(_)) => return Err(AppError::internal("failed to run media extraction")),
        Err(_) => return Err(extraction_timeout_error()),
    };
    let mut command = tokio::process::Command::new(super::super::ffmpeg::ffmpeg_bin());
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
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
        Err(_) => Err(extraction_timeout_error()),
    }
}

/// `(cache extension, ffmpeg muxer format, response MIME type)` for raw
/// subtitle extraction. ASS/SSA are handed to the `jassub` renderer untouched;
/// image codecs are exposed as raw `sup` bytes for completeness.
pub(crate) fn raw_subtitle_spec(codec: &str) -> (&'static str, &'static str, &'static str) {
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
/// `-c:s copy`, so multi-GB MKVs are scanned once.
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

pub(super) async fn extract_missing_raw_batch(
    media: &MediaFileRow,
    cache_dir: &FsPath,
    embedded: &[(i32, &'static str, PathBuf)],
) -> AppResult<()> {
    let mut missing: Vec<(i32, &'static str, PathBuf, PathBuf)> = Vec::new();
    for &(stream_index, format, ref cache_path) in embedded {
        let cached = tokio::fs::metadata(cache_path)
            .await
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0);
        if cached {
            continue;
        }
        let tmp_path = temp_extract_path(cache_dir, media.id, stream_index, "raw")?;
        missing.push((stream_index, format, tmp_path, cache_path.clone()));
    }
    if missing.is_empty() {
        return Ok(());
    }
    tokio::fs::create_dir_all(cache_dir).await?;
    let tmp_strings: Vec<(i32, &'static str, String)> = missing
        .iter()
        .map(|(idx, fmt, tmp, _)| (*idx, *fmt, tmp.to_string_lossy().into_owned()))
        .collect();
    let arg_refs: Vec<(i32, &str, &str)> = tmp_strings
        .iter()
        .map(|(idx, fmt, tmp)| (*idx, *fmt, tmp.as_str()))
        .collect();
    let args = batch_raw_extract_args(&media.fs_path, &arg_refs);
    let outcome = match run_ffmpeg(&args).await {
        Ok(outcome) => outcome,
        Err(err) => {
            for (_, _, tmp, _) in &missing {
                remove_tmp(tmp).await;
            }
            return Err(err);
        }
    };
    if !outcome.success {
        for (_, _, tmp, _) in &missing {
            remove_tmp(tmp).await;
        }
        tracing::warn!(
            media_file_id = media.id,
            count = missing.len(),
            log = %outcome.stderr,
            "batch raw subtitle extraction failed"
        );
        return Err(AppError::internal("failed to extract subtitle tracks"));
    }
    for (_, _, tmp, cache_path) in &missing {
        let non_empty = tokio::fs::metadata(tmp)
            .await
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0);
        if !non_empty {
            remove_tmp(tmp).await;
            continue;
        }
        if let Err(err) = tokio::fs::rename(tmp, cache_path).await {
            remove_tmp(tmp).await;
            tracing::warn!(
                error = %err,
                media_file_id = media.id,
                path = %cache_path.display(),
                "cache batch-extracted raw subtitle"
            );
        }
    }
    Ok(())
}

pub(super) async fn extract_raw_subtitle(
    media: &MediaFileRow,
    track: &SubtitleTrack,
    cache_path: &FsPath,
    format: &str,
) -> AppResult<Option<Bytes>> {
    // Another flight may have completed between the caller's cache probe and
    // this leader's execution; re-check before spawning FFmpeg.
    if tokio::fs::metadata(cache_path)
        .await
        .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    {
        return Ok(None);
    }
    let Some(cache_dir) = cache_path.parent() else {
        return Err(AppError::internal("invalid subtitle cache path"));
    };
    tokio::fs::create_dir_all(cache_dir).await?;
    let tmp_path = temp_extract_path(cache_dir, media.id, track.index, "raw")?;
    let tmp_string = tmp_path.to_string_lossy();
    let args = raw_extract_args(&media.fs_path, track.index, format, &tmp_string);
    let outcome = match run_ffmpeg(&args).await {
        Ok(outcome) => outcome,
        Err(err) => {
            remove_tmp(&tmp_path).await;
            return Err(err);
        }
    };
    if !outcome.success {
        remove_tmp(&tmp_path).await;
        tracing::error!(media_file_id = media.id, stream_index = track.index, log = %outcome.stderr, "raw subtitle extraction failed");
        return Err(AppError::internal("failed to extract raw subtitle track"));
    }
    match tokio::fs::metadata(&tmp_path).await {
        Ok(meta) if meta.is_file() && meta.len() > 0 && meta.len() <= MAX_SUBTITLE_BYTES => {}
        Ok(meta) if meta.len() > MAX_SUBTITLE_BYTES => {
            remove_tmp(&tmp_path).await;
            return Err(AppError::validation("subtitle file is too large"));
        }
        Ok(_) => {
            remove_tmp(&tmp_path).await;
            tracing::error!(
                media_file_id = media.id,
                stream_index = track.index,
                "raw subtitle extraction produced no data"
            );
            return Err(AppError::internal("failed to extract raw subtitle track"));
        }
        Err(err) => {
            remove_tmp(&tmp_path).await;
            tracing::error!(error = %err, media_file_id = media.id, stream_index = track.index, "stat extracted raw subtitle");
            return Err(AppError::internal(
                "failed to read extracted subtitle track",
            ));
        }
    }
    if let Err(err) = tokio::fs::rename(&tmp_path, cache_path).await {
        // Fallback: if atomic cache publish fails, buffer once into refcounted
        // `Bytes` so the leader and any coalesced waiters can still serve it.
        let bytes = read_bounded_bytes(&tmp_path, MAX_SUBTITLE_BYTES).await;
        remove_tmp(&tmp_path).await;
        tracing::warn!(error = %err, media_file_id = media.id, stream_index = track.index, "cache raw subtitle track");
        return match bytes {
            Ok(data) if !data.is_empty() => Ok(Some(Bytes::from(data))),
            _ => Err(AppError::internal(
                "failed to read extracted subtitle track",
            )),
        };
    }
    Ok(None)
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
        assert!(has_seq(&args, &["-c:s", "copy", "-f", "ass"]), "{args:?}");
        assert!(
            !args.iter().any(|arg| arg == "-flush_packets"),
            "batch/raw extraction should not flush per packet: {args:?}"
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
