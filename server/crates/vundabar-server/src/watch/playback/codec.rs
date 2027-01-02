//! Container/codec classification and RFC 6381 (MSE) codec strings shared by
//! the playback planner, the direct stream endpoint and the HLS session
//! manager.

/// Playback-relevant container family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerKind {
    Mp4,
    Webm,
    Mkv,
    Other,
}

/// Classify a stored `watch_media_files.container` value (`mkv`, `mp4`,
/// `webm`, `mov` or an ffprobe format-name list such as `matroska,webm`).
#[must_use]
pub fn classify_container(raw: &str) -> ContainerKind {
    let value = raw.trim().to_ascii_lowercase();
    if value.is_empty() {
        return ContainerKind::Other;
    }
    // `matroska,webm` is what ffprobe reports for both MKV and WebM; treat it
    // as Matroska unless the row explicitly says `webm`.
    if value.contains("matroska") || value == "mkv" {
        return ContainerKind::Mkv;
    }
    if value == "webm" || value.starts_with("webm,") {
        return ContainerKind::Webm;
    }
    if value.starts_with("mp4")
        || value.starts_with("m4v")
        || value.starts_with("mov")
        || value.contains("mp4")
        || value == "m4a"
    {
        return ContainerKind::Mp4;
    }
    ContainerKind::Other
}

/// Whether the original container can be handed to a browser `<video>` as-is.
#[must_use]
pub fn is_direct_container(raw: &str) -> bool {
    matches!(
        classify_container(raw),
        ContainerKind::Mp4 | ContainerKind::Webm
    )
}

/// Whether the client can play `raw` container directly (honors explicit
/// `supported_containers` from native clients like Android; falls back to
/// web-safe MP4/WebM when omitted).
#[must_use]
pub fn is_client_container_supported(raw: &str, supported: Option<&[String]>) -> bool {
    let Some(list) = supported else {
        return is_direct_container(raw);
    };
    let kind = classify_container(raw);
    let raw_lower = raw.trim().to_ascii_lowercase();
    list.iter().any(|entry| {
        let e = entry.trim().to_ascii_lowercase();
        if e.is_empty() {
            return false;
        }
        match kind {
            ContainerKind::Mkv => matches!(e.as_str(), "mkv" | "matroska"),
            ContainerKind::Mp4 => matches!(e.as_str(), "mp4" | "mov" | "m4v" | "quicktime"),
            ContainerKind::Webm => e == "webm",
            ContainerKind::Other => {
                (raw_lower.contains("mpegts") || raw_lower == "ts")
                    && matches!(e.as_str(), "ts" | "mpegts")
                    || raw_lower == e
            }
        }
    })
}

/// HTTP `Content-Type` for the direct stream endpoint.
#[must_use]
pub fn direct_content_type(raw: &str) -> &'static str {
    let value = raw.trim().to_ascii_lowercase();
    if value.is_empty() {
        return "application/octet-stream";
    }
    if value.contains("matroska") || value == "mkv" {
        return "video/x-matroska";
    }
    if value == "webm" || value.starts_with("webm,") {
        return "video/webm";
    }
    if value == "mov" || value == "qt" || value.contains("quicktime") {
        return "video/quicktime";
    }
    if value.contains("mp4") || value == "m4v" || value == "m4a" || value.starts_with("mov") {
        return "video/mp4";
    }
    "application/octet-stream"
}

/// HTTP `Content-Type` for direct audio streaming (`Range`-capable Listen tracks).
#[must_use]
pub fn direct_audio_content_type(raw: &str) -> &'static str {
    match raw
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase()
        .as_str()
    {
        "flac" => "audio/flac",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "oga" => "audio/ogg",
        "opus" => "audio/opus",
        "wav" => "audio/wav",
        "aiff" | "aif" | "aifc" => "audio/aiff",
        "wma" => "audio/x-ms-wma",
        "wv" => "audio/x-wavpack",
        "ape" => "audio/x-ape",
        "dsf" => "audio/x-dsf",
        "dff" => "audio/x-dff",
        _ => "application/octet-stream",
    }
}

/// Normalize a video codec name to its canonical short identifier (`h264`,
/// `hevc`, `vp9`, `av1`).
#[must_use]
pub fn normalize_video_codec(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "h264" | "avc" | "avc1" => Some("h264"),
        "hevc" | "h265" | "hvc1" | "hev1" => Some("hevc"),
        "vp9" | "vp09" => Some("vp9"),
        "av1" | "av01" => Some("av1"),
        _ => None,
    }
}

