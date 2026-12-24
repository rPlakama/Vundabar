//! Deterministic Films / Series / Anime path & filename parser.
//!
//! The parser is regex-free and pure: it never touches the filesystem. It
//! classifies a path relative to the library root as a film or an episode and
//! extracts the series title, season/episode numbers (incl. multi-episode
//! files), episode title, year, release label (`1080p`), release group, and
//! the directory layout (`media_dir`, `series_dir`, `season_dir`).
//!
//! Supported episode markers (first match wins in this order):
//!
//! 1. `S01E02` / `s1e2` / `S01.E02` / `S01E02E03` / `S01E02-E03` / `S01E02-03`
//! 2. `1x02`
//! 3. `Episode 5` / `Ep. 5` / `Ep05` / `E05`
//! 4. Anime absolute numbering: `Title - 05`, `Title - 05v2`
//!
//! Release-tag cleanup strips `1080p`, `REPACK`, `WEB-DL`, `x265`, `AAC2.0`,
//! `DUAL`, bracket groups (`[Group]`, `[ABCD1234]`) and `-GROUP` suffixes.

mod clean;
mod markers;

pub use clean::{CleanText, clean_title_text};
pub use markers::{EpisodeMarker, parse_episode_marker};

use std::path::Path;


/// Video extensions recognised by Watch discovery (lowercase, without dot).
const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "mov", "webm", "avi", "ts", "m2ts", "mts", "wmv", "flv", "ogv", "mpg",
    "mpeg", "3gp",
];
/// Subtitle sidecar extensions recognised for external tracks.
const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "vtt", "ass", "ssa", "sub"];

/// Whether `ext` (with or without a leading dot, any case) is a video container.
#[must_use]
pub fn is_video_extension(ext: &str) -> bool {
    let lower = ext.trim_start_matches('.').to_ascii_lowercase();
    VIDEO_EXTENSIONS.contains(&lower.as_str())
}

/// Whether `ext` is a sidecar subtitle format.
#[must_use]
pub fn is_subtitle_extension(ext: &str) -> bool {
    let lower = ext.trim_start_matches('.').to_ascii_lowercase();
    SUBTITLE_EXTENSIONS.contains(&lower.as_str())
}

/// Whether `ext` is an NFO metadata sidecar.
#[must_use]
pub fn is_nfo_extension(ext: &str) -> bool {
    ext.trim_start_matches('.').eq_ignore_ascii_case("nfo")
}

/// What a discovered video file maps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsedKind {
    Film,
    Episode,
}

/// One parsed media path relative to the library root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEntry {
    pub kind: ParsedKind,
    /// Film title, or the episode title extracted from the filename. Empty when
    /// the filename carries no distinct episode title (callers fall back to
    /// `Episode N`).
    pub title: String,
    pub series_title: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    /// Last episode number for multi-episode files (`S01E01E02` → `Some(2)`).
    pub episode_end: Option<i32>,
    pub year: Option<i32>,
    /// Release label captured from the filename (e.g. `1080p`).
    pub label: Option<String>,
    pub release_group: Option<String>,
    /// Directory containing the media file, relative to the root (`/`-joined;
    /// empty for files directly in the root).
    pub media_dir: String,
    /// Series directory for episodes that live in a dedicated show folder.
    pub series_dir: Option<String>,
    /// Season directory when the file sits inside a `Season NN` folder.
    pub season_dir: Option<String>,
}

/// An episode marker found inside a filename stem (byte offsets into the stem).

#[must_use]
pub fn parse_season_dir(name: &str) -> Option<i32> {
    let trimmed = name.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return None;
    }
    if matches!(trimmed.as_str(), "specials" | "special" | "ova" | "ovas" | "extras") {
        return Some(0);
    }
    if let Some(rest) = trimmed.strip_prefix("season") {
        let rest = rest.trim_start_matches([' ', '.', '_', '-']);
        return leading_number(rest);
    }
    if let Some(rest) = trimmed.strip_prefix('s')
        && rest.len() <= 2
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return rest.parse::<i32>().ok();
    }
    None
}

fn leading_number(text: &str) -> Option<i32> {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<i32>().ok()
}

/// Normalize a title for fuzzy equality checks (lowercase alphanumerics only).
#[must_use]
pub fn normalize_for_compare(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Deterministic sort key: lowercase, leading English article stripped,
/// punctuation collapsed to single spaces, apostrophes dropped.
#[must_use]
pub fn sort_title(title: &str) -> String {
    let lower = title.trim().to_lowercase();
    let mut stripped = lower.as_str();
    for article in ["the ", "a ", "an "] {
        if let Some(rest) = stripped.strip_prefix(article) {
            stripped = rest;
            break;
        }
    }
    let mut out = String::with_capacity(stripped.len());
    let mut pending_space = false;
    for ch in stripped.chars() {
        if ch == '\'' || ch == '\u{2019}' {
            continue;
        }
        if ch.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            out.extend(ch.to_lowercase());
            pending_space = false;
        } else {
            pending_space = true;
        }
    }
    out
}

