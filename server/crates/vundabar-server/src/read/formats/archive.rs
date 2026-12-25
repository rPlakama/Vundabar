//! Fixed-page archive adapters: CBZ (`zip`), CBR (`unrar` CLI) and CB7
//! (`sevenz-rust2`).
//!
//! Listing returns the page manifest in deterministic natural order (image
//! entries only; hidden files, `__MACOSX`, `ComicInfo.xml` and non-image
//! entries are skipped). Reading a single page is random-access:
//!
//! * CBZ opens the ZIP central directory and decompresses only the requested
//!   entry (`by_index`, falling back to `by_name` if the archive changed).
//! * CBR shells out to `unrar p -inul -p- <archive> -- <entry>` and reads the
//!   requested entry from stdout. A missing `unrar` binary surfaces as
//!   [`ArchiveError::ToolMissing`] so routes can answer a typed 503.
//! * CB7 asks `sevenz-rust2` for one entry (`read_file`).
//!
//! Every function here is synchronous and must be called from
//! `spawn_blocking` (or the scanner's blocking section), never directly on the
//! Tokio runtime. Entry bytes are capped at [`MAX_PAGE_BYTES`] to bound memory.

use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use sevenz_rust2::{ArchiveReader, Password};
use vundabar_types::ReadFormat;

use super::sanitize::sniff_raster_mime;
use crate::read::series_order::natural_cmp;

/// Maximum page bytes read from an archive in one request (64 MiB).
pub const MAX_PAGE_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum `ComicInfo.xml` entry size read from an archive (16 MiB).
pub const MAX_COMIC_INFO_BYTES: u64 = 16 * 1024 * 1024;

/// One page-image entry in an archive, in natural page order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivePage {
    /// Entry name inside the archive (normalized `/` separators preserved).
    pub name: String,
    /// Position of the entry in the archive's own listing (ZIP index, RAR list
    /// order, 7z file index).
    pub archive_index: i64,
    /// Zero-based page order after natural sorting.
    pub order_idx: i64,
    /// Uncompressed size in bytes when known (`0` for RAR listings).
    pub size: i64,
    /// Compressed size when known.
    pub compressed_size: Option<i64>,
    /// CRC-32 of the uncompressed entry when known.
    pub crc: Option<i64>,
}

/// Failure modes of archive listing/extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveError {
    /// The required external CLI tool is not installed (typed 503 upstream).
    ToolMissing(&'static str),
    /// The archive is invalid, encrypted or contains no page images.
    Corrupt(String),
    /// The requested entry does not exist in the archive.
    EntryNotFound(String),
    /// A page exceeded the in-memory size budget.
    TooLarge { limit: u64 },
    /// Filesystem/process I/O failure.
    Io(String),
}

impl ArchiveError {
    /// Whether this failure is a missing external tool (serve 503, not 422).
    #[must_use]
    pub fn is_tool_missing(&self) -> bool {
        matches!(self, Self::ToolMissing(_))
    }

    /// Short safe description for scan/message contexts.
    #[must_use]
    pub fn message(&self) -> String {
        self.to_string()
    }
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ToolMissing(tool) => write!(f, "required tool '{tool}' is not available"),
            Self::Corrupt(detail) => write!(f, "{detail}"),
            Self::EntryNotFound(name) => write!(f, "archive entry not found: {name}"),
            Self::TooLarge { limit } => write!(f, "page exceeds the {limit}-byte limit"),
            Self::Io(detail) => write!(f, "archive I/O error: {detail}"),
        }
    }
}

impl std::error::Error for ArchiveError {}

const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "bmp", "avif",
];

/// Whether an archive entry name is a page image that belongs in the manifest.
/// Hidden files/directories (leading `.`), `__MACOSX`, `ComicInfo.xml` and
/// non-image entries are skipped.
#[must_use]
pub fn is_page_image_name(name: &str) -> bool {
    let normalized = name.replace('\\', "/");
    if normalized.is_empty() || normalized.ends_with('/') || normalized.starts_with('/') {
        return false;
    }
    let lower = normalized.to_ascii_lowercase();
    let components: Vec<&str> = lower.split('/').collect();
    if components.iter().any(|component| {
        component.is_empty() || component.starts_with('.') || *component == "__macosx"
    }) {
        return false;
    }
    let Some(file_name) = components.last() else {
        return false;
    };
    if *file_name == "comicinfo.xml" || *file_name == "thumbs.db" {
        return false;
    }
    let Some((_, extension)) = file_name.rsplit_once('.') else {
        return false;
    };
    IMAGE_EXTENSIONS.contains(&extension)
}

