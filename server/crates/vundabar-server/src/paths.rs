//! Read-only path safety helpers shared by scanners, format extractors,
//! artwork caches and playback: canonicalize library roots, reject traversal
//! and symlink escapes, and keep every cache/output path outside library roots.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use dashmap::DashMap;

const LIBRARY_ROOT_CACHE_MAX_ENTRIES: usize = 256;

static LIBRARY_ROOT_CACHE: OnceLock<DashMap<i64, (String, PathBuf)>> = OnceLock::new();

fn library_root_cache() -> &'static DashMap<i64, (String, PathBuf)> {
    LIBRARY_ROOT_CACHE.get_or_init(DashMap::new)
}

/// Canonicalize `candidate` (relative to `root` or absolute) and ensure it
/// resolves inside canonicalized `root`, rejecting `..` traversal on relative
/// inputs and symlink escapes. Returns `None` when the path does not exist or
/// escapes `root`.
#[must_use]
pub fn canonical_within(root: &Path, candidate: &Path) -> Option<PathBuf> {
    let canonical_root = std::fs::canonicalize(root).ok()?;
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        if candidate
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return None;
        }
        canonical_root.join(candidate)
    };
    let canonical = std::fs::canonicalize(&joined).ok()?;
    if canonical.starts_with(&canonical_root) {
        Some(canonical)
    } else {
        None
    }
}

/// Canonicalize `candidate` inside `root` via [`canonical_within`] and remove
/// the resolved file. Returns `true` only when the resolved file existed inside
/// `root` and was removed; missing paths, `..` traversal, and symlink escapes
/// return `false` without touching files outside `root`.
#[must_use]
pub fn remove_file_within(root: &Path, candidate: &Path) -> bool {
    let Some(resolved) = canonical_within(root, candidate) else {
        return false;
    };
    std::fs::remove_file(&resolved).is_ok()
}

/// Return the canonicalized root path for `library_id`, cached in a bounded
/// map and refreshed whenever `raw_root` changes.
#[must_use]
pub fn canonical_library_root(library_id: i64, raw_root: &str) -> Option<PathBuf> {
    let cache = library_root_cache();
    if let Some(entry) = cache.get(&library_id)
        && entry.0 == raw_root
    {
        return Some(entry.1.clone());
    }
    let canonical = std::fs::canonicalize(Path::new(raw_root)).ok()?;
    if cache.len() >= LIBRARY_ROOT_CACHE_MAX_ENTRIES && !cache.contains_key(&library_id) {
        let evict_key = cache.iter().next().map(|entry| *entry.key());
        if let Some(first_key) = evict_key {
            let _ = cache.remove(&first_key);
        }
    }
    let _ = cache.insert(library_id, (raw_root.to_owned(), canonical.clone()));
    Some(canonical)
}

/// Invalidate the cached canonical root path for `library_id`.
pub fn invalidate_library_root(library_id: i64) {
    if let Some(cache) = LIBRARY_ROOT_CACHE.get() {
        let _ = cache.remove(&library_id);
    }
}

/// Canonicalize `root` and join `relative` under it, rejecting `..`, absolute
/// components and symlink escapes. Returns `None` when the resolved path would
/// escape the root or does not exist.
#[must_use]
pub fn safe_join_within(root: &Path, relative: &str) -> Option<PathBuf> {
    let relative_path = Path::new(relative);
    if relative_path.is_absolute() {
        return None;
    }
    canonical_within(root, relative_path)
}

/// Whether `candidate` (after canonicalization when it exists) is inside
/// `root` (canonicalized). Used to assert caches never land in a media root.
#[must_use]
pub fn path_within(root: &Path, candidate: &Path) -> bool {
    let Ok(canonical_root) = std::fs::canonicalize(root) else {
        return false;
    };
    let resolved = std::fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf());
    resolved.starts_with(&canonical_root)
}

