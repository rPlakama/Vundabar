//! Persistence of resolved work metadata + authors/tags for the Read scanner.
//!
//! [`apply_extract`] writes the file-derived metadata (title/order/series/
//! tags/authors/overview/year/language + `metadata_json` provenance), page/
//! chapter caches and cover artwork. Admin-applied external metadata
//! (`metadata_json.metadata_source`) and a cached external cover
//! (`cover_source = "external"`) are preserved across re-scans; field locks
//! (`do_not_match`) survive because file keys are merged over previous keys.

use std::sync::Arc;

use serde_json::Value;

use super::artwork_extract;
use super::discover::DiscoveredFile;
use super::media;
use super::scan_extract::ScanExtract;
use super::series_resolve::{ResolvedFileSeries, is_external_meta, metadata_map};
use super::work_meta::{self, ResolveInput, SeriesOrigin};
use crate::error::{AppError, AppResult};
use crate::state::AppState;

/// Resolve metadata (container > folder/filename fallbacks), persist the work
/// and its media payloads. Returns the resolved metadata so the caller can
/// sync authors/tags. Re-scans preserve admin-applied external metadata and
/// external covers (`metadata_json.metadata_source` / `cover_source`).
#[allow(
    clippy::too_many_arguments,
    reason = "scanner persistence context: file + extract + resolution + existing state"
)]
pub(crate) async fn apply_extract(
    state: &Arc<AppState>,
    file: &DiscoveredFile,
    work_id: i64,
    extract: &ScanExtract,
    kind: &str,
    now: i64,
    series_info: Option<&ResolvedFileSeries>,
    folder_enabled: bool,
    existing_meta_raw: Option<&str>,
) -> AppResult<work_meta::ResolvedMeta> {
    let format = file.format;
    let existing_meta = metadata_map(existing_meta_raw);
    let external = is_external_meta(existing_meta_raw);
    let preserve_cover =
        external && existing_meta.get("cover_source").and_then(Value::as_str) == Some("external");

    let folder_candidate = if folder_enabled {
        file.series_title.as_deref()
    } else {
        None
    };
    let resolved = work_meta::resolve(&ResolveInput {
        format,
        stem: &file.stem,
        extract,
        series: series_info.and_then(|info| info.title.as_deref()),
        series_origin: series_info.map_or(SeriesOrigin::None, |info| info.origin),
        series_origin_source: series_info.and_then(|info| info.origin_source.clone()),
        folder_series: folder_candidate,
    });

    let page_count = extract.page_count;
    let chapter_count = extract
        .book
        .as_ref()
        .map(|book| i64::try_from(book.chapters.len()).unwrap_or(i64::MAX))
        .unwrap_or(0);
    let word_count = extract.book.as_ref().map_or(0, |book| book.word_count());
    let palette_seed = extract.artwork.as_ref().and_then(|art| art.palette_seed);

    if let Some(book) = &extract.book {
        media::replace_chapters(&state.db, work_id, &book.chapters).await?;
        media::replace_resources(&state.db, work_id, &book.resources).await?;
    }
    if crate::read::formats::archive_format(format) {
        media::replace_archive_entries(&state.db, work_id, &extract.pages).await?;
    }
    if !preserve_cover && let Some(artwork) = &extract.artwork {
        artwork_extract::save_artwork(&state.db, "read_work", work_id, "cover", artwork).await?;
    }

    // Merge file-derived metadata over previous keys so locks (`do_not_match`)
    // survive, then restore admin-applied external metadata/cover provenance.
    let mut metadata = existing_meta.clone();
    for (key, value) in &resolved.metadata {
        metadata.insert(key.clone(), value.clone());
    }
    if external {
        for key in ["metadata_source", "provider_id", "identified_at"] {
            if let Some(value) = existing_meta.get(key) {
                metadata.insert(key.to_owned(), value.clone());
            }
        }
        if preserve_cover {
            if let Some(value) = existing_meta.get("cover_source") {
                metadata.insert("cover_source".to_owned(), value.clone());
            }
            metadata.insert("has_cover".to_owned(), Value::Bool(true));
        }
    }
    let metadata_json = serde_json::to_string(&Value::Object(metadata))
        .map_err(|_| AppError::internal("failed to serialize work metadata"))?;

    if external {
        // Preserve admin-applied title/author/overview/year/language (and a
        // cached external cover); only refresh file-derived page counts,
        // stats and metadata provenance.
        sqlx::query(
            "UPDATE read_works SET
                kind = ?1, page_count = ?2, chapter_count = ?3, word_count = ?4,
                palette_seed = CASE WHEN ?5 THEN palette_seed ELSE ?6 END,
                cover_rel = CASE WHEN ?5 THEN cover_rel ELSE ?7 END,
                fs_size = ?8, fs_mtime_ns = ?9, metadata_json = ?10, updated_at = ?11
             WHERE id = ?12",
        )
        .bind(kind)
        .bind(page_count)
        .bind(chapter_count)
        .bind(word_count)
        .bind(preserve_cover)
        .bind(palette_seed)
        .bind(&extract.cover_rel)
        .bind(file.size)
        .bind(file.mtime_ns)
        .bind(&metadata_json)
        .bind(now)
        .bind(work_id)
        .execute(state.db.library())
        .await?;
    } else {
        sqlx::query(
            "UPDATE read_works SET
                kind = ?1, title = ?2, sort_title = ?3, author = ?4, year = ?5, language = ?6,
                overview = ?7, page_count = ?8, chapter_count = ?9, word_count = ?10,
                palette_seed = ?11, cover_rel = ?12, fs_size = ?13, fs_mtime_ns = ?14,
                metadata_json = ?15, updated_at = ?16
             WHERE id = ?17",
        )
        .bind(kind)
        .bind(&resolved.title)
        .bind(&resolved.sort_title)
        .bind(&resolved.author)
        .bind(resolved.year)
        .bind(&resolved.language)
        .bind(&resolved.overview)
        .bind(page_count)
        .bind(chapter_count)
        .bind(word_count)
        .bind(palette_seed)
        .bind(&extract.cover_rel)
        .bind(file.size)
        .bind(file.mtime_ns)
        .bind(&metadata_json)
        .bind(now)
        .bind(work_id)
        .execute(state.db.library())
        .await?;
    }
    Ok(resolved)
}

