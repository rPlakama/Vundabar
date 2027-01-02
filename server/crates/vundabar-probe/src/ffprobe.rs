//! ffprobe-backed container probe.
//!
//! Runs `ffprobe -v error -print_format json -show_format -show_streams
//! -show_chapters <path>` and maps the JSON into stable structs. The probe is
//! read-only: it only reads container metadata and never touches the source
//! file. Callers are responsible for running [`probe_path`] off the async
//! runtime (`spawn_blocking` / bounded worker pool).
//!
//! Default ffprobe analysis caps are kept on purpose: tighter caps measured only
//! ~6% faster on sshfs while dropping AAC profile/PGS dims/start_time/bit_rate.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Environment variable overriding the `ffprobe` binary (used by Nix/deploy).
pub const FFPROBE_ENV: &str = "VUNDABAR_FFPROBE";
const FFPROBE_TIMEOUT_SECS: u64 = 45;
const MAX_STDOUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_STDERR_BYTES: usize = 64 * 1024;
const STDOUT_LIMIT_ERR: &str = "ffprobe stdout exceeded 8 MiB limit";
const FFPROBE_SHOW_ENTRIES: &str = concat!(
    "format=format_name,duration,size,bit_rate:format_tags:chapter=start_time,start,end_time,end:",
    "chapter_tags:stream=index,codec_name,codec_type,profile,level,width,height,channels,",
    "channel_layout,sample_rate,bit_rate,bits_per_raw_sample,bits_per_sample,duration,",
    "color_primaries,color_transfer,color_space,color_range,pix_fmt,avg_frame_rate,r_frame_rate:",
    "stream_disposition=default,forced:stream_tags:stream_side_data=side_data_type,dv_profile,",
    "dv_level,dv_bl_signal_compatibility_id,rpu_present_flag,el_present_flag,bl_present_flag,",
    "max_content,max_average",
);

/// Stream/media kind as reported by ffprobe `codec_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Video,
    Audio,
    Subtitle,
    Attachment,
    Other,
}

impl StreamKind {
    /// Map the ffprobe `codec_type` string to a [`StreamKind`].
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "video" => Self::Video,
            "audio" => Self::Audio,
            "subtitle" => Self::Subtitle,
            "attachment" => Self::Attachment,
            _ => Self::Other,
        }
    }

    /// Wire/SQL string (`video` | `audio` | `subtitle` | `attachment` | `data`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Subtitle => "subtitle",
            Self::Attachment => "attachment",
            Self::Other => "data",
        }
    }

    /// Whether this stream kind is persisted in `watch_streams`.
    #[must_use]
    pub fn is_persistable(self) -> bool {
        !matches!(self, Self::Other)
    }
}

/// One probed stream (video, audio, subtitle, attachment or data).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeStream {
    /// Container stream index (ffprobe `index`, stored as `stream_index`).
    pub index: i32,
    pub kind: StreamKind,
    /// `codec_name`, or the attachment mimetype for attachment streams.
    pub codec: String,
    pub profile: Option<String>,
    /// Video profile level (ffprobe `level`, e.g. `12` = 1.2, `30` = 3.0).
    pub level: Option<i32>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub channels: Option<i32>,
    pub bit_rate: Option<i64>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    /// `hdr10` | `hlg` | `dolby_vision` when the stream carries HDR signalling.
    pub hdr_format: Option<String>,
    /// Attachment file name (`tags.filename`), MKV font attachments only.
    pub file_name: Option<String>,
    /// Attachment MIME type (`tags.mimetype`), MKV font attachments only.
    pub mime_type: Option<String>,
    /// Extended color/HDR/Dolby Vision and audio profile metadata.
    pub tech: crate::tech_meta::StreamTechMeta,
}

/// One chapter marker from `-show_chapters`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeChapter {
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub title: Option<String>,
}

/// Full probe result for one media file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutput {
    /// Raw ffprobe `format.format_name` (e.g. `matroska,webm`).
    pub format_name: String,
    pub duration_ms: i64,
    pub size_bytes: i64,
    pub bit_rate: Option<i64>,
    /// Container-level title (`format.tags.title`).
    pub title: Option<String>,
    pub streams: Vec<ProbeStream>,
    pub chapters: Vec<ProbeChapter>,
}

impl ProbeOutput {
    /// All streams of a given kind in container order.
    pub fn streams_of(&self, kind: StreamKind) -> impl Iterator<Item = &ProbeStream> {
        self.streams.iter().filter(move |s| s.kind == kind)
    }

