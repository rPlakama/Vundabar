//! Fixed-page pagination routes:
//!
//! * `GET /api/v1/read/works/{id}/pages` → [`PageManifestDto`]. Fixed-page
//!   works list their page image URLs; reflowable works return an empty `pages`
//!   list and the chapter index (with `has_translation` from
//!   `library.db:translation_cache`). Reflowable chapters fall back to
//!   `media.db:chapter_cache` when `read_chapters` has not been populated yet
//!   (e.g. a freshly imported AO3 work).
//! * `GET /api/v1/read/works/{id}/pages/{idx}` → raster page bytes for
//!   CBZ/CBR/CB7/PDF/DjVu. Sniffed `Content-Type`, ETag, immutable caching,
//!   `nosniff`; 404 out of range; 422 for reflowable works; 503 when a required
//!   renderer (`mutool`/`ddjvu`/`unrar`) is unavailable.
//!
//! Archive pages are read randomly (central directory / indexed entry /
//! `unrar p` / 7z single-entry decode) and PDF/DjVu pages are rendered and
//! cached under `<cache_dir>/pages/<work_id>/<idx>.png`; nothing is ever
//! written inside a library root and all blocking work runs in
//! `spawn_blocking`.

use std::path::PathBuf;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use sqlx::Row;
use vundabar_types::{ErrorCode, PageManifestDto, ReadChapterSummary, ReadPageEntry, ReaderKind};

use super::archive;
use super::media::{self, ArchiveEntryRow};
use super::pdf_djvu::{self, RenderError};
use super::response::{IMMUTABLE_CACHE, binary_response, etag_for};
use super::sanitize::sniff_raster_mime;
use super::{archive_format, map_archive_error, map_render_error, resolve_work_file};
use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::read::access::{self, ReadWorkRow};
use crate::state::AppState;

/// `GET /api/v1/read/works/{id}/pages`
pub async fn get_pages(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<PageManifestDto>> {
    let (work, library) = access::require_work_access(&state.db, &auth, id).await?;
    let reader = work.reader_kind();
    let format = work.read_format();
    let mut pages: Vec<ReadPageEntry> = Vec::new();
    let mut chapters: Vec<ReadChapterSummary> = Vec::new();
    let mut page_count = 0i64;

    if reader == ReaderKind::FixedPage {
        let entries = fixed_manifest_entries(&state, &work, library.as_ref()).await?;
        page_count = i64::try_from(entries.len()).unwrap_or(i64::MAX);
        pages = entries
            .iter()
            .enumerate()
            .map(|(index, _)| ReadPageEntry {
                index: i64::try_from(index).unwrap_or(i64::MAX),
                url: format!("/api/v1/read/works/{}/pages/{}", work.id, index),
                width: None,
                height: None,
            })
            .collect();
        if page_count != work.page_count {
            let _ = sqlx::query("UPDATE read_works SET page_count = ?1 WHERE id = ?2")
                .bind(page_count)
                .bind(work.id)
                .execute(state.db.library())
                .await;
        }
    } else {
        let mut rows = read_chapter_index(&state, work.id).await?;
        if rows.is_empty() {
            rows = media::list_chapter_cache_index(&state.db, work.id).await?;
        }
        let translated = media::translated_chapter_indices(&state.db, work.id).await?;
        chapters = rows
            .into_iter()
            .map(|(index, title, word_count)| ReadChapterSummary {
                index,
                title,
                word_count,
                has_translation: translated.contains(&index),
            })
            .collect();
    }

    Ok(Json(PageManifestDto {
        work_id: work.id,
        reader_kind: reader,
        format,
        page_count,
        pages,
        chapters,
    }))
}

async fn read_chapter_index(
    state: &Arc<AppState>,
    work_id: i64,
) -> AppResult<Vec<(i64, String, i64)>> {
    let rows = sqlx::query(
        "SELECT chapter_idx, title, word_count FROM read_chapters
         WHERE work_id = ?1 ORDER BY chapter_idx ASC",
    )
    .bind(work_id)
    .fetch_all(state.db.library())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push((
            row.try_get::<i64, _>("chapter_idx")?,
            row.try_get("title")?,
            row.try_get("word_count")?,
        ));
    }
    Ok(out)
}

