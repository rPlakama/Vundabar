//! Read format adapters and content routes.
//!
//! Fixed-page: CBZ (zip), CBR (`unrar`), CB7 (`sevenz-rust2`), PDF (`mutool`),
//! DjVu (`ddjvu`/`djvused`, PPM→PNG encoded in-process). Reflowable: EPUB, FB2,
//! MOBI (best-effort), HTML, TXT, DOCX, RTF — all sanitized with `ammonia` and
//! stored in `media.db:chapter_cache` + `library.db:read_chapters`.
//!
//! Routes registered here:
//! * `GET /api/v1/read/works/{id}/pages` → [`vundabar_types::PageManifestDto`]
//! * `GET /api/v1/read/works/{id}/pages/{idx}` → raster page image bytes
//! * `GET /api/v1/read/works/{id}/chapters/{idx}` → [`vundabar_types::ReadChapterContent`]
//! * `GET /api/v1/read/works/{id}/resources/{*path}` → EPUB/FB2 resources
//!
//! Artwork (`GET /api/v1/read/artwork/{id}/{kind}`) lives in
//! `read::artwork_api`; scanning lives in `read::scanner` + `read::series_order`.

pub mod archive;
pub mod artwork_extract;
pub mod chapters;
pub mod comic_info;
pub mod discover;
pub mod docx;
pub mod epub;
pub mod epub_resources;
pub mod fallback;
pub mod fb2;
pub mod media;
pub mod metadata_store;
pub mod mobi;
pub mod page_manifest;
pub mod pdf_djvu;
pub mod pdf_info;
pub mod reflowable;
pub mod resources;
pub mod response;
pub mod rtf;
pub mod sanitize;
pub mod sanitize_svg;
pub mod scan_extract;
pub mod series_resolve;
pub mod txt_html;
pub mod urlpath;
pub mod work_meta;
pub mod xml;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::routing::get;
use vundabar_types::{ErrorCode, ReadFormat};

use crate::auth::acl::LibraryRow;
use crate::error::{AppError, AppResult};
use crate::paths;
use crate::read::access::ReadWorkRow;
use crate::state::AppState;

/// Routes owned by the format/pagination layer.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/read/works/{id}/pages",
            get(page_manifest::get_pages),
        )
        .route(
            "/api/v1/read/works/{id}/pages/{idx}",
            get(page_manifest::get_page),
        )
        .route(
            "/api/v1/read/works/{id}/chapters/{idx}",
            get(chapters::get_chapter),
        )
        .route(
            "/api/v1/read/works/{id}/resources/{*path}",
            get(resources::get_resource),
        )
}

/// Whether a format is backed by a CBZ/CBR/CB7 page archive.
#[must_use]
pub fn archive_format(format: ReadFormat) -> bool {
    matches!(format, ReadFormat::Cbz | ReadFormat::Cbr | ReadFormat::Cb7)
}

/// Whether a format is rendered by a PDF/DjVu CLI tool.
#[must_use]
pub fn rendered_format(format: ReadFormat) -> bool {
    matches!(format, ReadFormat::Pdf | ReadFormat::Djvu)
}

/// Map an archive adapter failure to a typed API error: missing tools → 503,
/// missing entries → 404, corrupt/unsupported archives → 422, oversized pages
/// → 413, I/O → 500 (details logged, never leaked).
#[must_use]
pub fn map_archive_error(err: archive::ArchiveError) -> AppError {
    match err {
        archive::ArchiveError::ToolMissing(tool) => AppError::new(
            ErrorCode::ServiceUnavailable,
            format!("required tool '{tool}' is not available for this archive format"),
        ),
        archive::ArchiveError::EntryNotFound(detail) => {
            AppError::not_found(format!("archive entry not found: {detail}"))
        }
        archive::ArchiveError::Corrupt(detail) => {
            AppError::new(ErrorCode::UnsupportedMedia, detail)
        }
        archive::ArchiveError::TooLarge { limit } => AppError::new(
            ErrorCode::PayloadTooLarge,
            format!("page exceeds the {limit}-byte limit"),
        ),
        archive::ArchiveError::Io(detail) => {
            tracing::error!(error = %detail, "archive I/O failure");
            AppError::internal("archive could not be read")
        }
    }
}

/// Map a PDF/DjVu render failure to a typed API error (missing tool → 503,
/// corrupt document → 422, oversized render → 413, I/O → 500).
#[must_use]
pub fn map_render_error(err: pdf_djvu::RenderError) -> AppError {
    match err {
        pdf_djvu::RenderError::ToolMissing(tool) => AppError::new(
            ErrorCode::ServiceUnavailable,
            format!("required tool '{tool}' is not available for this format"),
        ),
        pdf_djvu::RenderError::Corrupt(detail) => {
            AppError::new(ErrorCode::UnsupportedMedia, detail)
        }
        pdf_djvu::RenderError::TooLarge(detail) => {
            AppError::new(ErrorCode::PayloadTooLarge, detail)
        }
        pdf_djvu::RenderError::Io(detail) => {
            tracing::error!(error = %detail, "render I/O failure");
            AppError::internal("page could not be rendered")
        }
    }
}

/// Resolve a local work's source file and verify it still lives inside its
/// library root (defends against DB tampering, replaced symlinks or a moved
/// root). Returns the absolute path; 404 when missing or outside the root.
pub fn resolve_work_file(work: &ReadWorkRow, library: Option<&LibraryRow>) -> AppResult<PathBuf> {
    let Some(raw) = work.fs_path.as_deref().filter(|value| !value.is_empty()) else {
        return Err(AppError::not_found("work has no local source file"));
    };
    let Some(library) = library else {
        return Err(AppError::not_found("work has no local library"));
    };
    let path = PathBuf::from(raw);
    if !paths::path_within(std::path::Path::new(&library.root_path), &path) {
        return Err(AppError::not_found(
            "work source file is outside its library root",
        ));
    }
    if !path.is_file() {
        return Err(AppError::not_found("work source file is missing"));
    }
    Ok(path)
}
