//! Byte-budget LRU eviction for flat/nested cache subdirectories (subtitles,
//! fonts). Skips `.tmp` files currently being written.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Evict oldest regular files inside `dir` (recursively) until total size is
/// at or below `budget_bytes`. Returns the number of files removed.
pub(super) fn prune_cache_dir_lru(dir: &Path, budget_bytes: u64) -> u64 {
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total_bytes = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let is_tmp = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"));
            if is_tmp {
                continue;
            }
            let size = meta.len();
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            total_bytes = total_bytes.saturating_add(size);
            files.push((path, size, mtime));
        }
    }
    if total_bytes <= budget_bytes {
        return 0;
    }
    files.sort_by_key(|(_, _, mtime)| *mtime);
    let mut removed = 0u64;
    for (path, size, _) in files {
        if total_bytes <= budget_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total_bytes = total_bytes.saturating_sub(size);
            removed = removed.saturating_add(1);
        }
    }
    removed
}