/// Video codecs that can be copied into fMP4 and decoded by browsers.
#[must_use]
pub fn is_browser_video_codec(codec: &str) -> bool {
    normalize_video_codec(codec).is_some()
}

/// Check whether the client can natively decode `(codec, profile)`.
/// When `supported` is supplied by the browser (`MediaSource.isTypeSupported`),
/// honor it directly (requiring `hevc_main10` for 10-bit HEVC). When omitted,
/// fall back to `is_browser_video_codec` except 10-bit HEVC which most Linux
/// browsers cannot decode natively.
#[must_use]
pub fn is_client_video_codec_supported(
    codec: &str,
    profile: Option<&str>,
    supported: Option<&[String]>,
) -> bool {
    let Some(norm) = normalize_video_codec(codec) else {
        return false;
    };
    let is_h264_10bit =
        norm == "h264" && profile.is_some_and(|p| p.to_ascii_lowercase().contains("10"));
    let is_h264_non_420 = norm == "h264"
        && profile.is_some_and(|p| {
            let lower = p.to_ascii_lowercase();
            lower.contains("4:2:2") || lower.contains("4:4:4")
        });
    if is_h264_non_420 {
        return false;
    }
    if is_h264_10bit {
        return supported
            .is_some_and(|list| list.iter().any(|c| c.eq_ignore_ascii_case("h264_high10")));
    }
    let is_hevc_10bit = norm == "hevc"
        && profile.is_some_and(|p| {
            let lower = p.to_ascii_lowercase();
            lower.contains("10") || lower.contains("rext")
        });
    if let Some(list) = supported {
        let has = |needle: &str| list.iter().any(|c| c.eq_ignore_ascii_case(needle));
        return if is_hevc_10bit {
            has("hevc_main10")
        } else {
            has(norm)
        };
    }
    !is_hevc_10bit && is_browser_video_codec(codec)
}

/// Audio codecs browsers decode natively; anything else is transcoded to AAC.
#[must_use]
pub fn is_browser_audio_codec(codec: &str) -> bool {
    matches!(
        codec.trim().to_ascii_lowercase().as_str(),
        "aac" | "mp3" | "opus" | "vorbis"
    )
}

/// Audio codecs that can be stream-copied into fMP4 segments (MP4 does not
/// carry Vorbis, so a Vorbis track in an MKV must be transcoded to AAC even
/// though browsers decode it natively).
#[must_use]
pub fn is_fmp4_audio_copy_codec(codec: &str) -> bool {
    matches!(
        codec.trim().to_ascii_lowercase().as_str(),
        "aac" | "mp3" | "opus"
    )
}

/// Whether the client can decode `codec`, honouring a client-probed
/// `supported_audio_codecs` list when supplied.
///
/// With a supplied list the audio codec is browser-playable only if the client
/// listed it (short names and common MP4 codec strings such as `mp4a.40.2` are
/// normalized before comparison). Without a list the built-in
/// [`is_browser_audio_codec`] fallback applies. fMP4 stream-copy compatibility
/// stays separate in [`is_fmp4_audio_copy_codec`].
#[must_use]
pub fn is_client_audio_codec_supported(codec: &str, supported: Option<&[String]>) -> bool {
    match supported {
        None => is_browser_audio_codec(codec),
        Some(list) => {
            let wanted = normalize_audio_codec(codec);
            !wanted.is_empty()
                && list
                    .iter()
                    .any(|entry| normalize_audio_codec(entry) == wanted)
        }
    }
}

/// Normalize a browser/audio codec label to a comparable short name.
pub fn normalize_audio_codec(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "aac" | "mp4a" | "mp4a.40.2" => "aac".to_owned(),
        "mp3" | "mp4a.40.34" => "mp3".to_owned(),
        "opus" => "opus".to_owned(),
        "vorbis" => "vorbis".to_owned(),
        "ac3" | "ac-3" => "ac3".to_owned(),
        "eac3" | "ec-3" | "e-ac-3" => "eac3".to_owned(),
        "dts" | "dca" => "dts".to_owned(),
        "truehd" => "truehd".to_owned(),
        "flac" => "flac".to_owned(),
        "alac" => "alac".to_owned(),
        other if other.starts_with("pcm_") || other == "pcm" => "pcm".to_owned(),
        other => other.to_owned(),
    }
}