    /// Primary video stream (first video stream).
    #[must_use]
    pub fn video_stream(&self) -> Option<&ProbeStream> {
        self.streams.iter().find(|s| s.kind == StreamKind::Video)
    }

    /// First audio stream.
    #[must_use]
    pub fn audio_stream(&self) -> Option<&ProbeStream> {
        self.streams.iter().find(|s| s.kind == StreamKind::Audio)
    }

    /// Attachment streams (MKV font attachments).
    pub fn attachment_streams(&self) -> impl Iterator<Item = &ProbeStream> {
        self.streams_of(StreamKind::Attachment)
    }

    /// Normalized container label for `watch_media_files.container`.
    #[must_use]
    pub fn container(&self, path: &Path) -> String {
        container_for_path(path, &self.format_name)
    }
}

/// Probe failures. None of the variants carry response bodies or secrets.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ProbeError {
    #[error("ffprobe binary is not available on PATH (set {FFPROBE_ENV} to override)")]
    FfprobeUnavailable,
    #[error("could not run ffprobe: {0}")]
    Io(String),
    #[error("ffprobe exited with status {code:?}: {message}")]
    Exit { code: Option<i32>, message: String },
    #[error("could not parse ffprobe output: {0}")]
    Parse(String),
}

impl ProbeError {
    /// Whether the failure is only that `ffprobe` is absent from the host.
    #[must_use]
    pub fn is_unavailable(&self) -> bool {
        matches!(self, Self::FfprobeUnavailable)
    }
}

/// Resolve the `ffprobe` program (`VUNDABAR_FFPROBE` or `ffprobe` on PATH).
fn ffprobe_program() -> std::ffi::OsString {
    std::env::var_os(FFPROBE_ENV)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| std::ffi::OsString::from("ffprobe"))
}

struct KillOnDrop(Option<Child>);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn read_bounded(
    mut reader: impl std::io::Read,
    limit: usize,
    overflow: Option<&AtomicBool>,
) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        let take = limit.saturating_sub(out.len()).min(n);
        out.extend_from_slice(&buf[..take]);
        if take < n
            && let Some(flag) = overflow
        {
            flag.store(true, Ordering::Relaxed);
            break;
        }
    }
    Ok(out)
}

/// Probe a media file with `ffprobe` (synchronous, read-only, bounded).
pub fn probe_path(path: &Path) -> Result<ProbeOutput, ProbeError> {
    let child = Command::new(ffprobe_program())
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_entries",
            FFPROBE_SHOW_ENTRIES,
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                ProbeError::FfprobeUnavailable
            } else {
                ProbeError::Io(err.to_string())
            }
        })?;
    let mut guard = KillOnDrop(Some(child));
    let (Some(stdout), Some(stderr)) = (
        guard.0.as_mut().and_then(|c| c.stdout.take()),
        guard.0.as_mut().and_then(|c| c.stderr.take()),
    ) else {
        return Err(ProbeError::Io("ffprobe pipes unavailable".to_owned()));
    };
    let overflow = Arc::new(AtomicBool::new(false));
    let ov_flag = Arc::clone(&overflow);
    let out_h = std::thread::spawn(move || read_bounded(stdout, MAX_STDOUT_BYTES, Some(&ov_flag)));
    let err_h = std::thread::spawn(move || read_bounded(stderr, MAX_STDERR_BYTES, None));
    let deadline = Instant::now() + Duration::from_secs(FFPROBE_TIMEOUT_SECS);
    let mut poll_ms = 2u64;
    let wait_res = loop {
        if overflow.load(Ordering::Relaxed) {
            break Err(ProbeError::Io(STDOUT_LIMIT_ERR.to_owned()));
        }
        match guard.0.as_mut().map(Child::try_wait) {
            Some(Ok(Some(status))) => {
                guard.0 = None;
                break Ok(status);
            }
            Some(Ok(None)) if Instant::now() >= deadline => {
                break Err(ProbeError::Io(format!(
                    "ffprobe timed out after {FFPROBE_TIMEOUT_SECS}s"
                )));
            }
            Some(Ok(None)) => {
                std::thread::sleep(Duration::from_millis(poll_ms));
                poll_ms = (poll_ms * 2).min(20);
            }
            Some(Err(err)) => break Err(ProbeError::Io(err.to_string())),
            None => break Err(ProbeError::Io("ffprobe child handle missing".to_owned())),
        }
    };
    let status = match wait_res {
        Ok(status) => status,
        Err(err) => {
            drop(guard);
            let _ = (out_h.join(), err_h.join());
            return Err(err);
        }
    };
    let stdout_bytes = out_h
        .join()
        .map_err(|_| ProbeError::Io("ffprobe stdout reader panicked".to_owned()))?
        .map_err(|err| ProbeError::Io(err.to_string()))?;
    let stderr_bytes = err_h.join().ok().and_then(Result::ok).unwrap_or_default();
    if overflow.load(Ordering::Relaxed) {
        return Err(ProbeError::Io(STDOUT_LIMIT_ERR.to_owned()));
    }
    if !status.success() {
        let stderr_text = String::from_utf8_lossy(&stderr_bytes);
        let message: String = stderr_text.trim().chars().take(240).collect();
        return Err(ProbeError::Exit {
            code: status.code(),
            message,
        });
    }
    probe_json(&String::from_utf8_lossy(&stdout_bytes))
}

