//! Read scanner discovery: walk a library root, skip hidden/cache directories,
//! classify files by extension + magic bytes, reject symlink escapes and stat
//! each supported file for the `(fs_size, fs_mtime_ns)` stat-gate.
//!
//! The walk is strictly read-only and synchronous — the scanner runs it inside
//! `spawn_blocking`. Unsupported extensions (images, NFOs, `.DS_Store`, ...)
//! are ignored; files with a known extension whose magic does not match are
//! returned in `rejected` so the scanner counts them as per-file errors instead
//! of failing the scan.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use vundabar_types::ReadFormat;

use crate::error::{AppError, AppResult};

/// One supported, stat-gated file discovered under a library root.
#[derive(Debug, Clone)]
pub struct DiscoveredFile {
    /// Canonical absolute file path (inside the canonical library root).
    pub path: PathBuf,
    /// Path relative to the library root using `/` separators.
    pub relative: String,
    /// Classified format (extension + magic verified).
    pub format: ReadFormat,
    /// File size in bytes.
    pub size: i64,
    /// Modification time in nanoseconds since the Unix epoch.
    pub mtime_ns: i64,
    /// Filename stem (fallback work/chapter title).
    pub stem: String,
    /// Cleaned folder-derived series title: the first non-container directory
    /// component under the root (`Test Manga/Vol. 1 Ch. 1.cbz` → `Test Manga`,
    /// `mangas/mangas/Series/vol.cbz` → `Series`); `None` for files directly
    /// in the root (standalone works). The scanner may replace this with a
    /// declared-metadata majority for the folder.
    pub series_title: Option<String>,
    /// Raw series-folder component (`mangas/mangas/Series/vol.cbz` → `Series`);
    /// used to group works for the folder-majority vote.
    pub series_folder: Option<String>,
}

/// Discovery result: valid files in deterministic path order plus files that
/// had a known extension but invalid magic/contents.
#[derive(Debug, Default)]
pub struct Discovery {
    pub files: Vec<DiscoveredFile>,
    pub rejected: Vec<String>,
}

const HIDDEN_DIR_NAMES: &[&str] = &["__macosx", "@eadir", "#recycle", "$recycle.bin"];

fn is_hidden_component(component: &str) -> bool {
    if component.is_empty() || component.starts_with('.') {
        return true;
    }
    let lower = component.to_ascii_lowercase();
    HIDDEN_DIR_NAMES.contains(&lower.as_str())
}

/// Map a file extension (lowercase) to a candidate format; `None` for files
/// that are not Read work formats (silently ignored).
#[must_use]
pub fn format_for_extension(extension: &str) -> Option<ReadFormat> {
    let lower = extension.to_ascii_lowercase();
    Some(match lower.as_str() {
        "cbz" => ReadFormat::Cbz,
        "cbr" => ReadFormat::Cbr,
        "cb7" => ReadFormat::Cb7,
        "pdf" => ReadFormat::Pdf,
        "djvu" | "djv" => ReadFormat::Djvu,
        "epub" => ReadFormat::Epub,
        "fb2" => ReadFormat::Fb2,
        "mobi" | "azw" | "azw3" | "prc" => ReadFormat::Mobi,
        "html" | "htm" | "xhtml" => ReadFormat::Html,
        "txt" | "text" => ReadFormat::Txt,
        "docx" => ReadFormat::Docx,
        "rtf" => ReadFormat::Rtf,
        _ => return None,
    })
}

fn head_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;

    let mut file = std::fs::File::open(path)?;
    let mut buffer = vec![0u8; 1024];
    let mut filled = 0usize;
    while filled < buffer.len() {
        let read = file.read(&mut buffer[filled..])?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    buffer.truncate(filled);
    Ok(buffer)
}

