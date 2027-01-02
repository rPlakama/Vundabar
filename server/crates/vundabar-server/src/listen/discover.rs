//! Listen scanner filesystem discovery: walk a library root read-only, skip
//! hidden/system directories, symlinks and non-audio files, and stat the
//! candidates in batch for the incremental stat-gate.
//!
//! Only containers the native audio probe can parse are discovered:
//! FLAC (`flac`), WAV (`wav`), MP3 (`mp3`) and Ogg (`ogg`/`oga`/`opus`).
//! Other audio extensions (`m4a`, `aac`, `wv`, `ape`, `aiff`, `dsf`, `dff`) are
//! ignored by discovery until `vundabar-probe` grows support for them.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use vundabar_probe::statx_batch;
use walkdir::WalkDir;

use crate::error::{AppError, AppResult};

/// Maximum audio files returned by one discovery pass (runaway-mount guard).
pub const MAX_DISCOVERED_AUDIO_FILES: usize = 200_000;

/// Audio extensions handled by the native probe.
const AUDIO_EXTENSIONS: &[&str] = &["flac", "wav", "mp3", "ogg", "oga", "opus"];

/// Whether `path` has a probe-supported audio extension (case-insensitive).
#[must_use]
pub fn is_audio_extension(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase)
        .is_some_and(|ext| AUDIO_EXTENSIONS.contains(&ext.as_str()))
}

/// One discovered audio file (canonical path inside the library root).
#[derive(Debug, Clone)]
pub struct DiscoveredAudio {
    pub abs_path: PathBuf,
    /// Canonical absolute path string (also `listen_audio_files.fs_path`).
    pub abs_key: String,
    /// Path relative to the library root, `/`-separated.
    pub rel_key: String,
    pub size: i64,
    pub mtime_ns: i64,
    pub inode: i64,
}

fn skip_entry_name(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    if name.starts_with('.') {
        return true;
    }
    matches!(
        name,
        "@eaDir" | "#recycle" | "lost+found" | "System Volume Information" | "@Recycle"
    )
}

