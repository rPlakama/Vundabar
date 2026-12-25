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
use std::process::Command;

use serde_json::Value;

/// Environment variable overriding the `ffprobe` binary (used by Nix/deploy).
pub const FFPROBE_ENV: &str = "VUNDABAR_FFPROBE";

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

/// Probe a media file with `ffprobe` (synchronous, read-only).
pub fn probe_path(path: &Path) -> Result<ProbeOutput, ProbeError> {
    let output = Command::new(ffprobe_program())
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            "-show_chapters",
        ])
        .arg(path)
        .output();
    match output {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(ProbeError::FfprobeUnavailable)
        }
        Err(err) => Err(ProbeError::Io(err.to_string())),
        Ok(output) => {
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let message: String = stderr.trim().chars().take(240).collect();
                return Err(ProbeError::Exit {
                    code: output.status.code(),
                    message,
                });
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            probe_json(&stdout)
        }
    }
}

/// Parse raw `ffprobe -print_format json` output (tolerant of missing keys).
pub fn probe_json(json: &str) -> Result<ProbeOutput, ProbeError> {
    let root: Value =
        serde_json::from_str(json).map_err(|err| ProbeError::Parse(err.to_string()))?;
    if !root.is_object() {
        return Err(ProbeError::Parse("top-level JSON is not an object".into()));
    }
    let format = root.get("format").cloned().unwrap_or(Value::Null);
    let format_name = string_field(&format, "format_name").unwrap_or_default();
    let title = tag(&format, "title");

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

    let mut duration_ms = string_field(&format, "duration")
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

    let size_bytes = string_field(&format, "size")
        .as_deref()
        .and_then(|s| s.parse::<i64>().ok())
        .or_else(|| int_field(&format, "size"))
        .unwrap_or(0);
    let bit_rate = string_field(&format, "bit_rate")
        .as_deref()
        .and_then(|s| s.parse::<i64>().ok())
        .or_else(|| int_field(&format, "bit_rate"));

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
    let codec = match (&codec_name, kind) {
        (Some(name), _) => name.clone(),
        (None, StreamKind::Attachment) => {
            mime_type.clone().unwrap_or_else(|| "attachment".to_owned())
        }
        (None, _) => "unknown".to_owned(),
    };
    let disposition = raw.get("disposition").cloned().unwrap_or(Value::Null);
    let hdr_format = if kind == StreamKind::Video {
        detect_hdr(raw)
    } else {
        None
    };
    ProbeStream {
        index,
        kind,
        codec,
        profile: string_field(raw, "profile").filter(|p| !p.trim().is_empty()),
        level: int_field(raw, "level").and_then(|value| i32::try_from(value).ok()),
        width: int_field(raw, "width").and_then(|value| i32::try_from(value).ok()),
        height: int_field(raw, "height").and_then(|value| i32::try_from(value).ok()),
        channels: int_field(raw, "channels").and_then(|value| i32::try_from(value).ok()),
        bit_rate: string_field(raw, "bit_rate")
            .as_deref()
            .and_then(|s| s.parse::<i64>().ok())
            .or_else(|| int_field(raw, "bit_rate")),
        language: tag(raw, "language").filter(|v| !v.trim().is_empty()),
        title: tag(raw, "title").filter(|v| !v.trim().is_empty()),
        is_default: flag(&disposition, "default"),
        is_forced: flag(&disposition, "forced"),
        hdr_format,
        file_name,
        mime_type,
    }
}