/// Verify the magic bytes expected for a candidate format (extension + magic
/// classification). Returns `Ok(())` when the file looks like the format and a
/// short reason otherwise.
fn verify_magic(path: &Path, format: ReadFormat) -> Result<(), String> {
    let head = head_bytes(path).map_err(|err| format!("could not read file header: {err}"))?;
    let looks_zip = head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06");
    let looks_rar = head.starts_with(b"Rar!\x1a\x07");
    let looks_7z = head.starts_with(b"7z\xbc\xaf\x27\x1c");
    let looks_pdf = head.windows(5).any(|window| window == b"%PDF-");
    let looks_djvu = head.starts_with(b"AT&TFORM");
    let looks_mobi = head.len() >= 68 && &head[60..68] == b"BOOKMOBI";
    let head_text = String::from_utf8_lossy(&head).to_ascii_lowercase();
    let looks_fb2 = head_text.contains("<fictionbook");
    let trimmed_head = head_text.trim_start_matches('\u{feff}').trim_start();
    let looks_rtf = trimmed_head.starts_with("{\\rtf");
    let ok = match format {
        ReadFormat::Cbz | ReadFormat::Epub | ReadFormat::Docx => looks_zip,
        ReadFormat::Cbr => looks_rar,
        ReadFormat::Cb7 => looks_7z,
        ReadFormat::Pdf => looks_pdf,
        ReadFormat::Djvu => looks_djvu,
        ReadFormat::Fb2 => looks_fb2,
        ReadFormat::Mobi => looks_mobi,
        ReadFormat::Rtf => looks_rtf,
        ReadFormat::Html | ReadFormat::Txt => true,
        ReadFormat::Ao3 => false,
    };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "file content does not match its '{}' extension",
            format.as_str()
        ))
    }
}

fn unix_mtime_ns(meta: &std::fs::Metadata) -> i64 {
    let Ok(modified) = meta.modified() else {
        return 0;
    };
    match modified.duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_nanos()).unwrap_or(i64::MAX),
        Err(_) => 0,
    }
}