/// Walk `root` for supported audio files. Returns `(canonical_root, files, errors)`.
///
/// * Hidden/system entries and symlinks are skipped (symlinks are never
///   followed, so no path can escape the root).
/// * Every accepted path stays under the canonical root; a missing or
///   unreadable root is an error so callers never prune on a vanished mount.
pub fn discover_audio(root: &Path) -> AppResult<(PathBuf, Vec<DiscoveredAudio>, u64)> {
    let canonical_root = std::fs::canonicalize(root)
        .map_err(|_| AppError::bad_request("library root is not accessible"))?;
    let top_entries = std::fs::read_dir(&canonical_root)
        .map_err(|_| AppError::bad_request("library root is not readable"))?;

    let mut top_dirs: Vec<PathBuf> = Vec::new();
    let mut top_files: Vec<PathBuf> = Vec::new();
    let mut errors = 0u64;
    for entry in top_entries {
        let Ok(entry) = entry else {
            errors = errors.saturating_add(1);
            continue;
        };
        if skip_entry_name(&entry.file_name()) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            errors = errors.saturating_add(1);
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            top_dirs.push(path);
        } else if file_type.is_file() && is_audio_extension(&path) {
            top_files.push(path);
        }
    }

    let walked: Vec<(Vec<PathBuf>, u64)> = top_dirs
        .par_iter()
        .map(|dir| {
            let mut paths = Vec::new();
            let mut local_errors = 0u64;
            let walker = WalkDir::new(dir)
                .follow_links(false)
                .into_iter()
                .filter_entry(|entry| entry.depth() == 0 || !skip_entry_name(entry.file_name()));
            for entry in walker {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(_) => {
                        local_errors = local_errors.saturating_add(1);
                        continue;
                    }
                };
                if entry.file_type().is_file() && is_audio_extension(entry.path()) {
                    paths.push(entry.path().to_path_buf());
                }
            }
            (paths, local_errors)
        })
        .collect();

    let mut candidates = top_files;
    for (paths, local_errors) in walked {
        errors = errors.saturating_add(local_errors);
        candidates.extend(paths);
    }
    if candidates.len() > MAX_DISCOVERED_AUDIO_FILES {
        tracing::warn!(
            limit = MAX_DISCOVERED_AUDIO_FILES,
            "listen discovery hit the file cap; remaining files ignored"
        );
        candidates.truncate(MAX_DISCOVERED_AUDIO_FILES);
    }

    let path_refs: Vec<&Path> = candidates.iter().map(PathBuf::as_path).collect();
    let stats = statx_batch(&path_refs);
    let mut files: Vec<DiscoveredAudio> = Vec::with_capacity(candidates.len());
    for (abs_path, stat_result) in candidates.into_iter().zip(stats) {
        let Ok(meta) = stat_result else {
            errors = errors.saturating_add(1);
            continue;
        };
        if !meta.is_regular || !abs_path.starts_with(&canonical_root) {
            continue;
        }
        let Ok(rel) = abs_path.strip_prefix(&canonical_root) else {
            continue;
        };
        let rel_key = rel.to_string_lossy().replace('\\', "/");
        let abs_key = abs_path.to_string_lossy().into_owned();
        files.push(DiscoveredAudio {
            abs_path,
            abs_key,
            rel_key,
            size: meta.size,
            mtime_ns: meta.mtime_ns,
            inode: meta.inode,
        });
    }
    files.sort_by(|a, b| a.rel_key.cmp(&b.rel_key));
    Ok((canonical_root, files, errors))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_skips_hidden_symlinks_and_non_audio() {
        let temp = match tempfile::tempdir() {
            Ok(temp) => temp,
            Err(_) => return,
        };
        let root = temp.path().join("music");
        let _ = std::fs::create_dir_all(root.join("Artist/Album"));
        let _ = std::fs::create_dir_all(root.join(".hidden"));
        let _ = std::fs::write(root.join("Artist/Album/01.flac"), b"flac");
        let _ = std::fs::write(root.join("Artist/Album/cover.jpg"), b"jpg");
        let _ = std::fs::write(root.join("Artist/Album/notes.txt"), b"txt");
        let _ = std::fs::write(root.join(".hidden/secret.mp3"), b"mp3");
        let _ = std::fs::write(root.join("root-song.MP3"), b"mp3");
        let outside = temp.path().join("outside.flac");
        let _ = std::fs::write(&outside, b"flac");
        let _ = std::os::unix::fs::symlink(&outside, root.join("escape.flac"));
        let _ = std::os::unix::fs::symlink(root.join("Artist"), root.join("linked-artist"));

        let Ok((canonical, files, errors)) = discover_audio(&root) else {
            return;
        };
        assert_eq!(errors, 0);
        assert_eq!(canonical, std::fs::canonicalize(&root).unwrap_or_default());
        let rels: Vec<&str> = files.iter().map(|file| file.rel_key.as_str()).collect();
        assert_eq!(rels, vec!["Artist/Album/01.flac", "root-song.MP3"]);
        assert!(
            files
                .iter()
                .all(|file| file.abs_path.starts_with(&canonical))
        );
        assert!(files.iter().all(|file| file.size > 0));
    }

    #[test]
    fn missing_root_is_an_error() {
        let missing = std::env::temp_dir().join("vundabar-listen-no-such-root");
        assert!(discover_audio(&missing).is_err());
    }

    #[test]
    fn extension_check_is_case_insensitive_and_probe_bounded() {
        assert!(is_audio_extension(Path::new("a.FLAC")));
        assert!(is_audio_extension(Path::new("a.opus")));
        assert!(!is_audio_extension(Path::new("a.m4a")));
        assert!(!is_audio_extension(Path::new("a.jpg")));
    }
}