/// Resolve the page entries for a fixed-page work. Archive works return their
/// cached `archive_entries` manifest (listing on demand when the cache is
/// missing); PDF/DjVu works return a synthetic 0..page_count list.
async fn fixed_manifest_entries(
    state: &Arc<AppState>,
    work: &ReadWorkRow,
    library: Option<&crate::auth::acl::LibraryRow>,
) -> AppResult<Vec<ArchiveEntryRow>> {
    let format = work.read_format();
    if archive_format(format) {
        let mut entries = media::load_archive_entries(&state.db, work.id).await?;
        if !entries.is_empty() {
            return Ok(entries);
        }
        let path = resolve_work_file(work, library)?;
        let listed =
            tokio::task::spawn_blocking(move || archive::list_archive_pages(&path, format))
                .await
                .map_err(|err| AppError::internal(format!("archive listing task failed: {err}")))?;
        let pages = listed.map_err(map_archive_error)?;
        media::replace_archive_entries(&state.db, work.id, &pages).await?;
        entries = pages
            .into_iter()
            .map(|page| ArchiveEntryRow {
                name: page.name,
                archive_index: page.archive_index,
                order_idx: page.order_idx,
                size: page.size,
            })
            .collect();
        return Ok(entries);
    }
    // PDF / DjVu: page count from the work row, refreshed live when unknown.
    let mut count = work.page_count;
    if count <= 0 {
        let path = resolve_work_file(work, library)?;
        let counted = tokio::task::spawn_blocking(move || pdf_djvu::page_count(&path, format))
            .await
            .map_err(|err| AppError::internal(format!("page count task failed: {err}")))?;
        count = i64::from(counted.map_err(map_render_error)?);
    }
    Ok((0..count)
        .map(|index| ArchiveEntryRow {
            name: String::new(),
            archive_index: index,
            order_idx: index,
            size: 0,
        })
        .collect())
}

/// `GET /api/v1/read/works/{id}/pages/{idx}`
pub async fn get_page(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((id, idx)): Path<(i64, i64)>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let (work, library) = access::require_work_access(&state.db, &auth, id).await?;
    if work.reader_kind() == ReaderKind::Reflowable {
        return Err(AppError::new(
            ErrorCode::UnsupportedMedia,
            "this work is reflowable; fetch chapter content instead of pages",
        ));
    }
    if idx < 0 {
        return Err(AppError::not_found("page index out of range"));
    }
    let format = work.read_format();
    let path = resolve_work_file(&work, library.as_ref())?;

    if archive_format(format) {
        return archive_page(&state, &work, format, &path, idx, &headers).await;
    }
    rendered_page(&state, &work, format, &path, idx, &headers).await
}

fn render_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SEM.get_or_init(|| tokio::sync::Semaphore::new(4))
}

fn djvu_render_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SEM.get_or_init(|| tokio::sync::Semaphore::new(pdf_djvu::MAX_CONCURRENT_DDJVU))
}

async fn archive_page(
    state: &Arc<AppState>,
    work: &ReadWorkRow,
    format: vundabar_types::ReadFormat,
    path: &std::path::Path,
    idx: i64,
    headers: &HeaderMap,
) -> AppResult<Response> {
    let mut entries = media::load_archive_entries(&state.db, work.id).await?;
    if entries.is_empty() {
        let path_owned: PathBuf = path.to_path_buf();
        let listed =
            tokio::task::spawn_blocking(move || archive::list_archive_pages(&path_owned, format))
                .await
                .map_err(|err| AppError::internal(format!("archive listing task failed: {err}")))?;
        let pages = listed.map_err(map_archive_error)?;
        media::replace_archive_entries(&state.db, work.id, &pages).await?;
        entries = pages
            .into_iter()
            .map(|page| ArchiveEntryRow {
                name: page.name,
                archive_index: page.archive_index,
                order_idx: page.order_idx,
                size: page.size,
            })
            .collect();
    }
    let Some(entry) = entries.into_iter().find(|entry| entry.order_idx == idx) else {
        return Err(AppError::not_found("page index out of range"));
    };
    let path_owned: PathBuf = path.to_path_buf();
    let entry_name = entry.name.clone();
    let archive_index = entry.archive_index;
    let _permit = render_semaphore()
        .acquire()
        .await
        .map_err(|_| AppError::internal("render semaphore closed"))?;
    let bytes = tokio::task::spawn_blocking(move || {
        archive::read_archive_page(&path_owned, format, archive_index, &entry_name)
    })
    .await
    .map_err(|err| AppError::internal(format!("archive page task failed: {err}")))?
    .map_err(map_archive_error)?;
    let Some(mime) = archive::sniff_page_mime(&bytes, &entry.name) else {
        return Err(AppError::new(
            ErrorCode::UnsupportedMedia,
            "archive page is not a supported raster image",
        ));
    };
    let etag = etag_for(&bytes);
    Ok(binary_response(
        headers,
        bytes,
        mime,
        IMMUTABLE_CACHE,
        Some(&etag),
    ))
}

