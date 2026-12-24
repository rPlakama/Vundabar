//! Read-only path safety helpers shared by scanners, format extractors,
//! artwork caches and playback: canonicalize library roots, reject traversal
//! and symlink escapes, and keep every cache/output path outside library roots.

use std::path::{Path, PathBuf};

/// Canonicalize `root` and join `relative` under it, rejecting `..`, absolute
/// components and symlink escapes. Returns `None` when the resolved path would
/// escape the root or does not exist.
#[must_use]
pub fn safe_join_within(root: &Path, relative: &str) -> Option<PathBuf> {
    let canonical_root = std::fs::canonicalize(root).ok()?;
    let relative_path = Path::new(relative);
    if relative_path.is_absolute()
        || relative_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    let candidate = canonical_root.join(relative_path);
    let canonical = std::fs::canonicalize(&candidate).ok()?;
    if canonical.starts_with(&canonical_root) {
        Some(canonical)
    } else {
        None
    }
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
        let _ = std::fs::remove_dir_all(&root);
    }
}
