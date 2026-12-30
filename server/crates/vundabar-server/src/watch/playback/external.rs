//! Subtitle track assembly: DB subtitle streams (embedded container tracks and
//! scanner-indexed external sibling files) plus plan-time discovery of sibling
//! `.srt/.vtt/.ass` files that are not yet in the database.
//!
//! External files persisted by the scanner keep their stored `stream_index`;
//! discovered-only siblings receive deterministic synthetic indices starting at
//! [`DISCOVERED_INDEX_BASE`], skipping any index already used by a DB row.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use parking_lot::Mutex;
use vundabar_types::WatchStreamDto;

use super::codec;
use super::language;
use super::media::StreamRow;

/// Maximum directories retained in the sibling-subtitle `read_dir` cache.
const DIR_CACHE_MAX_ENTRIES: usize = 512;
/// Maximum age of a cached `read_dir` listing before re-scanning.
const DIR_CACHE_TTL: Duration = Duration::from_secs(30);

struct DirCacheEntry {
    mtime_ns: u128,
    cached_at: Instant,
    last_used: u64,
    entries: Arc<Vec<(String, PathBuf)>>,
}

#[derive(Default)]
struct DirCache {
    clock: u64,
    entries: HashMap<PathBuf, DirCacheEntry>,
}

static DIR_CACHE: OnceLock<Mutex<DirCache>> = OnceLock::new();

fn dir_cache() -> &'static Mutex<DirCache> {
    DIR_CACHE.get_or_init(|| Mutex::new(DirCache::default()))
}

async fn dir_mtime_ns(dir: &Path) -> Option<u128> {
    let meta = tokio::fs::metadata(dir).await.ok()?;
    let modified = meta.modified().ok()?;
    modified
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_nanos())
}

async fn cached_dir_entries(parent: &Path) -> Option<Arc<Vec<(String, PathBuf)>>> {
    let mtime_ns = dir_mtime_ns(parent).await;
    if let Some(mtime) = mtime_ns {
        let now = Instant::now();
        let mut cache = dir_cache().lock();
        let next_clock = cache.clock.wrapping_add(1);
        if let Some(entry) = cache.entries.get_mut(parent)
            && entry.mtime_ns == mtime
            && now.duration_since(entry.cached_at) < DIR_CACHE_TTL
        {
            entry.last_used = next_clock;
            let hit = Arc::clone(&entry.entries);
            cache.clock = next_clock;
            return Some(hit);
        }
    }

    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    let mut dir = tokio::fs::read_dir(parent).await.ok()?;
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
    let shared = Arc::new(entries);

    if let Some(mtime) = mtime_ns {
        let now = Instant::now();
        let mut cache = dir_cache().lock();
        cache.clock = cache.clock.wrapping_add(1);
        let tick = cache.clock;
        if cache.entries.len() >= DIR_CACHE_MAX_ENTRIES && !cache.entries.contains_key(parent) {
            cache
                .entries
                .retain(|_, value| now.duration_since(value.cached_at) < DIR_CACHE_TTL);
            if cache.entries.len() >= DIR_CACHE_MAX_ENTRIES
                && let Some(lru_key) = cache
                    .entries
                    .iter()
                    .min_by_key(|(_, value)| value.last_used)
                    .map(|(key, _)| key.clone())
            {
                let _ = cache.entries.remove(&lru_key);
            }
        }
        let _ = cache.entries.insert(
            parent.to_path_buf(),
            DirCacheEntry {
                mtime_ns: mtime,
                cached_at: now,
                last_used: tick,
                entries: Arc::clone(&shared),
            },
        );
    }
    Some(shared)
}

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
            language: self.language.clone(),
            title: self.title.clone(),
            is_default: self.is_default,
            is_forced: self.is_forced,
            is_external: self.is_external,
            ..WatchStreamDto::default()
        }
    }

    /// Whether this track is image-based and would need burn-in rather than a
    /// WebVTT conversion (shared codec classification with the planner).
    #[must_use]
    pub fn requires_burn_in(&self) -> bool {
        codec::subtitle_codec_requires_burn_in(&self.codec)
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
                Some(raw) if !raw.trim().is_empty() => Some(resolve_external_path(raw)),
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

/// Resolve an external DB subtitle path without issuing per-file
/// `canonicalize` syscalls during planning. Actual reads in `subtitles.rs`
/// enforce `verify_within_library` with full canonicalization.
fn resolve_external_path(raw: &str) -> PathBuf {
    PathBuf::from(raw.trim())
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

    let Some(entries) = cached_dir_entries(parent).await else {
        return Vec::new();
    };

    let mut out: Vec<DiscoveredSubtitle> = Vec::new();
    for (name, path) in entries.iter() {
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
        out.push(DiscoveredSubtitle {
            path: path.clone(),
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
    let lower = token.to_ascii_lowercase();
    if let Some(code) = language::name_code(&lower) {
        return Some(code.to_owned());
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