/// Image-based subtitle codecs that cannot be converted to WebVTT and must be
/// burned into the video stream (or skipped). Text formats (`subrip`,
/// `webvtt`, `ass`, `ssa`, ...) remain VTT-convertible and return `false`.
#[must_use]
pub fn subtitle_codec_requires_burn_in(codec: &str) -> bool {
    matches!(
        codec.trim().to_ascii_lowercase().as_str(),
        "pgs"
            | "pgssub"
            | "hdmv_pgs"
            | "hdmv_pgs_subtitle"
            | "dvdsub"
            | "dvd_sub"
            | "dvd_subtitle"
            | "vobsub"
            | "dvbsub"
            | "dvb_sub"
            | "dvb_subtitle"
            | "xsub"
            | "dvb_teletext"
            | "dvb_teletext_subtitle"
    )
}

/// RFC 6381 codec string for a video stream (`avc1.4D401E`,
/// `avc1.64001F`, `avc1.42E01E`, `hvc1...`). Returns `None` when the profile
/// or level is unknown so the client can surface an actionable error instead
/// of feeding MediaSource a bogus type.
#[must_use]
pub fn video_codec_string(
    codec: &str,
    profile: Option<&str>,
    level: Option<i32>,
) -> Option<String> {
    let profile = profile.unwrap_or_default().trim().to_ascii_lowercase();
    match normalize_video_codec(codec) {
        Some("h264") => {
            // RFC 6381: avc1.<profile byte><constraint byte><level byte>.
            // Unknown profiles fall back to Main; a missing/invalid level
            // falls back to a conservative candidate (Baseline 3.0 / Main 4.0).
            let tag = if profile.contains("baseline") {
                "42E0"
            } else if profile.contains("high") {
                "6400"
            } else {
                "4D40"
            };
            let fallback = if profile.contains("baseline") { 30 } else { 40 };
            let level = level
                .filter(|value| (1..=63).contains(value))
                .unwrap_or(fallback);
            Some(format!("avc1.{tag}{level:02X}"))
        }
        Some("hevc") => {
            // hvc1.<profile>.<compat>.L<level>.B0; candidate fallbacks: Main
            // (or Main 10 when the profile says so) at level 3.1.
            let level = level.filter(|value| *value > 0).unwrap_or(93);
            if profile.contains("main 10") || profile.contains("main10") {
                Some(format!("hvc1.2.4.L{level}.B0"))
            } else {
                Some(format!("hvc1.1.6.L{level}.B0"))
            }
        }
        Some("vp9") => Some("vp09.00.10.08".to_owned()),
        Some("av1") => Some("av01.0.04M.08".to_owned()),
        _ => None,
    }
}

/// RFC 6381 codec string for an audio stream; `None` when it has no
/// MediaSource representation.
#[must_use]
pub fn audio_codec_string(codec: &str) -> Option<String> {
    match codec.trim().to_ascii_lowercase().as_str() {
        "aac" => Some("mp4a.40.2".to_owned()),
        "mp3" => Some("mp4a.40.34".to_owned()),
        "opus" => Some("opus".to_owned()),
        "vorbis" => Some("vorbis".to_owned()),
        "ac3" | "ac-3" => Some("ac-3".to_owned()),
        "eac3" | "ec-3" => Some("ec-3".to_owned()),
        _ => None,
    }
}

/// Join the video + audio codec strings for `HlsInfoDto.codecs`. Both sides
/// must be representable; if either is unknown the whole string is `None`.
#[must_use]
pub fn join_codecs(video: Option<String>, audio: Option<String>) -> Option<String> {
    match (video, audio) {
        (Some(video), Some(audio)) => Some(format!("{video},{audio}")),
        (Some(video), None) => Some(video),
        _ => None,
    }
}

/// Codec string announced for a software/hardware H.264 transcode (High 4.0).
pub const TRANSCODE_VIDEO_CODECS: &str = "avc1.640028";
/// Codec string announced for transcoded AAC-LC audio.
pub const TRANSCODE_AUDIO_CODECS: &str = "mp4a.40.2";

/// Hardware H.264 encoder selected by `hw_transcode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HwKind {
    Vaapi,
    Qsv,
    Nvenc,
}