async fn rendered_page(
    state: &Arc<AppState>,
    work: &ReadWorkRow,
    format: vundabar_types::ReadFormat,
    path: &std::path::Path,
    idx: i64,
    headers: &HeaderMap,
) -> AppResult<Response> {
    let idx_u32 = u32::try_from(idx).map_err(|_| AppError::not_found("page index out of range"))?;
    let mut page_count = work.page_count;
    if page_count <= 0 {
        let path_owned = path.to_path_buf();
        let counted =
            tokio::task::spawn_blocking(move || pdf_djvu::page_count(&path_owned, format))
                .await
                .map_err(|err| AppError::internal(format!("page count task failed: {err}")))?;
        page_count = i64::from(counted.map_err(map_render_error)?);
        let _ = sqlx::query("UPDATE read_works SET page_count = ?1 WHERE id = ?2")
            .bind(page_count)
            .bind(work.id)
            .execute(state.db.library())
            .await;
    }
    if idx >= page_count {
        return Err(AppError::not_found("page index out of range"));
    }

    // Cached rendered page?
    if let Some((cache_path, _mime)) = media::load_page_cache(&state.db, work.id, idx).await?
        && let Ok(Ok(bytes)) = tokio::task::spawn_blocking(move || {
            pdf_djvu::read_cached_page_bytes(std::path::Path::new(&cache_path))
        })
        .await
        && let Some(sniffed) = sniff_raster_mime(&bytes)
    {
        let etag = etag_for(&bytes);
        return Ok(binary_response(
            headers,
            bytes,
            sniffed,
            IMMUTABLE_CACHE,
            Some(&etag),
        ));
    }

    let cache_dir = state.config.cache_dir.clone();
    let path_owned = path.to_path_buf();
    let work_id = work.id;
    let semaphore = if format == vundabar_types::ReadFormat::Djvu {
        djvu_render_semaphore()
    } else {
        render_semaphore()
    };
    let _permit = semaphore
        .acquire()
        .await
        .map_err(|_| AppError::internal("render semaphore closed"))?;
    let rendered =
        tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, String), RenderError> {
            let target = pdf_djvu::render_page(&path_owned, format, idx_u32, &cache_dir, work_id)?;
            let bytes = pdf_djvu::read_cached_page_bytes(&target)?;
            Ok((bytes, target.to_string_lossy().into_owned()))
        })
        .await
        .map_err(|err| AppError::internal(format!("page render task failed: {err}")))?;
    let (bytes, cache_path) = rendered.map_err(map_render_error)?;
    let Some(mime) = sniff_raster_mime(&bytes) else {
        return Err(AppError::new(
            ErrorCode::UnsupportedMedia,
            "rendered page is not a supported raster image",
        ));
    };
    let _ = media::save_page_cache(&state.db, work.id, idx, &cache_path, mime, None, None).await;
    let etag = etag_for(&bytes);
    Ok(binary_response(
        headers,
        bytes,
        mime,
        IMMUTABLE_CACHE,
        Some(&etag),
    ))
}

/// Expose the archive-error mapping for unit tests.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::super::archive::ArchiveError;
    use super::*;
    use axum::http::StatusCode;

    #[test]
    fn archive_errors_map_to_typed_statuses() {
        assert_eq!(
            map_archive_error(ArchiveError::ToolMissing("unrar")).status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            map_archive_error(ArchiveError::EntryNotFound("x".into())).status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            map_archive_error(ArchiveError::Corrupt("bad".into())).status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            map_render_error(RenderError::ToolMissing("mutool")).status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            map_render_error(RenderError::Corrupt("bad".into())).status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
}