/// Sort page entries naturally and assign `order_idx`; reject archives with no
/// page images.
fn finish_pages(mut pages: Vec<ArchivePage>) -> Result<Vec<ArchivePage>, ArchiveError> {
    if pages.is_empty() {
        return Err(ArchiveError::Corrupt(
            "archive contains no page images".to_owned(),
        ));
    }
    pages.sort_by(|a, b| {
        natural_cmp(&a.name, &b.name).then_with(|| a.archive_index.cmp(&b.archive_index))
    });
    for (order, page) in pages.iter_mut().enumerate() {
        page.order_idx = i64::try_from(order).unwrap_or(i64::MAX);
    }
    Ok(pages)
}

fn io_error(context: &str, err: &std::io::Error) -> ArchiveError {
    ArchiveError::Io(format!("{context}: {err}"))
}

fn read_limited<R: Read>(reader: &mut R, limit: u64) -> Result<Vec<u8>, ArchiveError> {
    let mut buf = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|err| ArchiveError::Io(err.to_string()))?;
    if u64::try_from(buf.len()).unwrap_or(u64::MAX) > limit {
        return Err(ArchiveError::TooLarge { limit });
    }
    Ok(buf)
}

/// List the page images of a CBZ/CBR/CB7 archive in natural page order.
pub fn list_archive_pages(
    path: &Path,
    format: ReadFormat,
) -> Result<Vec<ArchivePage>, ArchiveError> {
    match format {
        ReadFormat::Cbz => list_zip(path),
        ReadFormat::Cbr => list_rar(path),
        ReadFormat::Cb7 => list_7z(path),
        other => Err(ArchiveError::Corrupt(format!(
            "format '{}' is not an archive",
            other.as_str()
        ))),
    }
}

/// Read one page image from a CBZ/CBR/CB7 archive by archive index/name.
pub fn read_archive_page(
    path: &Path,
    format: ReadFormat,
    archive_index: i64,
    entry_name: &str,
) -> Result<Vec<u8>, ArchiveError> {
    match format {
        ReadFormat::Cbz => read_zip_page(path, archive_index, entry_name),
        ReadFormat::Cbr => read_rar_page(path, entry_name),
        ReadFormat::Cb7 => read_7z_page(path, entry_name),
        other => Err(ArchiveError::Corrupt(format!(
            "format '{}' is not an archive",
            other.as_str()
        ))),
    }
}

/// Pick the `ComicInfo.xml` entry from archive member names: root-level entries
/// win, then the shallowest directory, ties broken lexicographically. This is
/// deterministic and tolerates archives that wrap the sidecar in a folder.
fn comic_info_candidate(names: impl IntoIterator<Item = String>) -> Option<String> {
    let mut best: Option<(usize, String, String)> = None;
    for raw in names {
        let normalized = raw.replace('\\', "/");
        let parts: Vec<&str> = normalized
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        let Some(last) = parts.last() else {
            continue;
        };
        if !last.eq_ignore_ascii_case("comicinfo.xml") {
            continue;
        }
        let depth = parts.len().saturating_sub(1);
        let replace = match &best {
            None => true,
            Some((best_depth, best_norm, _)) => {
                depth < *best_depth || (depth == *best_depth && normalized < *best_norm)
            }
        };
        if replace {
            best = Some((depth, normalized, raw));
        }
    }
    best.map(|(_, _, raw)| raw)
}

/// Read the raw `ComicInfo.xml` bytes from a CBZ/CBR/CB7 archive, bounded to
/// `max_bytes` (hard-capped at [`MAX_COMIC_INFO_BYTES`]). Returns `None` when
/// the entry is absent, unreadable, oversized or the archive tool is missing;
/// callers treat that as "no sidecar metadata" and fall back silently.
#[must_use]
pub fn read_comic_info_bytes(path: &Path, format: ReadFormat, max_bytes: u64) -> Option<Vec<u8>> {
    let limit = max_bytes.min(MAX_COMIC_INFO_BYTES);
    match format {
        ReadFormat::Cbz => read_zip_comic_info(path, limit),
        ReadFormat::Cbr => read_rar_comic_info(path, limit),
        ReadFormat::Cb7 => read_7z_comic_info(path, limit),
        _ => None,
    }
}

