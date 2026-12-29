//! PDF and DjVu fixed-page adapters.
//!
//! * PDF page counts come from `mutool info`; pages are rasterized with
//!   `mutool draw -o <cache>/pages/<work>/<idx>.png -F png <pdf> <page1based>`.
//! * DjVu page counts come from `djvused -e n`; pages are rendered with
//!   `ddjvu -format=ppm -page=<n>` and encoded to PNG in-process with the
//!   `image` crate (the pinned DjVuLibre build has no PNG writer — PPM is the
//!   lossless raster it emits, and PNG is what the reader caches/serves).
//!
//! Rendered pages are cached under `<cache_dir>/pages/<work_id>/<idx>.png`
//! (never inside a library root) and recorded in `media.db:page_cache`.
//! Every function is synchronous and must run inside `spawn_blocking`.
//! Missing CLI tools return [`RenderError::ToolMissing`] so routes answer a
//! typed 503 instead of failing the scan.

use std::io::Write;
use std::path::{Path, PathBuf};

use vundabar_types::ReadFormat;

use super::pdf_info::{PdfInfo, parse_mutool_info};

/// Maximum pixels accepted from a rendered PDF/DjVu page (25 megapixels).
pub const MAX_PAGE_PIXELS: u64 = 25_000_000;
/// Maximum raw PPM bytes accepted from `ddjvu` (96 MiB).
pub const MAX_PPM_BYTES: usize = 96 * 1024 * 1024;
/// Maximum rendered PNG bytes read back from disk (64 MiB).
pub const MAX_RENDERED_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum concurrent `ddjvu` renders (bounds peak PPM/PNG RSS).
pub const MAX_CONCURRENT_DDJVU: usize = 2;

struct DdjvuSemaphore {
    in_flight: parking_lot::Mutex<usize>,
    ready: parking_lot::Condvar,
}

struct DdjvuPermit<'a>(&'a DdjvuSemaphore);

impl Drop for DdjvuPermit<'_> {
    fn drop(&mut self) {
        let mut count = self.0.in_flight.lock();
        *count = count.saturating_sub(1);
        self.0.ready.notify_one();
    }
}

fn acquire_ddjvu_permit() -> DdjvuPermit<'static> {
    static SEM: std::sync::OnceLock<DdjvuSemaphore> = std::sync::OnceLock::new();
    let sem = SEM.get_or_init(|| DdjvuSemaphore {
        in_flight: parking_lot::Mutex::new(0),
        ready: parking_lot::Condvar::new(),
    });
    let mut count = sem.in_flight.lock();
    while *count >= MAX_CONCURRENT_DDJVU {
        sem.ready.wait(&mut count);
    }
    *count += 1;
    DdjvuPermit(sem)
}

/// Failure modes of PDF/DjVu page counting and rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderError {
    /// Required CLI tool is not installed (typed 503 upstream).
    ToolMissing(&'static str),
    /// The document is invalid/encrypted or the tool failed.
    Corrupt(String),
    /// Filesystem/process I/O failure.
    Io(String),
    /// Rendered output exceeded the memory budget.
    TooLarge(String),
}

impl RenderError {
    /// Whether the failure is a missing external tool (soft at scan time).
    #[must_use]
    pub fn is_tool_missing(&self) -> bool {
        matches!(self, Self::ToolMissing(_))
    }
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ToolMissing(tool) => write!(f, "required tool '{tool}' is not available"),
            Self::Corrupt(detail) => write!(f, "{detail}"),
            Self::Io(detail) => write!(f, "render I/O error: {detail}"),
            Self::TooLarge(detail) => write!(f, "{detail}"),
        }
    }
}

impl std::error::Error for RenderError {}

fn truncate_message(raw: &str) -> String {
    let trimmed = raw.trim();
    let mut out: String = trimmed.chars().take(240).collect();
    if trimmed.chars().count() > 240 {
        out.push('…');
    }
    out
}

fn path_arg(path: &Path) -> Result<&str, RenderError> {
    path.to_str()
        .ok_or_else(|| RenderError::Io("document path is not valid UTF-8".to_owned()))
}

