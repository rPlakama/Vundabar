//! Subtitle track assembly: DB subtitle streams (embedded container tracks and
//! scanner-indexed external sibling files) plus plan-time discovery of sibling
//! `.srt/.vtt/.ass` files that are not yet in the database.
//!
//! External files persisted by the scanner keep their stored `stream_index`;
//! discovered-only siblings receive deterministic synthetic indices starting at
//! [`DISCOVERED_INDEX_BASE`], skipping any index already used by a DB row.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use vundabar_types::WatchStreamDto;

use super::media::StreamRow;

/// First synthetic index for sibling subtitle files discovered at plan time.
pub const DISCOVERED_INDEX_BASE: i32 = 1000;

/// Subtitle extensions we understand, mapped to the codec names the scanner
/// stores in `watch_streams.codec`.
const SUBTITLE_EXTENSIONS: [(&str, &str); 4] = [
    ("srt", "subrip"),
    ("vtt", "webvtt"),
    ("ass", "ass"),
    ("ssa", "ass"),
];

/// Trailing release/quality tokens that may follow the episode stem in the
/// media filename but are absent from the sibling subtitle filename.
const QUALITY_TOKENS: [&str; 28] = [
    "1080p", "720p", "2160p", "480p", "576p", "4k", "uhd", "hdr", "hdr10", "dv", "x264", "x265",
    "h264", "h265", "hevc", "av1", "web", "web-dl", "webrip", "bluray", "brrip", "10bit", "8bit",
    "remux", "proper", "repack", "multi", "dual",
];

/// A resolved subtitle track: embedded container stream or external file.
#[derive(Debug, Clone)]
pub struct SubtitleTrack {
    pub index: i32,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_external: bool,
    /// Canonical path of the external subtitle file (external tracks only).
    pub path: Option<PathBuf>,
}

impl SubtitleTrack {
    /// Wire DTO for the stream lists (`subtitle_streams`).
    #[must_use]
    pub fn to_dto(&self) -> WatchStreamDto {
        WatchStreamDto {
            index: self.index,
            kind: "subtitle".to_owned(),
            codec: self.codec.clone(),
            profile: None,
            language: self.language.clone(),
            title: self.title.clone(),
            width: None,
            height: None,
            channels: None,
            bitrate: None,
            level: None,
            is_default: self.is_default,
            is_forced: self.is_forced,
            is_external: self.is_external,
            hdr_format: None,
        }
    }
}

struct DiscoveredSubtitle {
    path: PathBuf,
    codec: &'static str,
    language: Option<String>,
    is_forced: bool,
}

/// Assemble the subtitle track list for one media file. DB rows come first
/// (preserving embedded + scanner-indexed external files); sibling files not
/// already covered by an external DB row are appended with synthetic indices.
pub async fn collect_subtitle_tracks(
    streams: &[StreamRow],
    media_path: &Path,
) -> Vec<SubtitleTrack> {
    let mut tracks: Vec<SubtitleTrack> = Vec::new();
    let mut used_indices: HashSet<i32> = HashSet::new();
    let mut db_external_paths: HashSet<PathBuf> = HashSet::new();

    for stream in streams.iter().filter(|stream| stream.kind == "subtitle") {
        used_indices.insert(stream.stream_index);
        let path = if stream.is_external {
            let resolved = match stream.ext_path.as_deref() {
                Some(raw) if !raw.trim().is_empty() => resolve_existing(raw).await,
                _ => None,
            };
            if let Some(path) = &resolved {
                db_external_paths.insert(path.clone());
            }
            resolved
        } else {
            None
        };
        tracks.push(SubtitleTrack {
            index: stream.stream_index,
            codec: stream.codec.clone(),
            language: stream.language.clone(),
            title: stream.title.clone(),
            is_default: stream.is_default,
            is_forced: stream.is_forced,
            is_external: stream.is_external,
            path,
        });
    }

    let mut next_index = DISCOVERED_INDEX_BASE;
    for file in discover_external_subtitles(media_path).await {
        if db_external_paths.contains(&file.path) {
            continue;
        }
        let mut candidate = next_index;
        while used_indices.contains(&candidate) {
            if candidate == i32::MAX {
                break;
            }
            candidate += 1;
        }
        if used_indices.contains(&candidate) {
            continue;
        }
        used_indices.insert(candidate);
        next_index = candidate.saturating_add(1);
        tracks.push(SubtitleTrack {
            index: candidate,
            codec: file.codec.to_owned(),
            language: file.language,
            title: None,
            is_default: false,
            is_forced: file.is_forced,
            is_external: true,
            path: Some(file.path),
        });
    }

    tracks.sort_by_key(|track| track.index);
    tracks
}

/// Canonicalize an external path when it exists; keep the raw path otherwise
/// so the serving endpoint can report a clean 404.
async fn resolve_existing(raw: &str) -> Option<PathBuf> {
    let path = PathBuf::from(raw.trim());
    match tokio::fs::canonicalize(&path).await {
        Ok(canonical) => Some(canonical),
        Err(_) => Some(path),
    }
}