/// Parse raw `ffprobe -print_format json` output (tolerant of missing keys).
pub fn probe_json(json: &str) -> Result<ProbeOutput, ProbeError> {
    let root: Value =
        serde_json::from_str(json).map_err(|err| ProbeError::Parse(err.to_string()))?;
    if !root.is_object() {
        return Err(ProbeError::Parse("top-level JSON is not an object".into()));
    }
    let format = root.get("format").unwrap_or(&Value::Null);
    let format_name = string_field(format, "format_name").unwrap_or_default();
    let title = tag(format, "title");

    let mut streams = Vec::new();
    if let Some(items) = root.get("streams").and_then(Value::as_array) {
        for (position, raw) in items.iter().enumerate() {
            streams.push(parse_stream(raw, position));
        }
    }
    streams.sort_by_key(|s| s.index);

    let mut chapters = Vec::new();
    if let Some(items) = root.get("chapters").and_then(Value::as_array) {
        for raw in items {
            let start_ms = string_field(raw, "start_time")
                .as_deref()
                .and_then(parse_seconds_to_ms)
                .or_else(|| int_field(raw, "start").map(|value| value.max(0) / 1_000_000))
                .unwrap_or(0);
            let end_ms = string_field(raw, "end_time")
                .as_deref()
                .and_then(parse_seconds_to_ms)
                .or_else(|| int_field(raw, "end").map(|value| value.max(0) / 1_000_000));
            let chapter_title = tag(raw, "title").filter(|t| !t.trim().is_empty());
            chapters.push(ProbeChapter {
                start_ms,
                end_ms: end_ms.filter(|end| *end >= start_ms),
                title: chapter_title,
            });
        }
    }
    chapters.sort_by_key(|c| c.start_ms);

    let mut duration_ms = string_field(format, "duration")
        .as_deref()
        .and_then(parse_seconds_to_ms)
        .unwrap_or(0);
    if duration_ms <= 0 {
        // Fall back to the longest stream duration, then the last chapter end.
        let stream_max = root
            .get("streams")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|raw| {
                        string_field(raw, "duration")
                            .as_deref()
                            .and_then(parse_seconds_to_ms)
                    })
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        let chapter_max = chapters.iter().filter_map(|c| c.end_ms).max().unwrap_or(0);
        duration_ms = stream_max.max(chapter_max);
    }

    let size_bytes = string_field(format, "size")
        .as_deref()
        .and_then(|s| s.parse::<i64>().ok())
        .or_else(|| int_field(format, "size"))
        .unwrap_or(0);
    let bit_rate = string_field(format, "bit_rate")
        .as_deref()
        .and_then(|s| s.parse::<i64>().ok())
        .or_else(|| int_field(format, "bit_rate"));

    Ok(ProbeOutput {
        format_name,
        duration_ms: duration_ms.max(0),
        size_bytes: size_bytes.max(0),
        bit_rate,
        title: title.filter(|t| !t.trim().is_empty()),
        streams,
        chapters,
    })
}