/// Run a CLI helper with bounded time, capped output capture, and
/// kill-on-drop semantics. A missing binary maps to [`RenderError::ToolMissing`].
fn run_tool(
    tool: &'static str,
    args: &[&str],
    what: &str,
) -> Result<std::process::Output, RenderError> {
    let output = super::archive::run_command_with_timeout(tool, args, super::archive::TOOL_TIMEOUT);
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
            Err(RenderError::Corrupt(format!(
                "{tool} {what} failed: {}",
                truncate_message(&detail)
            )))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(RenderError::ToolMissing(tool))
        }
        Err(err) if err.kind() == std::io::ErrorKind::TimedOut => Err(RenderError::Io(format!(
            "{tool} {what} timed out after {}s",
            super::archive::TOOL_TIMEOUT.as_secs()
        ))),
        Err(err) => Err(RenderError::Io(format!("run {tool}: {err}"))),
    }
}

/// Count the pages of a PDF (`mutool info`) or DjVu (`djvused -e n`).
pub fn page_count(path: &Path, format: ReadFormat) -> Result<u32, RenderError> {
    pdf_probe(path, format).map(|(count, _info)| count)
}

/// Probe a PDF (`mutool info`) or DjVu (`djvused -e n`) once for both the page
/// count and the declared document info (`/Info /Title`, `/Author`).
pub fn pdf_probe(path: &Path, format: ReadFormat) -> Result<(u32, PdfInfo), RenderError> {
    match format {
        ReadFormat::Pdf => {
            let document = path_arg(path)?;
            let output = run_tool("mutool", &["info", document], "info")?;
            let stdout = String::from_utf8_lossy(&output.stdout);
            let (pages, info) = parse_mutool_info(&stdout);
            let count = pages.ok_or_else(|| {
                RenderError::Corrupt("could not determine PDF page count".to_owned())
            })?;
            Ok((count, info))
        }
        ReadFormat::Djvu => Ok((djvu_page_count(path)?, PdfInfo::default())),
        other => Err(RenderError::Corrupt(format!(
            "format '{}' is not a rendered fixed-page format",
            other.as_str()
        ))),
    }
}

fn djvu_page_count(path: &Path) -> Result<u32, RenderError> {
    let document = path_arg(path)?;
    let output = run_tool("djvused", &["-e", "n", document], "page count")?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .trim()
        .parse::<u32>()
        .map_err(|_| RenderError::Corrupt("could not determine DjVu page count".to_owned()))
}

fn unique_tmp(dir: &Path, page_idx: u32, suffix: &str) -> Result<PathBuf, RenderError> {
    let name = format!(".{page_idx}-{}-{suffix}", uuid::Uuid::now_v7());
    Ok(dir.join(name))
}

fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), RenderError> {
    let dir = target
        .parent()
        .ok_or_else(|| RenderError::Io("cache path has no parent directory".to_owned()))?;
    let tmp = dir.join(format!(".tmp-{}.png", uuid::Uuid::now_v7()));
    {
        let mut file = std::fs::File::create(&tmp)
            .map_err(|err| RenderError::Io(format!("create {}: {err}", tmp.display())))?;
        file.write_all(bytes)
            .map_err(|err| RenderError::Io(format!("write {}: {err}", tmp.display())))?;
        file.flush()
            .map_err(|err| RenderError::Io(format!("flush {}: {err}", tmp.display())))?;
    }
    std::fs::rename(&tmp, target).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        RenderError::Io(format!("rename {}: {err}", target.display()))
    })
}

/// Render one PDF/DjVu page into the cache directory and return its path.
///
/// `page_idx` is zero-based. Returns the existing cache file when present and
/// non-empty; otherwise renders atomically (temp file + rename). The returned
/// path is always `<cache_root>/pages/<work_id>/<page_idx>.png`.
pub fn render_page(
    path: &Path,
    format: ReadFormat,
    page_idx: u32,
    cache_root: &Path,
    work_id: i64,
) -> Result<PathBuf, RenderError> {
    let dir = cache_root.join("pages").join(work_id.to_string());
    std::fs::create_dir_all(&dir)
        .map_err(|err| RenderError::Io(format!("create {}: {err}", dir.display())))?;
    let target = dir.join(format!("{page_idx}.png"));
    if let Ok(meta) = std::fs::metadata(&target)
        && meta.is_file()
        && meta.len() > 0
        && meta.len() <= MAX_RENDERED_BYTES
    {
        return Ok(target);
    }
    match format {
        ReadFormat::Pdf => render_pdf(path, page_idx, &dir, &target)?,
        ReadFormat::Djvu => render_djvu(path, page_idx, &dir, &target)?,
        other => {
            return Err(RenderError::Corrupt(format!(
                "format '{}' is not a rendered fixed-page format",
                other.as_str()
            )));
        }
    }
    Ok(target)
}