fn relative_string(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(relative) => relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

/// Discover and classify supported Read files under `root` (read-only).
pub fn discover(root: &Path) -> AppResult<Discovery> {
    let metadata = std::fs::metadata(root)
        .map_err(|_| AppError::not_found("library root does not exist or is not readable"))?;
    if !metadata.is_dir() {
        return Err(AppError::bad_request("library root is not a directory"));
    }
    let canonical_root = std::fs::canonicalize(root)
        .map_err(|_| AppError::not_found("library root could not be resolved"))?;
    let walker = walkdir::WalkDir::new(&canonical_root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            if entry.depth() == 0 {
                return true;
            }
            !is_hidden_component(&name)
        });

    let mut discovery = Discovery::default();
    // Canonical paths already indexed: symlink aliases inside the root resolve
    // to the same canonical target and must not create duplicate works.
    let mut seen_canonical: HashSet<PathBuf> = HashSet::new();
    for entry in walker {
        let Ok(entry) = entry else {
            continue;
        };
        if entry.depth() == 0 || entry.file_type().is_dir() {
            continue;
        }
        let Some(raw_ext) = entry.path().extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if format_for_extension(raw_ext).is_none() {
            continue;
        }
        let raw_path = entry.path().to_path_buf();
        // Follow file symlinks only when the canonical target stays inside the
        // library root; directory symlinks are never followed by walkdir.
        let canonical = match std::fs::canonicalize(&raw_path) {
            Ok(path) => path,
            Err(_) => continue,
        };
        if !canonical.starts_with(&canonical_root) || !seen_canonical.insert(canonical.clone()) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&canonical) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let relative = relative_string(&canonical_root, &canonical);
        let components: Vec<&str> = relative
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        if components.is_empty() || components.iter().any(|part| is_hidden_component(part)) {
            continue;
        }
        let file_name = components.last().copied().unwrap_or_default();
        let Some((stem_raw, extension)) = file_name.rsplit_once('.') else {
            continue;
        };
        let Some(format) = format_for_extension(extension) else {
            continue;
        };
        if let Err(reason) = verify_magic(&canonical, format) {
            discovery.rejected.push(format!("{relative}: {reason}"));
            continue;
        }
        let stem = {
            let trimmed = stem_raw.trim();
            if trimmed.is_empty() {
                "Untitled".to_owned()
            } else {
                trimmed.to_owned()
            }
        };
        let series_folder = super::fallback::series_folder_for(&relative);
        let series_title = series_folder
            .as_deref()
            .map(super::fallback::clean_folder_series)
            .filter(|title| !title.is_empty());
        discovery.files.push(DiscoveredFile {
            path: canonical,
            relative,
            format,
            size: i64::try_from(meta.len()).unwrap_or(i64::MAX),
            mtime_ns: unix_mtime_ns(&meta),
            stem,
            series_title,
            series_folder,
        });
    }
    discovery.files.sort_by(|a, b| a.relative.cmp(&b.relative));
    discovery.rejected.sort();
    Ok(discovery)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vb-discover-{tag}-{}-{}-{}",
            std::process::id(),
            crate::db::now_ms(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn extension_classification_covers_all_formats() {
        assert_eq!(format_for_extension("CBZ"), Some(ReadFormat::Cbz));
        assert_eq!(format_for_extension("cb7"), Some(ReadFormat::Cb7));
        assert_eq!(format_for_extension("djvu"), Some(ReadFormat::Djvu));
        assert_eq!(format_for_extension("djv"), Some(ReadFormat::Djvu));
        assert_eq!(format_for_extension("mobi"), Some(ReadFormat::Mobi));
        assert_eq!(format_for_extension("xhtml"), Some(ReadFormat::Html));
        assert_eq!(format_for_extension("jpg"), None);
        assert_eq!(format_for_extension("nfo"), None);
    }

    #[test]
    fn discovery_skips_hidden_and_unsupported_and_rejects_bad_magic() {
        let root = temp_dir("root");
        let series = root.join("Test Manga");
        let _ = std::fs::create_dir_all(&series);
        let _ = std::fs::create_dir_all(root.join(".hidden"));
        let _ = std::fs::create_dir_all(root.join("__MACOSX"));
        let zip = b"PK\x03\x04fakezipdata";
        std::fs::write(root.join("Solo Comic.cbz"), zip).unwrap();
        std::fs::write(series.join("Vol. 1 Ch. 1.cbz"), zip).unwrap();
        std::fs::write(series.join("cover.jpg"), b"\xff\xd8\xff\xe0").unwrap();
        std::fs::write(series.join("notes.txt"), b"hello world\n").unwrap();
        std::fs::write(root.join(".hidden/secret.cbz"), zip).unwrap();
        std::fs::write(root.join("broken.cbz"), b"not a zip").unwrap();
        std::fs::write(root.join("__MACOSX/._Solo Comic.cbz"), zip).unwrap();
        let found = discover(&root).unwrap();
        let paths: Vec<&str> = found.files.iter().map(|f| f.relative.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "Solo Comic.cbz",
                "Test Manga/Vol. 1 Ch. 1.cbz",
                "Test Manga/notes.txt"
            ]
        );
        assert_eq!(found.files[0].series_title, None);
        assert_eq!(found.files[0].series_folder, None);
        assert_eq!(found.files[1].series_title.as_deref(), Some("Test Manga"));
        assert_eq!(found.files[1].series_folder.as_deref(), Some("Test Manga"));
        assert_eq!(found.files[1].stem, "Vol. 1 Ch. 1");
        assert_eq!(found.files[1].format, ReadFormat::Cbz);
        assert_eq!(found.rejected.len(), 1);
        assert!(
            found.rejected[0].contains("broken.cbz"),
            "{:?}",
            found.rejected
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn discovery_follows_symlinks_only_inside_root() {
        let root = temp_dir("links");
        let outside = temp_dir("outside");
        let outside_file = outside.join("outside.cbz");
        std::fs::write(&outside_file, b"PK\x03\x04x").unwrap();
        let inside_file = root.join("inside.cbz");
        std::fs::write(&inside_file, b"PK\x03\x04x").unwrap();
        #[cfg(unix)]
        {
            let _ = std::os::unix::fs::symlink(&inside_file, root.join("link-inside.cbz"));
            let _ = std::os::unix::fs::symlink(&outside_file, root.join("link-outside.cbz"));
        }
        let found = discover(&root).unwrap();
        let paths: Vec<&str> = found.files.iter().map(|f| f.relative.as_str()).collect();
        // Deterministic walk order sees `inside.cbz` first; the in-root symlink
        // alias resolves to the same canonical file and is deduplicated, and
        // the escaping symlink is rejected.
        assert_eq!(paths, vec!["inside.cbz"], "{paths:?}");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn missing_root_is_not_found() {
        let err = discover(Path::new("/definitely/missing/vundabar-read-root")).unwrap_err();
        assert_eq!(err.status(), axum::http::StatusCode::NOT_FOUND);
    }
}