/// Validate a candidate library root: absolute, exists, readable directory.
/// Returns a machine-readable error code + message on failure.
pub fn validate_library_root(raw: &str) -> Result<PathBuf, (&'static str, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(("empty_path", "root_path must not be empty".to_owned()));
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return Err((
            "not_absolute",
            "root_path must be an absolute path".to_owned(),
        ));
    }
    let meta = match std::fs::metadata(&path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err((
                "not_found",
                format!("root_path does not exist: {}", path.display()),
            ));
        }
        Err(err) => {
            return Err((
                "not_accessible",
                format!("root_path is not accessible: {err}"),
            ));
        }
    };
    if !meta.is_dir() {
        return Err((
            "not_a_directory",
            format!("root_path is not a directory: {}", path.display()),
        ));
    }
    if let Err(err) = std::fs::read_dir(&path) {
        return Err(("not_readable", format!("root_path is not readable: {err}")));
    }
    Ok(std::fs::canonicalize(&path).unwrap_or(path))
}

/// Human-readable file-size helper for admin overviews.
#[must_use]
pub fn dir_size_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vundabar-paths-test-{tag}-{}-{}",
            std::process::id(),
            crate::db::now_ms()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn safe_join_rejects_traversal_and_symlink_escape() {
        let root = temp_dir("join");
        let inner = root.join("sub");
        let _ = std::fs::create_dir_all(&inner);
        let _ = std::fs::write(inner.join("page.png"), b"png");
        let joined = safe_join_within(&root, "sub/page.png");
        assert!(joined.is_some());
        assert!(safe_join_within(&root, "../outside.png").is_none());
        assert!(safe_join_within(&root, "/etc/passwd").is_none());
        assert!(safe_join_within(&root, "missing.png").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn validate_library_root_reports_codes() {
        let root = temp_dir("validate");
        let file = root.join("file.txt");
        let _ = std::fs::write(&file, b"x");
        assert!(validate_library_root(&root.to_string_lossy()).is_ok());
        assert_eq!(
            validate_library_root("relative/path").err().map(|e| e.0),
            Some("not_absolute")
        );
        assert_eq!(
            validate_library_root(&file.to_string_lossy())
                .err()
                .map(|e| e.0),
            Some("not_a_directory")
        );
        assert_eq!(
            validate_library_root("/definitely/missing/vundabar-root")
                .err()
                .map(|e| e.0),
            Some("not_found")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn path_within_checks_prefix() {
        let root = temp_dir("within");
        let inner = root.join("a");
        let _ = std::fs::create_dir_all(&inner);
        assert!(path_within(&root, &inner));
        assert!(!path_within(&root, Path::new("/etc")));
        assert!(canonical_within(&root, Path::new("a")).is_some());
        assert!(canonical_within(&root, &inner).is_some());
        assert!(canonical_within(&root, Path::new("../outside")).is_none());
        assert!(canonical_within(&root, Path::new("/etc")).is_none());
        let raw = root.to_string_lossy().into_owned();
        let cached = canonical_library_root(9_999_001, &raw);
        assert!(cached.is_some());
        invalidate_library_root(9_999_001);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_file_within_blocks_traversal_and_symlink_escape() {
        let base = temp_dir("rm-within");
        let root = base.join("root");
        let outside = base.join("outside");
        assert!(std::fs::create_dir_all(&root).is_ok());
        assert!(std::fs::create_dir_all(&outside).is_ok());

        let inside_file = root.join("stale.png");
        let outside_file = outside.join("keep.png");
        assert!(std::fs::write(&inside_file, b"stale").is_ok());
        assert!(std::fs::write(&outside_file, b"keep").is_ok());

        // Legitimate file inside root is removed.
        assert!(remove_file_within(&root, &inside_file));
        assert!(!inside_file.exists());
        assert!(!remove_file_within(&root, &inside_file));

        // Relative and absolute `..` traversal cannot remove outside file.
        assert!(!remove_file_within(&root, Path::new("../outside/keep.png")));
        assert!(!remove_file_within(
            &root,
            &root.join("../outside/keep.png")
        ));
        assert!(outside_file.exists());

        // Symlink inside root pointing outside root cannot delete target.
        let escape_link = root.join("escape.png");
        assert!(std::os::unix::fs::symlink(&outside_file, &escape_link).is_ok());
        assert!(!remove_file_within(&root, &escape_link));
        assert!(outside_file.exists());

        let _ = std::fs::remove_dir_all(&base);
    }
}