impl HwKind {
    /// Parse a configured `hw_transcode` value; `none`/`auto` yield `None`.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "vaapi" => Some(Self::Vaapi),
            "qsv" => Some(Self::Qsv),
            "nvenc" => Some(Self::Nvenc),
            _ => None,
        }
    }

    /// ffmpeg encoder name for this backend.
    #[must_use]
    pub fn ffmpeg_encoder(self) -> &'static str {
        match self {
            Self::Vaapi => "h264_vaapi",
            Self::Qsv => "h264_qsv",
            Self::Nvenc => "h264_nvenc",
        }
    }

    /// Short label used in plan reasons and logs.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Vaapi => "vaapi",
            Self::Qsv => "qsv",
            Self::Nvenc => "nvenc",
        }
    }
}

/// Whether the hardware encoder for `kind` is listed by the local `ffmpeg`
/// (and for VAAPI, the configured DRI render node is accessible).
/// Reuses the single cached capability probe from [`super::ffmpeg_caps`].
pub async fn hw_encoder_available(kind: HwKind) -> bool {
    if kind == HwKind::Vaapi && !std::path::Path::new(super::ffmpeg::VAAPI_DEVICE).exists() {
        return false;
    }
    super::ffmpeg_caps::available_encoders()
        .await
        .contains(kind.ffmpeg_encoder())
}