/// Parse a path relative to a Watch library root into a [`ParsedEntry`].
#[must_use]
pub fn parse_watch_path(relative: &Path) -> ParsedEntry {
    let mut components: Vec<String> = Vec::new();
    for component in relative.components() {
        if let std::path::Component::Normal(part) = component {
            components.push(part.to_string_lossy().into_owned());
        }
    }
    let Some(file_name) = components.pop() else {
        return ParsedEntry {
            kind: ParsedKind::Film,
            title: String::new(),
            series_title: None,
            season_number: None,
            episode_number: None,
            episode_end: None,
            year: None,
            label: None,
            release_group: None,
            media_dir: String::new(),
            series_dir: None,
            season_dir: None,
        };
    };
    let stem = Path::new(&file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name.as_str())
        .to_owned();
    let media_dir = components.join("/");
    let parent_name = components.last().cloned();

    if let Some(marker) = parse_episode_marker(&stem) {
        return parse_episode(&stem, &components, media_dir, marker);
    }

    // Film: title from the filename, falling back to the containing folder.
    let stem_clean = clean_title_text(&stem);
    let dir_clean = parent_name
        .as_deref()
        .map(clean_title_text)
        .unwrap_or_default();
    let generic_stem = matches!(
        stem_clean.title.to_ascii_lowercase().as_str(),
        "" | "movie" | "video" | "film" | "main" | "index" | "untitled"
    );
    let title = if !generic_stem && !stem_clean.title.is_empty() {
        stem_clean.title.clone()
    } else if !dir_clean.title.is_empty() {
        dir_clean.title.clone()
    } else {
        fallback_title(&stem)
    };
    let year = stem_clean.year.or(dir_clean.year);
    ParsedEntry {
        kind: ParsedKind::Film,
        title,
        series_title: None,
        season_number: None,
        episode_number: None,
        episode_end: None,
        year,
        label: stem_clean.label.or(dir_clean.label),
        release_group: stem_clean.release_group.or(dir_clean.release_group),
        media_dir,
        series_dir: None,
        season_dir: None,
    }
}

fn parse_episode(
    stem: &str,
    dirs: &[String],
    media_dir: String,
    marker: EpisodeMarker,
) -> ParsedEntry {
    let prefix_raw = stem.get(..marker.start).unwrap_or("");
    let suffix_raw = stem.get(marker.end..).unwrap_or("");
    let prefix_clean = clean_title_text(prefix_raw);
    let suffix_clean = clean_title_text(suffix_raw);
    let prefix_title = prefix_clean.title.trim().to_owned();
    let prefix_norm = normalize_for_compare(&prefix_title);

    // Season folder detection: `.../Show/Season 01/episode.mkv`.
    let season_from_dir = dirs.last().and_then(|name| parse_season_dir(name));
    let (season_dir, dir_series, dir_title, dir_year) = if season_from_dir.is_some() {
        let season_dir = Some(media_dir.clone());
        if dirs.len() >= 2 {
            let series_dir = dirs[..dirs.len() - 1].join("/");
            let dir_clean = clean_title_text(&dirs[dirs.len() - 2]);
            (season_dir, Some(series_dir), Some(dir_clean.title), dir_clean.year)
        } else {
            (season_dir, None, None, None)
        }
    } else {
        let dir_clean = dirs
            .last()
            .map(|name| clean_title_text(name))
            .unwrap_or_default();
        let title = (!dir_clean.title.is_empty()).then_some(dir_clean.title);
        let year = dir_clean.year;
        let series_dir = (!media_dir.is_empty()).then(|| media_dir.clone());
        (None, series_dir, title, year)
    };

    // Decide whether the parent folder is the show folder or a category folder
    // (`Anime/Show - 05.mkv` keeps `Show` from the filename).
    let (series_title, series_dir) = if season_from_dir.is_some() {
        let title = dir_title
            .filter(|t| !t.is_empty())
            .or_else(|| (!prefix_title.is_empty()).then(|| prefix_title.clone()))
            .unwrap_or_else(|| "Unknown Series".to_owned());
        (title, dir_series)
    } else if let Some(dir_title) = dir_title.filter(|t| !t.is_empty()) {
        let dir_norm = normalize_for_compare(&dir_title);
        if prefix_norm.is_empty() || prefix_norm == dir_norm {
            (dir_title, dir_series)
        } else {
            (prefix_title.clone(), None)
        }
    } else {
        let title = if prefix_title.is_empty() {
            "Unknown Series".to_owned()
        } else {
            prefix_title.clone()
        };
        (title, dir_series)
    };

    let series_norm = normalize_for_compare(&series_title);
    let suffix_title = suffix_clean.title.trim().to_owned();
    let title = if !suffix_title.is_empty() {
        suffix_title
    } else if !prefix_norm.is_empty() && prefix_norm != series_norm {
        prefix_title
    } else {
        String::new()
    };

    let season_number = season_from_dir.or(marker.season).unwrap_or(1);
    let year = suffix_clean.year.or(prefix_clean.year).or(dir_year);
    ParsedEntry {
        kind: ParsedKind::Episode,
        title,
        series_title: Some(series_title),
        season_number: Some(season_number),
        episode_number: Some(marker.episode),
        episode_end: marker.episode_end,
        year,
        label: suffix_clean.label.or(prefix_clean.label),
        release_group: suffix_clean.release_group.or(prefix_clean.release_group),
        media_dir,
        series_dir,
        season_dir,
    }
}

fn fallback_title(stem: &str) -> String {
    let replaced: String = stem
        .chars()
        .map(|c| if c == '.' || c == '_' { ' ' } else { c })
        .collect();
    let collapsed = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        "Untitled".to_owned()
    } else {
        collapsed
    }
}

/// Find the episode marker in a filename stem (first applicable pattern).

#[cfg(test)]
#[path = "naming_tests.rs"]
mod tests;