fn parse_stream(raw: &Value, position: usize) -> ProbeStream {
    let index = int_field(raw, "index")
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or(i32::try_from(position).unwrap_or(0));
    let kind = StreamKind::parse(&string_field(raw, "codec_type").unwrap_or_default());
    let codec_name = string_field(raw, "codec_name").filter(|c| !c.trim().is_empty());
    let file_name = tag(raw, "filename").filter(|v| !v.trim().is_empty());
    let mime_type = tag(raw, "mimetype").filter(|v| !v.trim().is_empty());
    let codec = match (codec_name, kind) {
        (Some(name), _) => name,
        (None, StreamKind::Attachment) => {
            mime_type.clone().unwrap_or_else(|| "attachment".to_owned())
        }
        (None, _) => "unknown".to_owned(),
    };
    let disposition = raw.get("disposition").unwrap_or(&Value::Null);
    let profile = string_field(raw, "profile").filter(|p| !p.trim().is_empty());
    let channels = int_field(raw, "channels").and_then(|value| i32::try_from(value).ok());
    let (hdr_format, tech) = crate::tech_meta::extract_ffprobe_tech_meta(
        raw,
        kind,
        &codec,
        profile.as_deref(),
        channels,
    );
    ProbeStream {
        index,
        kind,
        codec,
        profile,
        level: int_field(raw, "level").and_then(|value| i32::try_from(value).ok()),
        width: int_field(raw, "width").and_then(|value| i32::try_from(value).ok()),
        height: int_field(raw, "height").and_then(|value| i32::try_from(value).ok()),
        channels,
        bit_rate: string_field(raw, "bit_rate")
            .as_deref()
            .and_then(|s| s.parse::<i64>().ok())
            .or_else(|| int_field(raw, "bit_rate")),
        language: tag(raw, "language").filter(|v| !v.trim().is_empty()),
        title: tag(raw, "title").filter(|v| !v.trim().is_empty()),
        is_default: flag(disposition, "default"),
        is_forced: flag(disposition, "forced"),
        hdr_format,
        file_name,
        mime_type,
        tech,
    }
}

/// Read a JSON string field (empty strings become `None`).
fn string_field(value: &Value, key: &str) -> Option<String> {
    let raw = value.get(key)?;
    match raw {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// Read a JSON integer field, accepting numeric strings.
fn int_field(value: &Value, key: &str) -> Option<i64> {
    let raw = value.get(key)?;
    match raw {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|f| f.round() as i64)),
        Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// Read a JSON boolean-ish disposition flag (number `0`/`1` or bool).
fn flag(value: &Value, key: &str) -> bool {
    match value.get(key) {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_i64().map(|n| n != 0).unwrap_or(false),
        Some(Value::String(text)) => matches!(text.as_str(), "1" | "true" | "yes"),
        _ => false,
    }
}

/// Read a tag value case-insensitively (`title`, `TITLE`, `Title`, ...).
fn tag(value: &Value, key: &str) -> Option<String> {
    let tags = value.get("tags")?.as_object()?;
    if let Some(found) = tags.get(key) {
        return value_to_string(found);
    }
    for (name, found) in tags {
        if name.eq_ignore_ascii_case(key) {
            return value_to_string(found);
        }
    }
    None
}

fn value_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// Parse an ffprobe seconds string (e.g. `"1.521000"`) into whole milliseconds.
#[must_use]
pub fn parse_seconds_to_ms(raw: &str) -> Option<i64> {
    let seconds: f64 = raw.trim().parse().ok()?;
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    Some((seconds * 1000.0).round() as i64)
}

/// Map a file extension + ffprobe `format_name` to a stable container label.
#[must_use]
pub fn container_for_path(path: &Path, format_name: &str) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let mapped = match ext.as_str() {
        "mkv" => "mkv",
        "mp4" | "m4v" => "mp4",
        "mov" => "mov",
        "webm" => "webm",
        "avi" => "avi",
        "ts" | "m2ts" | "mts" => "ts",
        "flv" => "flv",
        "wmv" => "wmv",
        "ogv" => "ogv",
        "ogg" | "oga" => "ogg",
        "mpg" | "mpeg" => "mpg",
        "3gp" => "3gp",
        "flac" => "flac",
        "mp3" => "mp3",
        "wav" => "wav",
        "opus" => "opus",
        "m4a" => "m4a",
        "aac" => "aac",
        "wma" => "wma",
        "aif" | "aiff" | "aifc" => "aiff",
        "wv" => "wv",
        "ape" => "ape",
        "dsf" | "dff" => "dsd",
        _ => "",
    };
    if !mapped.is_empty() {
        return mapped.to_owned();
    }
    let fmt = format_name.to_ascii_lowercase();
    if fmt.contains("matroska") {
        // ffprobe reports `matroska,webm` for both MKV and WebM; the extension
        // above is authoritative for `.webm`, so the fallback is MKV.
        "mkv".to_owned()
    } else if fmt.contains("mp4") || fmt.contains("mov") || fmt.contains("m4a") {
        "mp4".to_owned()
    } else if fmt.contains("avi") {
        "avi".to_owned()
    } else if fmt.contains("mpegts") {
        "ts".to_owned()
    } else if fmt.contains("flv") {
        "flv".to_owned()
    } else {
        format_name
            .split(',')
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("bin")
            .to_owned()
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
#[path = "ffprobe_tests.rs"]
mod tests;