fn read_zip_comic_info(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut names = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        if let Ok(entry) = archive.by_index_raw(index)
            && let Ok(name) = entry.name()
        {
            names.push(name.into_owned());
        }
    }
    let candidate = comic_info_candidate(names)?;
    let mut entry = archive.by_name(&candidate).ok()?;
    if entry.size() > limit {
        return None;
    }
    read_limited(&mut entry, limit).ok()
}

fn read_rar_comic_info(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let archive = path_arg(path).ok()?;
    let output = run_unrar(&["lb", "-p-", archive], "list").ok()?;
    let listing = String::from_utf8_lossy(&output.stdout);
    let names: Vec<String> = listing
        .lines()
        .map(|line| line.trim_end_matches('\r').trim().to_owned())
        .filter(|name| !name.is_empty())
        .collect();
    let candidate = comic_info_candidate(names)?;
    read_rar_entry_limited(path, &candidate, limit).ok()
}

fn read_7z_comic_info(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let mut reader = ArchiveReader::open(path, Password::empty()).ok()?;
    let names: Vec<String> = reader
        .archive()
        .files
        .iter()
        .filter(|file| !file.is_directory() && file.has_stream())
        .map(|file| file.name().to_owned())
        .collect();
    let candidate = comic_info_candidate(names)?;
    if let Some(file) = reader
        .archive()
        .files
        .iter()
        .find(|file| file.name() == candidate)
        && file.size() > limit
    {
        return None;
    }
    let bytes = reader.read_file(&candidate).ok()?;
    (u64::try_from(bytes.len()).unwrap_or(u64::MAX) <= limit).then_some(bytes)
}

/// Extract one RAR member while streaming its stdout through a byte cap, so a
/// malicious/oversized sidecar cannot exhaust memory. The child is killed when
/// the cap is exceeded.
fn read_rar_entry_limited(
    path: &Path,
    entry_name: &str,
    limit: u64,
) -> Result<Vec<u8>, ArchiveError> {
    if entry_name.is_empty() || entry_name.starts_with('-') {
        return Err(ArchiveError::EntryNotFound(entry_name.to_owned()));
    }
    let archive = path_arg(path)?;
    let mut child = Command::new("unrar")
        .args(["p", "-inul", "-p-", archive, "--", entry_name])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                ArchiveError::ToolMissing("unrar")
            } else {
                io_error("run unrar", &err)
            }
        })?;
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ArchiveError::Io("unrar stdout unavailable".to_owned()));
    };
    match read_limited(&mut stdout, limit) {
        Ok(bytes) => {
            drop(stdout);
            let output = child
                .wait_with_output()
                .map_err(|err| io_error("wait unrar", &err))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(ArchiveError::Corrupt(format!(
                    "unrar extract failed: {}",
                    truncate_message(&stderr)
                )));
            }
            Ok(bytes)
        }
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(err)
        }
    }
}

fn list_zip(path: &Path) -> Result<Vec<ArchivePage>, ArchiveError> {
    let file = File::open(path).map_err(|err| io_error("open CBZ", &err))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|err| ArchiveError::Corrupt(format!("invalid CBZ archive: {err}")))?;
    let mut pages = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for index in 0..archive.len() {
        let Ok(entry) = archive.by_index_raw(index) else {
            continue;
        };
        let Ok(name) = entry.name() else {
            continue;
        };
        let name = name.into_owned();
        if !is_page_image_name(&name) || !seen.insert(name.clone()) {
            continue;
        }
        pages.push(ArchivePage {
            name,
            archive_index: i64::try_from(index).unwrap_or(i64::MAX),
            order_idx: 0,
            size: i64::try_from(entry.size()).unwrap_or(i64::MAX),
            compressed_size: Some(i64::try_from(entry.compressed_size()).unwrap_or(i64::MAX)),
            crc: Some(i64::from(entry.crc32())),
        });
    }
    finish_pages(pages)
}

