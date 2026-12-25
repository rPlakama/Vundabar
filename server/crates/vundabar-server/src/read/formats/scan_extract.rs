//! Per-file extraction for the Read scanner: page manifests for archive
//! works, page counts + `/Info` for PDF/DjVu, metadata/chapters/resources for
//! reflowable works, container metadata for archives (`ComicInfo.xml`), and
//! cover-art candidate resolution + palette preparation.
//!
//! Cover resolution order: embedded cover (EPUB/FB2) → sibling `cover.*` /
//! `folder.*` → first archive page (CBZ/CBR/CB7) or rendered page 0 (PDF/DjVu).
//! The returned [`PreparedArtwork`] already has its cache file written under
//! `<cache_dir>/artwork/read/`; the scanner only persists the DB rows.
//!
//! Synchronous; the scanner runs this inside `spawn_blocking`.

use std::path::{Path, PathBuf};

use vundabar_types::ReadFormat;

use super::archive::{self, ArchivePage};
use super::artwork_extract::{self, PreparedArtwork};
use super::comic_info::{self, ComicInfo};
use super::pdf_djvu::{self, RenderError};
use super::pdf_info::PdfInfo;
use super::reflowable::{self, ExtractedBook, ExtractedCover};
use super::sanitize::sniff_raster_mime;

/// Extraction result for one file, ready to persist.
#[derive(Debug, Default)]
pub struct ScanExtract {
    /// Page count for fixed-page works (`0` for reflowable / tool-missing).
    pub page_count: i64,
    /// Page manifest for archive works (empty for PDF/DjVu/reflowable).
    pub pages: Vec<ArchivePage>,
    /// `read_works.cover_rel` label (sibling relative path, embedded href,
    /// archive entry name or `page:0`).
    pub cover_rel: Option<String>,
    /// Prepared cover artwork (cache file written, palette computed).
    pub artwork: Option<PreparedArtwork>,
    /// Where the cover came from: `embedded`, `sibling`, `first_page` or
    /// `None` when no cover was derivable. Stored in `metadata_json`.
    pub cover_source: Option<&'static str>,
    /// Reflowable book payload (chapters, resources, metadata, embedded cover).
    pub book: Option<ExtractedBook>,
    /// Parsed `ComicInfo.xml` for CBZ/CBR/CB7 (`None` when absent/unreadable).
    pub comic_info: Option<ComicInfo>,
    /// Declared PDF `/Info` (PDF only; empty for DjVu).
    pub pdf_info: Option<PdfInfo>,
    /// External tool required by the format is unavailable: index the work
    /// with `page_count = 0` instead of failing the scan; page routes return a
    /// typed 503 until the tool is installed.
    pub tool_missing: Option<&'static str>,
}

fn sibling_cover(path: &Path, library_root: &Path) -> Option<(ExtractedCover, PathBuf)> {
    let dir = path.parent()?;
    let (mut cover, cover_path) = artwork_extract::find_sibling_cover(dir)?;
    cover.source = artwork_extract::relative_source(library_root, &cover_path);
    Some((cover, cover_path))
}

fn prepare_cover(
    cache_dir: &Path,
    work_id: i64,
    choice: Option<(ExtractedCover, PathBuf)>,
) -> (Option<String>, Option<PreparedArtwork>) {
    match choice {
        Some((cover, source_path)) => {
            let prepared = artwork_extract::prepare_artwork(
                cache_dir,
                "read_work",
                work_id,
                &cover,
                &source_path,
            );
            (Some(cover.source), prepared)
        }
        None => (None, None),
    }
}

fn first_archive_page(
    path: &Path,
    format: ReadFormat,
    pages: &[ArchivePage],
) -> Option<(ExtractedCover, PathBuf)> {
    let first = pages.first()?;
    let bytes = archive::read_archive_page(path, format, first.archive_index, &first.name).ok()?;
    let mime = sniff_raster_mime(&bytes)?;
    Some((
        ExtractedCover {
            bytes,
            mime: mime.to_owned(),
            source: first.name.clone(),
        },
        path.to_path_buf(),
    ))
}