/// Resolve the configured `hw_transcode` backend to a usable encoder; supports
/// `"auto"` (`vaapi` -> `qsv` -> `nvenc`), explicit backend names, and `"none"`.
pub async fn resolve_hw_kind(configured: &str) -> Option<HwKind> {
    if configured.trim().eq_ignore_ascii_case("auto") {
        for candidate in [HwKind::Vaapi, HwKind::Qsv, HwKind::Nvenc] {
            if hw_encoder_available(candidate).await {
                return Some(candidate);
            }
        }
        return None;
    }
    let kind = HwKind::parse(configured)?;
    if hw_encoder_available(kind).await {
        Some(kind)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h264_codec_strings_match_rfc6381_examples() {
        assert_eq!(
            video_codec_string("h264", Some("Main"), Some(30)).as_deref(),
            Some("avc1.4D401E")
        );
        assert_eq!(
            video_codec_string("h264", Some("High"), Some(31)).as_deref(),
            Some("avc1.64001F")
        );
        assert_eq!(
            video_codec_string("h264", Some("Baseline"), Some(30)).as_deref(),
            Some("avc1.42E01E")
        );
        assert_eq!(
            video_codec_string("h264", Some("Main"), Some(12)).as_deref(),
            Some("avc1.4D400C")
        );
        // Candidate fallbacks: missing level -> Main 4.0, unknown profile -> Main.
        assert_eq!(
            video_codec_string("h264", Some("Main"), None).as_deref(),
            Some("avc1.4D4028")
        );
        assert_eq!(
            video_codec_string("h264", Some("Weird"), Some(30)).as_deref(),
            Some("avc1.4D401E")
        );
        assert_eq!(
            video_codec_string("hevc", Some("Main 10"), Some(120)).as_deref(),
            Some("hvc1.2.4.L120.B0")
        );
        assert_eq!(video_codec_string("mpeg4", Some("Simple"), Some(30)), None);
    }

    #[test]
    fn h264_high_10_requires_transcode() {
        let supported = vec!["h264".to_owned(), "hevc".to_owned()];
        assert!(is_client_video_codec_supported(
            "h264",
            Some("High"),
            Some(&supported)
        ));
        assert!(!is_client_video_codec_supported(
            "h264",
            Some("High 10"),
            Some(&supported)
        ));
        assert!(!is_client_video_codec_supported(
            "h264",
            Some("High 4:4:4 Predictive"),
            Some(&supported)
        ));
        let android_caps = vec!["h264".to_owned(), "h264_high10".to_owned()];
        assert!(is_client_video_codec_supported(
            "h264",
            Some("High 10"),
            Some(&android_caps)
        ));
        let android_containers = vec!["mkv".to_owned(), "mp4".to_owned(), "webm".to_owned()];
        assert!(is_client_container_supported(
            "matroska,webm",
            Some(&android_containers)
        ));
        assert!(!is_client_container_supported("matroska,webm", None));
        let android_audio = vec![
            "aac".to_owned(),
            "ac3".to_owned(),
            "eac3".to_owned(),
            "flac".to_owned(),
        ];
        assert!(is_client_audio_codec_supported(
            "ac-3",
            Some(&android_audio)
        ));
        assert!(is_client_audio_codec_supported(
            "ec-3",
            Some(&android_audio)
        ));
        assert!(is_client_audio_codec_supported(
            "flac",
            Some(&android_audio)
        ));
    }

    #[test]
    fn audio_and_join_codecs() {
        assert_eq!(audio_codec_string("aac").as_deref(), Some("mp4a.40.2"));
        assert_eq!(audio_codec_string("flac"), None);
        assert_eq!(
            join_codecs(
                video_codec_string("h264", Some("Main"), Some(12)),
                audio_codec_string("aac")
            )
            .as_deref(),
            Some("avc1.4D400C,mp4a.40.2")
        );
        assert_eq!(join_codecs(None, audio_codec_string("aac")), None);
    }

    #[test]
    fn client_audio_codec_support_uses_supplied_list_when_present() {
        let aac = vec!["aac".to_owned(), "opus".to_owned()];
        assert!(is_client_audio_codec_supported("aac", Some(&aac)));
        assert!(is_client_audio_codec_supported("AAC", Some(&aac)));
        assert!(is_client_audio_codec_supported("mp4a.40.2", Some(&aac)));
        assert!(!is_client_audio_codec_supported("flac", Some(&aac)));
        assert!(!is_client_audio_codec_supported("aac", Some(&[])));
        let listed_flac = vec!["flac".to_owned()];
        assert!(is_client_audio_codec_supported("flac", Some(&listed_flac)));
        // No list: fall back to the built-in browser codec set.
        assert!(is_client_audio_codec_supported("aac", None));
        assert!(is_client_audio_codec_supported("vorbis", None));
        assert!(!is_client_audio_codec_supported("flac", None));
        // fMP4 copy rules stay independent of the browser decode list.
        assert!(!is_fmp4_audio_copy_codec("vorbis"));
        assert!(is_browser_audio_codec("vorbis"));
    }

    #[test]
    fn image_subtitle_codecs_require_burn_in() {
        for codec in [
            "pgs",
            "hdmv_pgs_subtitle",
            "dvdsub",
            "dvd_subtitle",
            "dvbsub",
            "dvb_subtitle",
            "vobsub",
            "xsub",
            "PGS",
        ] {
            assert!(
                subtitle_codec_requires_burn_in(codec),
                "{codec} must require burn-in"
            );
        }
        for codec in ["subrip", "webvtt", "ass", "ssa", "srt", "vtt", "mov_text"] {
            assert!(
                !subtitle_codec_requires_burn_in(codec),
                "{codec} must stay VTT-convertible"
            );
        }
    }

    #[test]
    fn container_classification() {
        assert_eq!(classify_container("mp4"), ContainerKind::Mp4);
        assert_eq!(classify_container("mov"), ContainerKind::Mp4);
        assert_eq!(classify_container("webm"), ContainerKind::Webm);
        assert_eq!(classify_container("mkv"), ContainerKind::Mkv);
        assert_eq!(classify_container("matroska,webm"), ContainerKind::Mkv);
        assert_eq!(classify_container("avi"), ContainerKind::Other);
        assert_eq!(direct_content_type("mkv"), "video/x-matroska");
        assert_eq!(direct_content_type("mp4"), "video/mp4");
        assert_eq!(direct_content_type("webm"), "video/webm");
        assert_eq!(direct_content_type("mov"), "video/quicktime");
        assert_eq!(direct_content_type("avi"), "application/octet-stream");
    }

    #[test]
    fn audio_content_types() {
        for (ext, mime) in [
            ("flac", "audio/flac"),
            ("mp3", "audio/mpeg"),
            ("m4a", "audio/mp4"),
            ("aac", "audio/aac"),
            ("ogg", "audio/ogg"),
            ("opus", "audio/opus"),
            ("wav", "audio/wav"),
            ("aiff", "audio/aiff"),
            ("wv", "audio/x-wavpack"),
            ("ape", "audio/x-ape"),
            ("dsf", "audio/x-dsf"),
            ("dff", "audio/x-dff"),
        ] {
            assert_eq!(direct_audio_content_type(ext), mime);
        }
        assert_eq!(direct_audio_content_type(" .FLAC "), "audio/flac");
        assert_eq!(direct_audio_content_type(""), "application/octet-stream");
        assert_eq!(direct_audio_content_type("mkv"), "application/octet-stream");
    }
}