fn read_zip_page(
    path: &Path,
    archive_index: i64,
    entry_name: &str,
) -> Result<Vec<u8>, ArchiveError> {
    let file = File::open(path).map_err(|err| io_error("open CBZ", &err))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|err| ArchiveError::Corrupt(format!("invalid CBZ archive: {err}")))?;
    if let Ok(index) = usize::try_from(archive_index)
        && index < archive.len()
        && let Ok(mut entry) = archive.by_index(index)
        && entry.name().ok().as_deref() == Some(entry_name)
    {
        return read_limited(&mut entry, MAX_PAGE_BYTES);
    }
    let mut entry = archive
        .by_name(entry_name)
        .map_err(|_| ArchiveError::EntryNotFound(entry_name.to_owned()))?;
    read_limited(&mut entry, MAX_PAGE_BYTES)
}

fn path_arg(path: &Path) -> Result<&str, ArchiveError> {
    path.to_str()
        .ok_or_else(|| ArchiveError::Io("archive path is not valid UTF-8".to_owned()))
}

fn truncate_message(raw: &str) -> String {
    let trimmed = raw.trim();
    let mut out: String = trimmed.chars().take(240).collect();
    if trimmed.chars().count() > 240 {
        out.push('…');
    }
    out
}

fn run_unrar(args: &[&str], what: &str) -> Result<std::process::Output, ArchiveError> {
    let output = Command::new("unrar")
        .args(args)
        .stdin(Stdio::null())
        .output();
    match output {
        Ok(output) if output.status.success() => Ok(output),
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let detail = if stderr.trim().is_empty() {
                stdout
            } else {
                stderr
            };
            Err(ArchiveError::Corrupt(format!(
                "unrar {what} failed: {}",
                truncate_message(&detail)
            )))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(ArchiveError::ToolMissing("unrar"))
        }
        Err(err) => Err(io_error("run unrar", &err)),
    }
}

fn list_rar(path: &Path) -> Result<Vec<ArchivePage>, ArchiveError> {
    let archive = path_arg(path)?;
    // `-inul` suppresses the bare listing too, so only `-p-` (no password
    // prompt) is passed; errors go to stderr and a non-zero exit is reported.
    let output = run_unrar(&["lb", "-p-", archive], "list")?;
    let listing = String::from_utf8_lossy(&output.stdout);
    let mut pages = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (index, line) in listing.lines().enumerate() {
        let name = line.trim_end_matches('\r').trim();
        if name.is_empty() || !is_page_image_name(name) || !seen.insert(name.to_owned()) {
            continue;
        }
        pages.push(ArchivePage {
            name: name.to_owned(),
            archive_index: i64::try_from(index).unwrap_or(i64::MAX),
            order_idx: 0,
            size: 0,
            compressed_size: None,
            crc: None,
        });
    }
    finish_pages(pages)
}

fn read_rar_page(path: &Path, entry_name: &str) -> Result<Vec<u8>, ArchiveError> {
    if entry_name.is_empty() || entry_name.starts_with('-') {
        return Err(ArchiveError::EntryNotFound(entry_name.to_owned()));
    }
    let archive = path_arg(path)?;
    let output = run_unrar(&["p", "-inul", "-p-", archive, "--", entry_name], "extract")?;
    if u64::try_from(output.stdout.len()).unwrap_or(u64::MAX) > MAX_PAGE_BYTES {
        return Err(ArchiveError::TooLarge {
            limit: MAX_PAGE_BYTES,
        });
    }
    Ok(output.stdout)
}

fn list_7z(path: &Path) -> Result<Vec<ArchivePage>, ArchiveError> {
    let reader = ArchiveReader::open(path, Password::empty())
        .map_err(|err| ArchiveError::Corrupt(format!("invalid CB7 archive: {err}")))?;
    let mut pages = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (index, file) in reader.archive().files.iter().enumerate() {
        if file.is_directory() || !file.has_stream() {
            continue;
        }
        let name = file.name().to_owned();
        if !is_page_image_name(&name) || !seen.insert(name.clone()) {
            continue;
        }
        pages.push(ArchivePage {
            name,
            archive_index: i64::try_from(index).unwrap_or(i64::MAX),
            order_idx: 0,
            size: i64::try_from(file.size()).unwrap_or(i64::MAX),
            compressed_size: None,
            crc: None,
        });
    }
    finish_pages(pages)
}

