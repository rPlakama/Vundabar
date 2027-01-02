//! Local `.lrc` sidecar lyrics lookup for Listen tracks.
//!
//! Strictly read-only and confined inside the owning library root. Checks:
//! 1. `<audio_stem>.lrc` (case-insensitive) in the track's album directory
//! 2. `<track_title>.lrc` (case-insensitive) in the track's album directory
//!
//! Returns raw synced text plus timestamp-stripped plain lyrics.

use std::path::{Path, PathBuf};

/// Maximum sidecar `.lrc` payload size read into memory (1 MiB).
const MAX_LRC_BYTES: u64 = 1024 * 1024;

/// Parsed local `.lrc` contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalLyrics {
    pub synced_lyrics: Option<String>,
    pub plain_lyrics: Option<String>,
}

/// Strip leading `[mm:ss]`, `[mm:ss.xx]`, `[mm:ss.xxx]` timestamps and LRC
/// metadata tags (`[ar:...]`, `[ti:...]`, etc.) to derive readable plain text.
pub(crate) fn parse_lrc(raw: &str) -> LocalLyrics {
    let mut synced_lines = Vec::new();
    let mut plain_lines = Vec::new();
    let mut has_timestamp = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            plain_lines.push(String::new());
            continue;
        }
        // Skip recognized LRC metadata tags like [ar:Artist], [ti:Title], [offset:0]
        // while preserving lyric cues like [Intro: Guitar].
        let is_meta = trimmed.starts_with('[')
            && trimmed.ends_with(']')
            && trimmed[1..trimmed.len() - 1]
                .split_once(':')
                .is_some_and(|(key, _)| {
                    matches!(
                        key.to_ascii_lowercase().as_str(),
                        "ar" | "ti"
                            | "al"
                            | "au"
                            | "by"
                            | "offset"
                            | "length"
                            | "re"
                            | "ve"
                            | "la"
                            | "id"
                    )
                });
        if is_meta {
            continue;
        }

        let mut rest = trimmed;
        let mut line_had_ts = false;
        while rest.starts_with('[')
            && let Some(end_idx) = rest.find(']')
        {
            let tag = &rest[1..end_idx];
            if is_lrc_timestamp(tag) {
                line_had_ts = true;
                has_timestamp = true;
                rest = &rest[end_idx + 1..];
            } else {
                break;
            }
        }
        let text = rest.trim();
        if line_had_ts {
            synced_lines.push(trimmed.to_owned());
        }
        plain_lines.push(text.to_owned());
    }

    // Trim leading/trailing blank lines from plain text.
    while plain_lines.first().is_some_and(String::is_empty) {
        plain_lines.remove(0);
    }
    while plain_lines.last().is_some_and(String::is_empty) {
        plain_lines.pop();
    }

    let plain = if plain_lines.is_empty() {
        None
    } else {
        Some(plain_lines.join("\n"))
    };
    let synced = if has_timestamp && !synced_lines.is_empty() {
        Some(synced_lines.join("\n"))
    } else {
        None
    };
    LocalLyrics {
        synced_lyrics: synced,
        plain_lyrics: plain,
    }
}

fn is_lrc_timestamp(tag: &str) -> bool {
    let Some((min, sec)) = tag.split_once(':') else {
        return false;
    };
    if min.is_empty() || !min.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let (sec_whole, sec_frac) = match sec.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (sec, None),
    };
    if sec_whole.is_empty() || !sec_whole.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    sec_frac.is_none_or(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_digit()))
}

fn find_matching_lrc(dir: &Path, preferred_stems: &[String]) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut ranked: Vec<(usize, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() || file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if ext != "lrc" {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|v| v.to_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if let Some(rank) = preferred_stems.iter().position(|p| p == &stem) {
            ranked.push((rank, path));
        }
    }
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().next().map(|(_, path)| path)
}

/// Read-only, root-confined lookup for a matching `.lrc` sidecar next to `audio_path`.
pub(crate) fn load_local_lrc(
    library_root: &Path,
    audio_path: &Path,
    track_title: &str,
) -> Option<LocalLyrics> {
    let root = std::fs::canonicalize(library_root).ok()?;
    let dir = audio_path.parent()?;
    let canon_dir = std::fs::canonicalize(dir).ok()?;
    if !canon_dir.starts_with(&root) {
        return None;
    }

    let mut stems = Vec::new();
    if let Some(audio_stem) = audio_path.file_stem().and_then(|s| s.to_str()) {
        let normalized = audio_stem.trim().to_ascii_lowercase();
        if !normalized.is_empty() {
            stems.push(normalized);
        }
    }
    let title_norm = track_title.trim().to_ascii_lowercase();
    if !title_norm.is_empty() && !stems.contains(&title_norm) {
        stems.push(title_norm);
    }
    if stems.is_empty() {
        return None;
    }

    let lrc_path = find_matching_lrc(&canon_dir, &stems)?;
    let canon_lrc = std::fs::canonicalize(&lrc_path).ok()?;
    if !canon_lrc.starts_with(&root) {
        return None;
    }
    let meta = std::fs::metadata(&canon_lrc).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_LRC_BYTES {
        return None;
    }
    let bytes = std::fs::read(&canon_lrc).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let parsed = parse_lrc(&text);
    if parsed.plain_lyrics.is_some() || parsed.synced_lyrics.is_some() {
        Some(parsed)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synced_and_strips_timestamps_for_plain() {
        let sample = "[ar:Human Zoo]\n[ti:Aphrodite]\n[Intro: Guitar]\n[00:12.50]First line\n[00:16.00]Second line\n";
        let parsed = parse_lrc(sample);
        assert_eq!(
            parsed.plain_lyrics.as_deref(),
            Some("[Intro: Guitar]\nFirst line\nSecond line")
        );
        assert_eq!(
            parsed.synced_lyrics.as_deref(),
            Some("[00:12.50]First line\n[00:16.00]Second line")
        );
    }

    #[test]
    fn loads_matching_sidecar_and_blocks_outside_root() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().join("music");
        let album = root.join("Artist/Album");
        std::fs::create_dir_all(&album).expect("mkdir");
        let audio = album.join("01 - Song.flac");
        std::fs::write(&audio, b"").expect("audio");
        std::fs::write(album.join("01 - Song.lrc"), "[00:01.00]Hello world\n").expect("lrc");

        let found = load_local_lrc(&root, &audio, "Song").expect("local lrc");
        assert_eq!(found.plain_lyrics.as_deref(), Some("Hello world"));
        assert!(found.synced_lyrics.is_some());

        // Outside root must return None.
        let other = tmp.path().join("other");
        std::fs::create_dir_all(&other).expect("other");
        assert!(load_local_lrc(&other, &audio, "Song").is_none());
    }
}