/// Detect HDR signalling from `color_transfer` / Dolby Vision side data.
fn detect_hdr(raw: &Value) -> Option<String> {
    if let Some(items) = raw.get("side_data_list").and_then(Value::as_array) {
        for item in items {
            let data_type = string_field(item, "side_data_type")
                .unwrap_or_default()
                .to_ascii_lowercase();
            if data_type.contains("dolby vision") || data_type.contains("dovi") {
                return Some("dolby_vision".to_owned());
            }
        }
    }
    let transfer = string_field(raw, "color_transfer")
        .unwrap_or_default()
        .to_ascii_lowercase();
    match transfer.as_str() {
        "smpte2084" => Some("hdr10".to_owned()),
        "arib-std-b67" => Some("hlg".to_owned()),
        _ => None,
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
        "ogv" | "ogg" => "ogv",
        "mpg" | "mpeg" => "mpg",
        "3gp" => "3gp",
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
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(rel: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/fixtures/watch-library")
            .join(rel)
    }

    const SAMPLE_JSON: &str = r#"{
      "streams": [
        {"index": 0, "codec_name": "h264", "profile": "Main", "codec_type": "video",
         "width": 320, "height": 180, "level": 12, "disposition": {"default": 0, "forced": 0},
         "tags": {"ENCODER": "Lavc"}},
        {"index": 1, "codec_name": "aac", "profile": "LC", "codec_type": "audio", "channels": 2,
         "bit_rate": "64000", "disposition": {"default": 1, "forced": 0},
         "tags": {"language": "eng", "title": "English"}},
        {"index": 2, "codec_name": "subrip", "codec_type": "subtitle",
         "disposition": {"default": 0, "forced": 1}, "tags": {"language": "eng", "title": "English"}},
        {"index": 3, "codec_type": "attachment", "tags": {"filename": "Font.ttf", "mimetype": "font/ttf"}},
        {"index": 4, "codec_name": "bin_data", "codec_type": "data"}
      ],
      "chapters": [
        {"start_time": "0.000000", "end_time": "0.750000", "tags": {"title": "Opening"}},
        {"start_time": "0.750000", "end_time": "1.500000", "tags": {"title": "Closing"}}
      ],
      "format": {"format_name": "matroska,webm", "duration": "1.500000", "size": "53277",
                 "bit_rate": "280220", "tags": {"title": "Sample"}}
    }"#;

    #[test]
    fn parses_streams_chapters_and_attachments() {
        let probe = probe_json(SAMPLE_JSON).expect("parse sample");
        assert_eq!(probe.format_name, "matroska,webm");
        assert_eq!(probe.duration_ms, 1500);
        assert_eq!(probe.size_bytes, 53277);
        assert_eq!(probe.bit_rate, Some(280220));
        assert_eq!(probe.title.as_deref(), Some("Sample"));
        assert_eq!(probe.streams.len(), 5);

        let video = probe.video_stream().expect("video");
        assert_eq!(video.index, 0);
        assert_eq!(video.codec, "h264");
        assert_eq!(video.profile.as_deref(), Some("Main"));
        assert_eq!(video.level, Some(12));
        assert_eq!((video.width, video.height), (Some(320), Some(180)));
        assert_eq!(video.hdr_format, None);

        let audios: Vec<&ProbeStream> = probe.streams_of(StreamKind::Audio).collect();
        assert_eq!(audios.len(), 1);
        assert_eq!(audios[0].language.as_deref(), Some("eng"));
        assert_eq!(audios[0].title.as_deref(), Some("English"));
        assert_eq!(audios[0].channels, Some(2));
        assert_eq!(audios[0].bit_rate, Some(64000));
        assert!(audios[0].is_default);
        assert!(!audios[0].is_forced);

        let subs: Vec<&ProbeStream> = probe.streams_of(StreamKind::Subtitle).collect();
        assert_eq!(subs.len(), 1);
        assert!(subs[0].is_forced);
        assert_eq!(subs[0].codec, "subrip");

        let attachments: Vec<&ProbeStream> = probe.attachment_streams().collect();
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].file_name.as_deref(), Some("Font.ttf"));
        assert_eq!(attachments[0].mime_type.as_deref(), Some("font/ttf"));
        assert_eq!(attachments[0].codec, "font/ttf");
        assert_eq!(attachments[0].index, 3);

        // Data streams are exposed but marked non-persistable.
        let data: Vec<&ProbeStream> = probe.streams_of(StreamKind::Other).collect();
        assert_eq!(data.len(), 1);
        assert!(!data[0].kind.is_persistable());

        assert_eq!(probe.chapters.len(), 2);
        assert_eq!(probe.chapters[0].start_ms, 0);
        assert_eq!(probe.chapters[0].end_ms, Some(750));
        assert_eq!(probe.chapters[0].title.as_deref(), Some("Opening"));
        assert_eq!(probe.chapters[1].start_ms, 750);
        assert_eq!(probe.chapters[1].end_ms, Some(1500));
    }

    #[test]
    fn tolerates_missing_sections_and_derives_duration() {
        let probe =
            probe_json(r#"{"streams": [{"index": 0, "codec_type": "video", "duration": "2.25"}]}"#)
                .expect("tolerant parse");
        assert_eq!(probe.duration_ms, 2250);
        assert_eq!(probe.size_bytes, 0);
        assert_eq!(probe.chapters.len(), 0);
        assert_eq!(
            probe.video_stream().map(|s| s.codec.as_str()),
            Some("unknown")
        );

        let empty = probe_json("{}").expect("empty object parses");
        assert_eq!(empty.duration_ms, 0);
        assert!(empty.streams.is_empty());
        assert!(empty.chapters.is_empty());

        assert!(probe_json("not json").is_err());
        assert!(probe_json("[]").is_err());
    }

    #[test]
    fn detects_hdr_signalling() {
        assert_eq!(parse_seconds_to_ms("0.750000"), Some(750));
        assert_eq!(parse_seconds_to_ms("1.5"), Some(1500));
        assert_eq!(parse_seconds_to_ms("bad"), None);
        let hdr = probe_json(
            r#"{"streams":[{"index":0,"codec_type":"video","codec_name":"hevc",
                "color_transfer":"smpte2084"}]}"#,
        )
        .expect("hdr parse");
        assert_eq!(
            hdr.video_stream().and_then(|s| s.hdr_format.as_deref()),
            Some("hdr10")
        );
        let dovi = probe_json(
            r#"{"streams":[{"index":0,"codec_type":"video","codec_name":"hevc",
                "side_data_list":[{"side_data_type":"Dolby Vision Configuration"}]}]}"#,
        )
        .expect("dovi parse");
        assert_eq!(
            dovi.video_stream().and_then(|s| s.hdr_format.as_deref()),
            Some("dolby_vision")
        );
    }

    #[test]
    fn container_mapping_prefers_extension_then_format() {
        assert_eq!(
            container_for_path(Path::new("a/b.mkv"), "matroska,webm"),
            "mkv"
        );
        assert_eq!(
            container_for_path(Path::new("a/b.mp4"), "mov,mp4,m4a"),
            "mp4"
        );
        assert_eq!(
            container_for_path(Path::new("a/b.webm"), "matroska,webm"),
            "webm"
        );
        assert_eq!(
            container_for_path(Path::new("a/b.bin"), "matroska,webm"),
            "mkv"
        );
        assert_eq!(container_for_path(Path::new("a/b.bin"), "mpegts"), "ts");
        assert_eq!(container_for_path(Path::new("a/b.bin"), "weird"), "weird");
    }

    #[test]
    fn probes_fixture_mkv_and_mp4_without_mutating_sources() {
        // The fixture root is read-only; snapshot sizes+mtime before/after.
        let root = fixture("");
        let e01 = fixture("Series/Test Show/Season 01/Test.Show.S01E01.1080p.mkv");
        let before = std::fs::metadata(&e01)
            .ok()
            .map(|m| (m.len(), m.modified().ok()));
        let probe = match probe_path(&e01) {
            Ok(probe) => probe,
            Err(err) if err.is_unavailable() => return,
            Err(err) => panic!("probe E01: {err}"),
        };
        let after = std::fs::metadata(&e01)
            .ok()
            .map(|m| (m.len(), m.modified().ok()));
        assert_eq!(before, after, "probing must not mutate the source file");
        assert!(root.exists());

        assert_eq!(probe.container(&e01), "mkv");
        assert_eq!(probe.duration_ms, 1521);
        assert!(probe.size_bytes > 10_000);

        let video = probe.video_stream().expect("video stream");
        assert_eq!(video.codec, "h264");
        assert_eq!(video.profile.as_deref(), Some("Main"));
        assert_eq!(video.level, Some(12));
        assert_eq!((video.width, video.height), (Some(320), Some(180)));

        let audio: Vec<&ProbeStream> = probe.streams_of(StreamKind::Audio).collect();
        assert_eq!(audio.len(), 2);
        assert_eq!(audio[0].language.as_deref(), Some("eng"));
        assert_eq!(audio[0].title.as_deref(), Some("English"));
        assert!(audio[0].is_default);
        assert_eq!(audio[1].language.as_deref(), Some("jpn"));
        assert!(!audio[1].is_default);
        assert_eq!(audio[0].channels, Some(2));

        let subs: Vec<&ProbeStream> = probe.streams_of(StreamKind::Subtitle).collect();
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].codec, "subrip");
        assert_eq!(subs[0].language.as_deref(), Some("eng"));

        let attachments: Vec<&ProbeStream> = probe.attachment_streams().collect();
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].file_name.as_deref(), Some("Font.ttf"));
        assert_eq!(attachments[0].mime_type.as_deref(), Some("font/ttf"));

        assert_eq!(probe.chapters.len(), 2);
        assert_eq!(probe.chapters[0].start_ms, 0);
        assert_eq!(probe.chapters[0].end_ms, Some(750));
        assert_eq!(probe.chapters[0].title.as_deref(), Some("Opening"));
        assert_eq!(probe.chapters[1].start_ms, 750);
        assert_eq!(probe.chapters[1].end_ms, Some(1500));
        assert_eq!(probe.chapters[1].title.as_deref(), Some("Closing"));

        // Film MP4: faststart H.264 + AAC, no chapters/attachments.
        let film = fixture("Films/Test Film (2020)/Test Film (2020).mp4");
        let film_probe = probe_path(&film).expect("probe film");
        assert_eq!(film_probe.container(&film), "mp4");
        assert_eq!(film_probe.duration_ms, 1500);
        assert_eq!(film_probe.streams_of(StreamKind::Audio).count(), 1);
        assert_eq!(film_probe.streams_of(StreamKind::Subtitle).count(), 0);
        assert_eq!(film_probe.attachment_streams().count(), 0);
        assert!(film_probe.chapters.is_empty());
        assert_eq!(
            film_probe.video_stream().map(|v| v.codec.as_str()),
            Some("h264")
        );

        // E02: single audio, no subs/chapters/attachments.
        let e02 = fixture("Series/Test Show/Season 01/Test.Show.S01E02.1080p.mkv");
        let e02_probe = probe_path(&e02).expect("probe E02");
        assert_eq!(e02_probe.streams_of(StreamKind::Audio).count(), 1);
        assert_eq!(e02_probe.streams_of(StreamKind::Subtitle).count(), 0);
        assert_eq!(e02_probe.attachment_streams().count(), 0);
        assert!(e02_probe.chapters.is_empty());
    }

    #[test]
    fn probe_missing_file_reports_error_not_panic() {
        let missing = std::env::temp_dir().join("vundabar-probe-does-not-exist.mkv");
        match probe_path(&missing) {
            Err(ProbeError::FfprobeUnavailable) | Err(ProbeError::Exit { .. }) => {}
            other => panic!("unexpected probe result for missing file: {other:?}"),
        }
    }
}