fn read_7z_page(path: &Path, entry_name: &str) -> Result<Vec<u8>, ArchiveError> {
    let mut reader = ArchiveReader::open(path, Password::empty())
        .map_err(|err| ArchiveError::Corrupt(format!("invalid CB7 archive: {err}")))?;
    if let Some(file) = reader
        .archive()
        .files
        .iter()
        .find(|file| file.name() == entry_name)
        && file.size() > MAX_PAGE_BYTES
    {
        return Err(ArchiveError::TooLarge {
            limit: MAX_PAGE_BYTES,
        });
    }
    let bytes = reader.read_file(entry_name).map_err(|err| match err {
        sevenz_rust2::Error::FileNotFound => ArchiveError::EntryNotFound(entry_name.to_owned()),
        other => ArchiveError::Corrupt(format!("CB7 extraction failed: {other}")),
    })?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_PAGE_BYTES {
        return Err(ArchiveError::TooLarge {
            limit: MAX_PAGE_BYTES,
        });
    }
    Ok(bytes)
}

/// Validate that bytes look like a raster page image and return the sniffed
/// MIME type. SVG/HTML/unknown payloads are rejected (never served as pages).
pub fn sniff_page_mime(bytes: &[u8], entry_name: &str) -> Option<&'static str> {
    if let Some(mime) = sniff_raster_mime(bytes) {
        return Some(mime);
    }
    // Fall back to the entry extension only when the magic is unknown; still
    // require a raster image MIME.
    let guessed = mime_guess::from_path(entry_name).first_raw()?;
    let base = vundabar_metadata::base_mime(guessed);
    if vundabar_metadata::is_raster_image_mime(&base) {
        Some(match base.as_str() {
            "image/png" => "image/png",
            "image/jpeg" => "image/jpeg",
            "image/gif" => "image/gif",
            "image/webp" => "image/webp",
            "image/bmp" => "image/bmp",
            "image/avif" => "image/avif",
            _ => return None,
        })
    } else {
        None
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn page_image_filter_skips_non_pages_and_hidden_entries() {
        assert!(is_page_image_name("001.png"));
        assert!(is_page_image_name("Vol 1/002.JPG"));
        assert!(is_page_image_name("a/b/003.webp"));
        assert!(!is_page_image_name("ComicInfo.xml"));
        assert!(!is_page_image_name("__MACOSX/._001.png"));
        assert!(!is_page_image_name(".hidden/001.png"));
        assert!(!is_page_image_name("001.png/"));
        assert!(!is_page_image_name("notes.txt"));
        assert!(!is_page_image_name("../escape.png"));
        assert!(!is_page_image_name("thumbs.db"));
        assert!(!is_page_image_name("/abs/001.png"));
    }

    #[test]
    fn natural_sorted_entries_assign_order_indices() {
        let pages = finish_pages(vec![
            ArchivePage {
                name: "010.png".into(),
                archive_index: 0,
                order_idx: 0,
                size: 1,
                compressed_size: None,
                crc: None,
            },
            ArchivePage {
                name: "002.png".into(),
                archive_index: 1,
                order_idx: 0,
                size: 1,
                compressed_size: None,
                crc: None,
            },
            ArchivePage {
                name: "001.png".into(),
                archive_index: 2,
                order_idx: 0,
                size: 1,
                compressed_size: None,
                crc: None,
            },
        ])
        .unwrap();
        let names: Vec<&str> = pages.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["001.png", "002.png", "010.png"]);
        let orders: Vec<i64> = pages.iter().map(|p| p.order_idx).collect();
        assert_eq!(orders, vec![0, 1, 2]);
        assert!(finish_pages(Vec::new()).is_err());
    }

    #[test]
    fn missing_tool_is_typed() {
        let err = ArchiveError::ToolMissing("unrar");
        assert!(err.is_tool_missing());
        assert!(err.message().contains("unrar"));
    }

    #[test]
    fn sniff_page_mime_rejects_svg_and_html() {
        assert_eq!(
            sniff_page_mime(b"\x89PNG\r\n\x1a\nrest", "x.png"),
            Some("image/png")
        );
        assert_eq!(
            sniff_page_mime(b"\xff\xd8\xff\xe0rest", "x.jpg"),
            Some("image/jpeg")
        );
        assert_eq!(
            sniff_page_mime(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>", "x.svg"),
            None
        );
        assert_eq!(
            sniff_page_mime(b"<html><body>x</body></html>", "x.html"),
            None
        );
        assert_eq!(sniff_page_mime(b"not an image", "x.txt"), None);
    }
}