/// Scan the media file's directory for sibling subtitle files whose stem
/// matches the media stem (optionally after stripping quality tokens) with an
/// optional language/forced suffix.
async fn discover_external_subtitles(media_path: &Path) -> Vec<DiscoveredSubtitle> {
    let Some(parent) = media_path.parent() else {
        return Vec::new();
    };
    let Some(media_stem) = media_path.file_stem().and_then(|stem| stem.to_str()) else {
        return Vec::new();
    };
    let prefixes = subtitle_prefixes(media_stem);

    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    let Ok(mut dir) = tokio::fs::read_dir(parent).await else {
        return Vec::new();
    };
    while let Ok(Some(entry)) = dir.next_entry().await {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type().await else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        entries.push((name, entry.path()));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));

    let mut out: Vec<DiscoveredSubtitle> = Vec::new();
    for (name, path) in entries {
        let Some((stem, ext)) = name.rsplit_once('.') else {
            continue;
        };
        let ext_lower = ext.to_ascii_lowercase();
        let Some((_, codec)) = SUBTITLE_EXTENSIONS
            .iter()
            .find(|(known_ext, _)| *known_ext == ext_lower)
        else {
            continue;
        };
        let stem_lower = stem.to_ascii_lowercase();
        let Some((language, is_forced)) = match_subtitle_stem(&stem_lower, &prefixes) else {
            continue;
        };
        let canonical = tokio::fs::canonicalize(&path).await.unwrap_or(path);
        out.push(DiscoveredSubtitle {
            path: canonical,
            codec,
            language,
            is_forced,
        });
    }
    out
}

/// Media stem candidates: the full stem first, then progressively shorter
/// stems with trailing quality/release tokens stripped.
fn subtitle_prefixes(media_stem: &str) -> Vec<String> {
    let lower = media_stem.to_ascii_lowercase();
    let mut prefixes = vec![lower.clone()];
    let mut current = lower;
    while let Some((head, tail)) = current.rsplit_once('.') {
        if head.is_empty() || !QUALITY_TOKENS.contains(&tail) {
            break;
        }
        current = head.to_owned();
        prefixes.push(current.clone());
    }
    prefixes
}

/// Match a lowercased subtitle file stem against the media prefix candidates.
/// Returns `(language, forced)` when the remainder is empty (unsuffixed) or
/// consists solely of language / flag tokens.
fn match_subtitle_stem(stem_lower: &str, prefixes: &[String]) -> Option<(Option<String>, bool)> {
    for prefix in prefixes {
        let rest = if stem_lower == prefix.as_str() {
            Some("")
        } else {
            match stem_lower.strip_prefix(prefix.as_str()) {
                Some(tail) => tail.strip_prefix('.').filter(|after| !after.is_empty()),
                None => None,
            }
        };
        let Some(rest) = rest else {
            continue;
        };
        if rest.is_empty() {
            return Some((None, false));
        }
        let mut language: Option<String> = None;
        let mut is_forced = false;
        let mut matched = true;
        for token in rest.split('.') {
            if token.is_empty() {
                matched = false;
                break;
            }
            if token == "forced" {
                is_forced = true;
                continue;
            }
            if matches!(token, "default" | "sd" | "hd" | "cc") {
                continue;
            }
            if language.is_none()
                && let Some(code) = language_code(token)
            {
                language = Some(code);
                continue;
            }
            matched = false;
            break;
        }
        if matched {
            return Some((language, is_forced));
        }
    }
    None
}

/// Interpret a filename token as a language code (`en`, `eng`, `pt-br`,
/// `english`, ...). Quality tokens and arbitrary words are rejected.
fn language_code(token: &str) -> Option<String> {
    const NAMES: [(&str, &str); 14] = [
        ("english", "en"),
        ("japanese", "ja"),
        ("spanish", "es"),
        ("french", "fr"),
        ("german", "de"),
        ("italian", "it"),
        ("portuguese", "pt"),
        ("russian", "ru"),
        ("korean", "ko"),
        ("chinese", "zh"),
        ("arabic", "ar"),
        ("dutch", "nl"),
        ("swedish", "sv"),
        ("polish", "pl"),
    ];
    let lower = token.to_ascii_lowercase();
    if let Some((_, code)) = NAMES.iter().find(|(name, _)| *name == lower) {
        return Some((*code).to_owned());
    }
    let mut parts = lower.split('-');
    let base = parts.next()?;
    if !(2..=3).contains(&base.len()) || !base.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }
    let mut normalized = base.to_owned();
    for part in parts {
        if part.is_empty()
            || part.len() > 4
            || !part.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return None;
        }
        normalized.push('-');
        normalized.push_str(part);
    }
    Some(normalized)
}