/// Replace a work's author/tag relations from resolved metadata.
pub(crate) async fn replace_work_authors_and_tags(
    state: &Arc<AppState>,
    work_id: i64,
    authors: &[String],
    tags: &[String],
) -> AppResult<()> {
    let mut library_tx = state.db.library().begin().await?;
    sqlx::query("DELETE FROM read_work_authors WHERE work_id = ?1")
        .bind(work_id)
        .execute(&mut *library_tx)
        .await?;
    sqlx::query("DELETE FROM read_work_tags WHERE work_id = ?1")
        .bind(work_id)
        .execute(&mut *library_tx)
        .await?;
    for author in authors {
        let name = author.trim();
        if name.is_empty() {
            continue;
        }
        sqlx::query("INSERT INTO read_authors (name) VALUES (?1) ON CONFLICT(name) DO NOTHING")
            .bind(name)
            .execute(&mut *library_tx)
            .await?;
        let author_id: i64 =
            sqlx::query_scalar("SELECT id FROM read_authors WHERE name = ?1 COLLATE NOCASE")
                .bind(name)
                .fetch_one(&mut *library_tx)
                .await?;
        sqlx::query(
            "INSERT OR IGNORE INTO read_work_authors (work_id, author_id, role) VALUES (?1, ?2, 'author')",
        )
        .bind(work_id)
        .bind(author_id)
        .execute(&mut *library_tx)
        .await?;
    }
    for tag in tags {
        let name = tag.trim();
        if name.is_empty() {
            continue;
        }
        sqlx::query("INSERT INTO read_tags (name) VALUES (?1) ON CONFLICT(name) DO NOTHING")
            .bind(name)
            .execute(&mut *library_tx)
            .await?;
        let tag_id: i64 =
            sqlx::query_scalar("SELECT id FROM read_tags WHERE name = ?1 COLLATE NOCASE")
                .bind(name)
                .fetch_one(&mut *library_tx)
                .await?;
        sqlx::query("INSERT OR IGNORE INTO read_work_tags (work_id, tag_id) VALUES (?1, ?2)")
            .bind(work_id)
            .bind(tag_id)
            .execute(&mut *library_tx)
            .await?;
    }
    library_tx.commit().await?;
    Ok(())
}