fn render_pdf(path: &Path, page_idx: u32, dir: &Path, target: &Path) -> Result<(), RenderError> {
    let document = path_arg(path)?;
    let page_1based = page_idx.saturating_add(1).to_string();
    let tmp = unique_tmp(dir, page_idx, "tmp.png")?;
    let tmp_arg = path_arg(&tmp)?;
    let result = run_tool(
        "mutool",
        &["draw", "-o", tmp_arg, "-F", "png", document, &page_1based],
        "draw",
    );
    if let Err(err) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    let meta = match std::fs::metadata(&tmp) {
        Ok(meta) => meta,
        Err(err) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(RenderError::Corrupt(format!(
                "mutool produced no page image: {err}"
            )));
        }
    };
    if meta.len() == 0 {
        let _ = std::fs::remove_file(&tmp);
        return Err(RenderError::Corrupt(
            "mutool produced an empty page".to_owned(),
        ));
    }
    if meta.len() > MAX_RENDERED_BYTES {
        let _ = std::fs::remove_file(&tmp);
        return Err(RenderError::TooLarge(
            "rendered PDF page is too large".to_owned(),
        ));
    }
    std::fs::rename(&tmp, target).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        RenderError::Io(format!("rename {}: {err}", target.display()))
    })
}

fn render_djvu(path: &Path, page_idx: u32, dir: &Path, target: &Path) -> Result<(), RenderError> {
    let _permit = acquire_ddjvu_permit();
    let document = path_arg(path)?;
    let page_1based = page_idx.saturating_add(1).to_string();
    let tmp = unique_tmp(dir, page_idx, "tmp.ppm")?;
    let tmp_arg = path_arg(&tmp)?;
    let result = run_tool(
        "ddjvu",
        &[
            "-format=ppm",
            &format!("-page={page_1based}"),
            document,
            tmp_arg,
        ],
        "render",
    );
    if let Err(err) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    let meta = match std::fs::metadata(&tmp) {
        Ok(meta) => meta,
        Err(err) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(RenderError::Corrupt(format!(
                "ddjvu produced no page image: {err}"
            )));
        }
    };
    if meta.len() > u64::try_from(MAX_PPM_BYTES).unwrap_or(u64::MAX) {
        let _ = std::fs::remove_file(&tmp);
        return Err(RenderError::TooLarge(
            "rendered DjVu PPM exceeds memory budget".to_owned(),
        ));
    }
    let ppm = match std::fs::read(&tmp) {
        Ok(bytes) => bytes,
        Err(err) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(RenderError::Corrupt(format!(
                "ddjvu produced no page image: {err}"
            )));
        }
    };
    let _ = std::fs::remove_file(&tmp);
    let png = ppm_to_png(ppm)?;
    if u64::try_from(png.len()).unwrap_or(u64::MAX) > MAX_RENDERED_BYTES {
        return Err(RenderError::TooLarge(
            "rendered DjVu page is too large".to_owned(),
        ));
    }
    write_atomic(target, &png)
}

/// Read a cached page's PNG bytes from its cache path.
pub fn read_cached_page_bytes(cache_path: &Path) -> Result<Vec<u8>, RenderError> {
    let meta = std::fs::metadata(cache_path)
        .map_err(|err| RenderError::Io(format!("stat {}: {err}", cache_path.display())))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(RenderError::Corrupt(
            "cached page is missing or empty".to_owned(),
        ));
    }
    if meta.len() > MAX_RENDERED_BYTES {
        return Err(RenderError::TooLarge("cached page is too large".to_owned()));
    }
    std::fs::read(cache_path).map_err(|err| RenderError::Io(format!("read page: {err}")))
}

// ---------------------------------------------------------------------------
// Netpbm (PPM) → PNG
// ---------------------------------------------------------------------------

