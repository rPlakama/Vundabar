//! Watch scanner filesystem helpers: discovery (walk the read-only root,
//! skip hidden/system dirs, symlinks and non-media files) and loading of
//! existing `watch_media_files` rows for the stat-gate.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use sqlx::Row;
use vundabar_probe::{is_video_extension, statx_batch};
use walkdir::WalkDir;

use crate::db::Db;
use crate::error::{AppError, AppResult};

/// Maximum files returned by one discovery pass (sanity guard for runaway
/// mounts; the scanner would otherwise try to probe millions of files).
pub const MAX_DISCOVERED_FILES: usize = 200_000;

/// One discovered video file (canonical path inside the library root).
#[derive(Debug, Clone)]
pub struct DiscoveredFile {
    pub abs_path: PathBuf,
    /// Canonical absolute path as a string (also `watch_media_files.fs_path`).
    pub abs_key: String,
    /// Path relative to the library root.
    pub rel_path: PathBuf,
    /// Relative path with `/` separators (display, naming parser, progress).
    pub rel_key: String,
    pub size: i64,
    pub mtime_ns: i64,
    pub inode: i64,
}

/// Existing `watch_media_files` row used for the `(size, mtime, probe_version)` stat-gate.
#[derive(Debug, Clone, Copy)]
pub struct ExistingFile {
    pub media_file_id: i64,
    pub item_id: i64,
    pub fs_size: i64,
    pub fs_mtime_ns: i64,
    pub probe_version: i32,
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

/// Walk `root` for video files. Returns `(canonical_root, files, errors)`.
///
/// * Hidden directories/files (leading `.`) and NAS/system folders are skipped.
/// * Symlinks are **never** followed or included (a symlink file or directory
///   cannot escape the root); every accepted path is canonicalized and must
///   still start with the canonical root.
/// * Non-video files (NFO, subtitles, artwork, archives) are not discovered.
/// * The root itself is readable-checked; an unreadable/missing root is an
///   error so the caller never prunes on a vanished mount.
pub fn discover_root(root: &Path) -> AppResult<(PathBuf, Vec<DiscoveredFile>, u64)> {
    let canonical_root = std::fs::canonicalize(root)
        .map_err(|_| AppError::bad_request("library root is not accessible"))?;
    let top_entries = std::fs::read_dir(&canonical_root)
        .map_err(|_| AppError::bad_request("library root is not readable"))?;

    // Partition top-level entries so subdirectories can be walked in parallel.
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
        let Ok(ft) = entry.file_type() else {
            errors = errors.saturating_add(1);
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            top_dirs.push(path);
        } else if ft.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(is_video_extension)
        {
            top_files.push(path);
        }
    }

    let walked: Vec<(Vec<PathBuf>, u64)> = top_dirs
        .par_iter()
        .map(|dir| {
            let mut local_paths = Vec::new();
            let mut local_errs = 0u64;
            let walker = WalkDir::new(dir)
                .follow_links(false)
                .into_iter()
                .filter_entry(|entry| entry.depth() == 0 || !skip_entry_name(entry.file_name()));
            for entry in walker {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(_) => {
                        local_errs = local_errs.saturating_add(1);
                        continue;
                    }
                };
                if !entry.file_type().is_file() {
                    continue;
                }
                let path = entry.path();
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(is_video_extension)
                {
                    local_paths.push(path.to_path_buf());
                }
            }
            (local_paths, local_errs)
        })
        .collect();

    let mut candidate_paths = top_files;
    for (paths, err_count) in walked {
        errors = errors.saturating_add(err_count);
        candidate_paths.extend(paths);
    }
    if candidate_paths.len() > MAX_DISCOVERED_FILES {
        tracing::warn!(
            limit = MAX_DISCOVERED_FILES,
            "watch discovery hit the file cap; remaining files ignored"
        );
        candidate_paths.truncate(MAX_DISCOVERED_FILES);
    }

    // Batch non-following `statx` via io_uring (with lstat fallback).
    let path_refs: Vec<&Path> = candidate_paths.iter().map(PathBuf::as_path).collect();
    let stats = statx_batch(&path_refs);

    let mut files: Vec<DiscoveredFile> = Vec::with_capacity(candidate_paths.len());
    for (abs_path, stat_res) in candidate_paths.into_iter().zip(stats) {
        let Ok(meta) = stat_res else {
            errors = errors.saturating_add(1);
            continue;
        };
        if !meta.is_regular || !abs_path.starts_with(&canonical_root) {
            continue;
        }
        let Ok(rel) = abs_path.strip_prefix(&canonical_root) else {
            continue;
        };
        let rel_path = rel.to_path_buf();
        let rel_key = rel.to_string_lossy().into_owned();
        let abs_key = abs_path.to_string_lossy().into_owned();
        files.push(DiscoveredFile {
            abs_path,
            abs_key,
            rel_path,
            rel_key,
            size: meta.size,
            mtime_ns: meta.mtime_ns,
            inode: meta.inode,
        });
    }
    files.sort_by(|a, b| a.rel_key.cmp(&b.rel_key));
    Ok((canonical_root, files, errors))
}