fn rendered_first_page(
    path: &Path,
    format: ReadFormat,
    cache_dir: &Path,
    work_id: i64,
) -> Option<(ExtractedCover, PathBuf)> {
    let cache_path = pdf_djvu::render_page(path, format, 0, cache_dir, work_id).ok()?;
    let bytes = pdf_djvu::read_cached_page_bytes(&cache_path).ok()?;
    let mime = sniff_raster_mime(&bytes).unwrap_or("image/png");
    Some((
        ExtractedCover {
            bytes,
            mime: mime.to_owned(),
            source: "page:0".to_owned(),
        },
        path.to_path_buf(),
    ))
}

/// Extract everything the scanner needs from one supported file.
pub fn extract_for_scan(
    format: ReadFormat,
    path: &Path,
    library_root: &Path,
    work_id: i64,
    cache_dir: &Path,
) -> Result<ScanExtract, String> {
    let sibling = sibling_cover(path, library_root);

    match format {
        ReadFormat::Cbz | ReadFormat::Cbr | ReadFormat::Cb7 => {
            let (pages, tool_missing, page_count) = match archive::list_archive_pages(path, format)
            {
                Ok(pages) => {
                    let count = i64::try_from(pages.len()).unwrap_or(i64::MAX);
                    (pages, None, count)
                }
                Err(err) if err.is_tool_missing() => {
                    let tool = match err {
                        archive::ArchiveError::ToolMissing(tool) => tool,
                        _ => "unrar",
                    };
                    (Vec::new(), Some(tool), 0)
                }
                Err(err) => return Err(err.message()),
            };
            // ComicInfo is read even when the pages could not be listed (a
            // missing unrar for CBR only loses pages, not ZIP-based metadata).
            let comic_info = comic_info::read_comic_info(path, format);
            let had_sibling = sibling.is_some();
            let choice = match sibling {
                Some(choice) => Some(choice),
                None if !pages.is_empty() => first_archive_page(path, format, &pages),
                None => None,
            };
            let cover_source = choice
                .as_ref()
                .map(|_| if had_sibling { "sibling" } else { "first_page" });
            let (cover_rel, artwork) = prepare_cover(cache_dir, work_id, choice);
            Ok(ScanExtract {
                page_count,
                pages,
                cover_rel,
                artwork,
                cover_source,
                book: None,
                comic_info,
                pdf_info: None,
                tool_missing,
            })
        }
        ReadFormat::Pdf | ReadFormat::Djvu => {
            let (page_count, pdf_info, tool_missing) = match pdf_djvu::pdf_probe(path, format) {
                Ok((count, info)) => {
                    if count == 0 {
                        return Err(format!("{} document reports zero pages", format.as_str()));
                    }
                    (i64::from(count), Some(info), None)
                }
                Err(err) if err.is_tool_missing() => {
                    let tool = match err {
                        RenderError::ToolMissing(tool) => tool,
                        _ => "mutool",
                    };
                    (0, None, Some(tool))
                }
                Err(err) => return Err(err.to_string()),
            };
            let had_sibling = sibling.is_some();
            let choice = match sibling {
                Some(choice) => Some(choice),
                None if page_count > 0 => rendered_first_page(path, format, cache_dir, work_id),
                None => None,
            };
            let cover_source = choice
                .as_ref()
                .map(|_| if had_sibling { "sibling" } else { "first_page" });
            let (cover_rel, artwork) = prepare_cover(cache_dir, work_id, choice);
            Ok(ScanExtract {
                page_count,
                pages: Vec::new(),
                cover_rel,
                artwork,
                cover_source,
                book: None,
                comic_info: None,
                pdf_info,
                tool_missing,
            })
        }
        _ => {
            let book = reflowable::extract_reflowable(format, path, work_id)
                .map_err(|err| err.to_string())?;
            let embedded = book.cover.is_some();
            let choice = match &book.cover {
                Some(cover) => Some((cover.clone(), path.to_path_buf())),
                None => sibling,
            };
            let cover_source = choice
                .as_ref()
                .map(|_| if embedded { "embedded" } else { "sibling" });
            let (cover_rel, artwork) = prepare_cover(cache_dir, work_id, choice);
            Ok(ScanExtract {
                page_count: 0,
                pages: Vec::new(),
                cover_rel,
                artwork,
                cover_source,
                book: Some(book),
                comic_info: None,
                pdf_info: None,
                tool_missing: None,
            })
        }
    }
}