struct PnmCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl PnmCursor<'_> {
    fn skip_ws_and_comments(&mut self) {
        while self.pos < self.bytes.len() {
            let byte = self.bytes[self.pos];
            if byte.is_ascii_whitespace() {
                self.pos += 1;
            } else if byte == b'#' {
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn next_token(&mut self) -> Option<&[u8]> {
        self.skip_ws_and_comments();
        let start = self.pos;
        while self.pos < self.bytes.len() && !self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
        if self.pos == start {
            None
        } else {
            Some(&self.bytes[start..self.pos])
        }
    }

    fn next_u32(&mut self) -> Option<u32> {
        let token = self.next_token()?;
        std::str::from_utf8(token).ok()?.parse::<u32>().ok()
    }
}

/// Decode a binary PPM (`P6`) raster from `ddjvu` into RGB pixels, free the
/// raw PPM buffer before encoding, then encode as PNG in memory.
fn ppm_to_png(ppm: Vec<u8>) -> Result<Vec<u8>, RenderError> {
    if ppm.len() > MAX_PPM_BYTES {
        return Err(RenderError::TooLarge(
            "rendered PPM page is too large".to_owned(),
        ));
    }
    let (width, height, rgb) = {
        let mut cursor = PnmCursor {
            bytes: &ppm,
            pos: 0,
        };
        let Some(magic) = cursor.next_token() else {
            return Err(RenderError::Corrupt(
                "ddjvu produced an empty raster".to_owned(),
            ));
        };
        if magic != b"P6" {
            return Err(RenderError::Corrupt(format!(
                "unexpected ddjvu raster format: {}",
                String::from_utf8_lossy(magic)
            )));
        }
        let width = cursor
            .next_u32()
            .ok_or_else(|| RenderError::Corrupt("PPM missing width".to_owned()))?;
        let height = cursor
            .next_u32()
            .ok_or_else(|| RenderError::Corrupt("PPM missing height".to_owned()))?;
        let maxval = cursor
            .next_u32()
            .ok_or_else(|| RenderError::Corrupt("PPM missing maxval".to_owned()))?;
        if width == 0 || height == 0 {
            return Err(RenderError::Corrupt("PPM has zero dimensions".to_owned()));
        }
        let pixels = u64::from(width) * u64::from(height);
        if pixels > MAX_PAGE_PIXELS {
            return Err(RenderError::TooLarge(
                "rendered page exceeds pixel budget".to_owned(),
            ));
        }
        if maxval == 0 || maxval > 65535 {
            return Err(RenderError::Corrupt("PPM maxval out of range".to_owned()));
        }
        // Exactly one whitespace byte separates the header from the raster.
        if cursor.pos >= ppm.len() || !ppm[cursor.pos].is_ascii_whitespace() {
            return Err(RenderError::Corrupt("PPM header is truncated".to_owned()));
        }
        cursor.pos += 1;
        let samples = usize::try_from(pixels.saturating_mul(3)).unwrap_or(usize::MAX);
        let sample_bytes = if maxval > 255 { 2 } else { 1 };
        let needed = samples
            .checked_mul(sample_bytes)
            .ok_or_else(|| RenderError::TooLarge("rendered page is too large".to_owned()))?;
        let raster = ppm
            .get(cursor.pos..)
            .ok_or_else(|| RenderError::Corrupt("PPM raster is truncated".to_owned()))?;
        if raster.len() < needed {
            return Err(RenderError::Corrupt("PPM raster is truncated".to_owned()));
        }
        let mut rgb = Vec::with_capacity(samples);
        if sample_bytes == 1 {
            rgb.extend_from_slice(&raster[..samples]);
        } else {
            for index in (0..needed).step_by(2) {
                rgb.push(raster[index]);
            }
        }
        (width, height, rgb)
    };
    drop(ppm);
    encode_png(&rgb, width, height)
}

fn encode_png(rgb: &[u8], width: u32, height: u32) -> Result<Vec<u8>, RenderError> {
    use image::ImageEncoder as _;

    let mut out = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut out);
    encoder
        .write_image(rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|err| RenderError::Corrupt(format!("PNG encode failed: {err}")))?;
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn ppm_to_png_encodes_a_tiny_raster() {
        let mut ppm = b"P6\n2 2\n255\n".to_vec();
        ppm.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
        let png = ppm_to_png(ppm).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(vundabar_metadata::sniff_image_mime(&png), Some("image/png"));
    }

    #[test]
    fn ppm_parser_rejects_garbage_and_oversized_rasters() {
        assert!(ppm_to_png(Vec::new()).is_err());
        assert!(ppm_to_png(b"P3\n2 2\n255\n1 2 3".to_vec()).is_err());
        assert!(ppm_to_png(b"P6\n2 2\n255\n\x00".to_vec()).is_err());
        assert!(ppm_to_png(b"P6\n100000 100000\n255\n".to_vec()).is_err());
        // Comments and extra whitespace in the header are tolerated.
        let mut ppm = b"P6\n# comment\n1 1\n255\n".to_vec();
        ppm.extend_from_slice(&[1, 2, 3]);
        assert!(ppm_to_png(ppm).is_ok());
    }

    #[test]
    fn page_count_rejects_non_rendered_formats() {
        let err = page_count(Path::new("/nonexistent.pdf"), ReadFormat::Epub);
        assert!(matches!(err, Err(RenderError::Corrupt(_))));
    }
}