/// Load existing media-file rows for one library, keyed by canonical `fs_path`.
pub async fn load_existing(db: &Db, library_id: i64) -> AppResult<HashMap<String, ExistingFile>> {
    let rows = sqlx::query(
        "SELECT id, item_id, fs_path, fs_size, fs_mtime_ns, probe_version
         FROM watch_media_files WHERE library_id = ?1",
    )
    .bind(library_id)
    .fetch_all(db.library())
    .await?;
    let mut map = HashMap::with_capacity(rows.len());
    for row in rows {
        let fs_path: String = row.try_get("fs_path")?;
        map.insert(
            fs_path,
            ExistingFile {
                media_file_id: row.try_get("id")?,
                item_id: row.try_get("item_id")?,
                fs_size: row.try_get("fs_size")?,
                fs_mtime_ns: row.try_get("fs_mtime_ns")?,
                probe_version: row.try_get("probe_version")?,
            },
        );
    }
    Ok(map)
}

/// Load `item_id -> series_id` for every existing item in the library.
pub async fn load_item_series(db: &Db, library_id: i64) -> AppResult<HashMap<i64, Option<i64>>> {
    let rows = sqlx::query("SELECT id, series_id FROM watch_items WHERE library_id = ?1")
        .bind(library_id)
        .fetch_all(db.library())
        .await?;
    let mut map = HashMap::with_capacity(rows.len());
    for row in rows {
        map.insert(row.try_get("id")?, row.try_get("series_id")?);
    }
    Ok(map)
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_skips_hidden_symlinks_and_non_media() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("lib");
        std::fs::create_dir_all(root.join("Show/Season 01")).expect("mkdir");
        std::fs::create_dir_all(root.join(".hidden")).expect("mkdir hidden");
        std::fs::write(root.join("Show/Season 01/ep.mkv"), b"video").expect("write");
        std::fs::write(root.join("Show/Season 01/ep.nfo"), b"nfo").expect("write");
        std::fs::write(root.join("Show/Season 01/ep.srt"), b"srt").expect("write");
        std::fs::write(root.join("Show/Season 01/poster.jpg"), b"jpg").expect("write");
        std::fs::write(root.join("Show/Season 01/notes.txt"), b"txt").expect("write");
        std::fs::write(root.join(".hidden/secret.mkv"), b"video").expect("write");
        std::fs::write(root.join("root-film.mp4"), b"video").expect("write");

        // Symlink to an outside file + symlink dir inside the root: both ignored.
        let outside = temp.path().join("outside.mkv");
        std::fs::write(&outside, b"video").expect("write outside");
        std::os::unix::fs::symlink(&outside, root.join("escape.mkv")).expect("symlink");
        std::os::unix::fs::symlink(root.join("Show"), root.join("linked-show")).expect("symlink");

        let (canonical, files, errors) = discover_root(&root).expect("discover");
        assert_eq!(errors, 0);
        assert_eq!(canonical, std::fs::canonicalize(&root).expect("canonical"));
        let rels: Vec<&str> = files.iter().map(|f| f.rel_key.as_str()).collect();
        assert_eq!(rels, vec!["Show/Season 01/ep.mkv", "root-film.mp4"]);
        assert!(files.iter().all(|f| f.abs_path.starts_with(&canonical)));
        assert!(files[0].size > 0);
        assert!(files[0].mtime_ns > 0);
        assert!(files[0].inode > 0);
    }

    #[test]
    fn missing_or_unreadable_root_is_an_error() {
        let missing = std::env::temp_dir().join("vundabar-scanner-no-such-root");
        assert!(discover_root(&missing).is_err());
    }
}
