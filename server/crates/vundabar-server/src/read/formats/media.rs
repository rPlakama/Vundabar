//! Shared DB/cache helpers for the Read formats, scanner and routes: archive
//! manifests, sanitized chapter cache, EPUB/FB2 resources, translation cache
//! lookups, artwork rows and cache cleanup.
//!
//! `library.db` holds the authoritative index (`read_chapters`, `read_works`,
//! `translation_cache`); `media.db` holds rebuildable caches (`archive_entries`,
//! `chapter_cache`, `epub_resources`, `page_cache`, `artwork_cache`,
//! `palette_cache`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use sqlx::Row;

use super::archive::ArchivePage;
use super::reflowable::{ExtractedChapter, ExtractedResource};
use crate::db::{Db, now_ms};
use crate::error::AppResult;

/// Lowercase hex SHA-256 of arbitrary bytes.
#[must_use]
pub fn sha256_bytes_hex(bytes: &[u8]) -> String {
    vundabar_metadata::artwork::sha256_hex(bytes)
}

/// Root directory for rendered fixed-page PNG caches (`<cache_dir>/pages`).
#[must_use]
pub fn pages_cache_root(cache_dir: &Path) -> PathBuf {
    cache_dir.join("pages")
}

/// Cache directory for one work's rendered pages (`<cache_dir>/pages/<id>`).
#[must_use]
pub fn work_pages_dir(cache_dir: &Path, work_id: i64) -> PathBuf {
    pages_cache_root(cache_dir).join(work_id.to_string())
}

/// Root directory for extracted Read artwork files (`<cache_dir>/artwork/read`).
#[must_use]
pub fn artwork_cache_root(cache_dir: &Path) -> PathBuf {
    cache_dir.join("artwork").join("read")
}

// ---------------------------------------------------------------------------
// Archive entry manifests
// ---------------------------------------------------------------------------

/// Cached page entry of an archive work (`media.db:archive_entries`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntryRow {
    pub name: String,
    pub archive_index: i64,
    pub order_idx: i64,
    /// Uncompressed size when known (`0` for RAR listings).
    pub size: i64,
}

/// Load the cached page manifest for an archive work, ordered by `order_idx`.
pub async fn load_archive_entries(db: &Db, work_id: i64) -> AppResult<Vec<ArchiveEntryRow>> {
    let rows = sqlx::query(
        "SELECT entry_name, entry_index, order_idx, size FROM archive_entries
         WHERE work_id = ?1 AND is_dir = 0 ORDER BY order_idx ASC, id ASC",
    )
    .bind(work_id)
    .fetch_all(db.media())
    .await?;
    let mut entries = Vec::with_capacity(rows.len());
    for row in rows {
        entries.push(ArchiveEntryRow {
            name: row.try_get("entry_name")?,
            archive_index: row.try_get("entry_index")?,
            order_idx: row.try_get("order_idx")?,
            size: row.try_get("size")?,
        });
    }
    Ok(entries)
}

/// Replace the cached page manifest for an archive work.
pub async fn replace_archive_entries(
    db: &Db,
    work_id: i64,
    pages: &[ArchivePage],
) -> AppResult<()> {
    let mut tx = db.media().begin().await?;
    sqlx::query("DELETE FROM archive_entries WHERE work_id = ?1")
        .bind(work_id)
        .execute(&mut *tx)
        .await?;
    for page in pages {
        sqlx::query(
            "INSERT OR REPLACE INTO archive_entries
                (work_id, entry_name, entry_index, order_idx, size, compressed_size, crc, is_dir)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
        )
        .bind(work_id)
        .bind(&page.name)
        .bind(page.archive_index)
        .bind(page.order_idx)
        .bind(page.size)
        .bind(page.compressed_size)
        .bind(page.crc)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Chapter cache / read_chapters
// ---------------------------------------------------------------------------

/// One sanitized chapter row from `media.db:chapter_cache`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterCacheRow {
    pub title: String,
    pub content_html: String,
    pub word_count: i64,
}

/// Load one cached chapter for any work/source (local reflowable, AO3 import).
pub async fn load_chapter_cache(
    db: &Db,
    work_id: i64,
    chapter_idx: i64,
) -> AppResult<Option<ChapterCacheRow>> {
    let row = sqlx::query(
        "SELECT title, content_html, word_count FROM chapter_cache
         WHERE work_id = ?1 AND chapter_idx = ?2",
    )
    .bind(work_id)
    .bind(chapter_idx)
    .fetch_optional(db.media())
    .await?;
    match row {
        Some(row) => Ok(Some(ChapterCacheRow {
            title: row.try_get("title")?,
            content_html: row.try_get("content_html")?,
            word_count: row.try_get("word_count")?,
        })),
        None => Ok(None),
    }
}

/// Lightweight chapter index derived from `media.db:chapter_cache` when
/// `library.db:read_chapters` has not been populated yet.
pub async fn list_chapter_cache_index(db: &Db, work_id: i64) -> AppResult<Vec<(i64, String, i64)>> {
    let rows = sqlx::query(
        "SELECT chapter_idx, title, word_count FROM chapter_cache
         WHERE work_id = ?1 ORDER BY chapter_idx ASC",
    )
    .bind(work_id)
    .fetch_all(db.media())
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

/// Replace the chapter index + sanitized chapter cache for a work. Returns
/// `(chapter_count, total_word_count)`.
pub async fn replace_chapters(
    db: &Db,
    work_id: i64,
    chapters: &[ExtractedChapter],
) -> AppResult<(i64, i64)> {
    let now = now_ms();
    let mut total_words: i64 = 0;
    let mut library_tx = db.library().begin().await?;
    let mut media_tx = db.media().begin().await?;
    sqlx::query("DELETE FROM read_chapters WHERE work_id = ?1")
        .bind(work_id)
        .execute(&mut *library_tx)
        .await?;
    sqlx::query("DELETE FROM chapter_cache WHERE work_id = ?1")
        .bind(work_id)
        .execute(&mut *media_tx)
        .await?;
    for (index, chapter) in chapters.iter().enumerate() {
        let chapter_idx = i64::try_from(index).unwrap_or(i64::MAX);
        let content_hash = sha256_bytes_hex(chapter.html.as_bytes());
        sqlx::query(
            "INSERT INTO read_chapters (work_id, chapter_idx, title, word_count)
             VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(work_id)
        .bind(chapter_idx)
        .bind(&chapter.title)
        .bind(chapter.word_count)
        .execute(&mut *library_tx)
        .await?;
        sqlx::query(
            "INSERT OR REPLACE INTO chapter_cache
                (work_id, chapter_idx, title, content_html, content_hash, word_count, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        )
        .bind(work_id)
        .bind(chapter_idx)
        .bind(&chapter.title)
        .bind(&chapter.html)
        .bind(&content_hash)
        .bind(chapter.word_count)
        .bind(now)
        .execute(&mut *media_tx)
        .await?;
        total_words = total_words.saturating_add(chapter.word_count);
    }
    library_tx.commit().await?;
    media_tx.commit().await?;
    let chapter_count = i64::try_from(chapters.len()).unwrap_or(i64::MAX);
    Ok((chapter_count, total_words))
}

// ---------------------------------------------------------------------------
// EPUB / FB2 resources
// ---------------------------------------------------------------------------

/// Replace the stored resources (EPUB manifest items, FB2 binaries) for a work.
pub async fn replace_resources(
    db: &Db,
    work_id: i64,
    resources: &[ExtractedResource],
) -> AppResult<()> {
    let now = now_ms();
    let mut tx = db.media().begin().await?;
    sqlx::query("DELETE FROM epub_resources WHERE work_id = ?1")
        .bind(work_id)
        .execute(&mut *tx)
        .await?;
    for resource in resources {
        let mime = super::urlpath::normalized_mime_or_guess(&resource.mime, &resource.href)
            .unwrap_or_else(|| "application/octet-stream".to_owned());
        sqlx::query(
            "INSERT OR REPLACE INTO epub_resources (work_id, href, mime_type, content, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(work_id)
        .bind(&resource.href)
        .bind(&mime)
        .bind(&resource.bytes)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Resource hrefs stored for a work (for basename/decoded fallbacks and
/// rewrite verification).
pub async fn list_resource_hrefs(db: &Db, work_id: i64) -> AppResult<Vec<(String, String)>> {
    let rows = sqlx::query("SELECT href, mime_type FROM epub_resources WHERE work_id = ?1")
        .bind(work_id)
        .fetch_all(db.media())
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push((row.try_get("href")?, row.try_get("mime_type")?));
    }
    Ok(out)
}

/// Load one stored resource by exact href.
pub async fn load_resource(
    db: &Db,
    work_id: i64,
    href: &str,
) -> AppResult<Option<(String, Vec<u8>)>> {
    let row = sqlx::query(
        "SELECT mime_type, content FROM epub_resources WHERE work_id = ?1 AND href = ?2",
    )
    .bind(work_id)
    .bind(href)
    .fetch_optional(db.media())
    .await?;
    match row {
        Some(row) => Ok(Some((row.try_get("mime_type")?, row.try_get("content")?))),
        None => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// Rendered page cache (`media.db:page_cache`)
// ---------------------------------------------------------------------------

/// Load the cached rendered-page location for a PDF/DjVu work.
pub async fn load_page_cache(
    db: &Db,
    work_id: i64,
    page_idx: i64,
) -> AppResult<Option<(String, String)>> {
    let row = sqlx::query(
        "SELECT cache_path, mime_type FROM page_cache WHERE work_id = ?1 AND page_idx = ?2",
    )
    .bind(work_id)
    .bind(page_idx)
    .fetch_optional(db.media())
    .await?;
    match row {
        Some(row) => Ok(Some((
            row.try_get("cache_path")?,
            row.try_get("mime_type")?,
        ))),
        None => Ok(None),
    }
}

/// Record a rendered page in `media.db:page_cache`.
pub async fn save_page_cache(
    db: &Db,
    work_id: i64,
    page_idx: i64,
    cache_path: &str,
    mime_type: &str,
    width: Option<i64>,
    height: Option<i64>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO page_cache (work_id, page_idx, cache_path, mime_type, width, height, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(work_id, page_idx) DO UPDATE SET
            cache_path = excluded.cache_path,
            mime_type = excluded.mime_type,
            width = excluded.width,
            height = excluded.height,
            updated_at = excluded.updated_at",
    )
    .bind(work_id)
    .bind(page_idx)
    .bind(cache_path)
    .bind(mime_type)
    .bind(width)
    .bind(height)
    .bind(now_ms())
    .execute(db.media())
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Translation cache lookups (`library.db:translation_cache`)
// ---------------------------------------------------------------------------

/// Cached translated chapter content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationRow {
    pub content_html: String,
    pub target_language: String,
}

/// Look up a cached translation for `(work_id, chapter_idx, target_language)`;
/// matching normalizes BCP-47 tags, falls back to parent subtags, and prefers
/// the caller's custom route row over shared server-default rows (`0`).
pub async fn load_translation(
    db: &Db,
    work_id: i64,
    chapter_idx: i64,
    language: &str,
    account_id: i64,
) -> AppResult<Option<TranslationRow>> {
    use crate::read::translation_resolver::{language_fallbacks, normalized_target_fallback};
    let normalized = normalized_target_fallback(language);
    if normalized.is_empty() {
        return Ok(None);
    }
    let candidates = language_fallbacks(&normalized);
    let ph = crate::db::placeholders(4, candidates.len());
    let sql = format!(
        "SELECT content_html, target_language, scope_account_id, updated_at FROM translation_cache
         WHERE work_id = ?1 AND chapter_idx = ?2
           AND (scope_account_id = 0 OR scope_account_id = ?3)
           AND lower(replace(target_language, '_', '-')) IN ({ph})
         ORDER BY updated_at DESC"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(work_id)
        .bind(chapter_idx)
        .bind(account_id);
    for tag in &candidates {
        query = query.bind(tag);
    }
    let rows = query.fetch_all(db.library()).await?;
    let mut best: Option<((usize, i32), TranslationRow)> = None;
    for row in rows {
        let target_language: String = row.try_get("target_language")?;
        let scope_id: i64 = row.try_get("scope_account_id")?;
        let norm_row = normalized_target_fallback(&target_language);
        let rank = candidates
            .iter()
            .position(|tag| *tag == norm_row)
            .unwrap_or(usize::MAX);
        // Prefer caller's own custom route (`0`) over shared server-default (`1`).
        let scope_rank = if scope_id == account_id && account_id != 0 {
            0
        } else {
            1
        };
        if best
            .as_ref()
            .is_none_or(|(best_key, _)| (rank, scope_rank) < *best_key)
        {
            best = Some((
                (rank, scope_rank),
                TranslationRow {
                    content_html: row.try_get("content_html")?,
                    target_language: norm_row,
                },
            ));
        }
    }
    Ok(best.map(|(_, row)| row))
}

/// Chapter indices that have at least one cached translation (any language).
pub async fn translated_chapter_indices(db: &Db, work_id: i64) -> AppResult<HashSet<i64>> {
    let rows = sqlx::query("SELECT DISTINCT chapter_idx FROM translation_cache WHERE work_id = ?1")
        .bind(work_id)
        .fetch_all(db.library())
        .await?;
    let mut out = HashSet::new();
    for row in rows {
        out.insert(row.try_get::<i64, _>("chapter_idx")?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Artwork rows and cache integrity sets
// ---------------------------------------------------------------------------

/// One `media.db:artwork_cache` row for a Read cover/backdrop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtworkRow {
    pub content_hash: String,
    pub mime_type: String,
    pub palette_seed: Option<i64>,
    pub cache_path: String,
    pub source_path: String,
}

/// Load an artwork row for a Read work/series entry.
pub async fn load_artwork(
    db: &Db,
    entry_kind: &str,
    entry_id: i64,
    kind: &str,
) -> AppResult<Option<ArtworkRow>> {
    let row = sqlx::query(
        "SELECT content_hash, mime_type, palette_seed, cache_path, source_path FROM artwork_cache
         WHERE space = 'read' AND entry_kind = ?1 AND entry_id = ?2 AND kind = ?3",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .bind(kind)
    .fetch_optional(db.media())
    .await?;
    match row {
        Some(row) => Ok(Some(ArtworkRow {
            content_hash: row.try_get("content_hash")?,
            mime_type: row.try_get("mime_type")?,
            palette_seed: row.try_get("palette_seed")?,
            cache_path: row.try_get("cache_path")?,
            source_path: row.try_get("source_path")?,
        })),
        None => Ok(None),
    }
}

/// Set of Read entry ids that currently have artwork of a kind (used by the
/// scanner's cache-integrity check so a wiped `media.db` is repopulated on the
/// next scan even when file mtimes are unchanged).
pub async fn artwork_entry_ids(db: &Db, entry_kind: &str, kind: &str) -> AppResult<HashSet<i64>> {
    let rows = sqlx::query(
        "SELECT entry_id FROM artwork_cache
         WHERE space = 'read' AND entry_kind = ?1 AND kind = ?2",
    )
    .bind(entry_kind)
    .bind(kind)
    .fetch_all(db.media())
    .await?;
    let mut out = HashSet::new();
    for row in rows {
        out.insert(row.try_get::<i64, _>("entry_id")?);
    }
    Ok(out)
}

/// Counts of cached chapters per work (for scanner cache-integrity checks).
pub async fn chapter_cache_counts(db: &Db) -> AppResult<HashMap<i64, i64>> {
    let rows = sqlx::query("SELECT work_id, COUNT(*) AS n FROM chapter_cache GROUP BY work_id")
        .fetch_all(db.media())
        .await?;
    let mut out = HashMap::new();
    for row in rows {
        out.insert(
            row.try_get::<i64, _>("work_id")?,
            row.try_get::<i64, _>("n")?,
        );
    }
    Ok(out)
}

/// Counts of cached archive pages per work (for scanner cache-integrity checks).
pub async fn archive_entry_counts(db: &Db) -> AppResult<HashMap<i64, i64>> {
    let rows = sqlx::query(
        "SELECT work_id, COUNT(*) AS n FROM archive_entries WHERE is_dir = 0 GROUP BY work_id",
    )
    .fetch_all(db.media())
    .await?;
    let mut out = HashMap::new();
    for row in rows {
        out.insert(
            row.try_get::<i64, _>("work_id")?,
            row.try_get::<i64, _>("n")?,
        );
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Cleanup
// ---------------------------------------------------------------------------

fn remove_artwork_files(cache_dir: &Path, cache_paths: &[String]) {
    let root = cache_dir.join("artwork");
    for raw in cache_paths {
        let _ = crate::paths::remove_file_within(&root, Path::new(raw));
    }
}

/// Purge every media cache row/file belonging to one work (used on prune and
/// before re-extracting an updated work). Best-effort for cache files; DB
/// deletes are authoritative.
/// Purge rebuildable content caches of a work (archive entries, chapters,
/// resources, rendered pages) while **keeping** artwork/palette rows and
/// cached cover files. Used when a rescan must preserve an admin-applied
/// external cover.
pub async fn purge_work_content_keep_cover(
    db: &Db,
    cache_dir: &Path,
    work_id: i64,
) -> AppResult<()> {
    let mut tx = db.media().begin().await?;
    for statement in [
        "DELETE FROM archive_entries WHERE work_id = ?1",
        "DELETE FROM chapter_cache WHERE work_id = ?1",
        "DELETE FROM epub_resources WHERE work_id = ?1",
        "DELETE FROM page_cache WHERE work_id = ?1",
    ] {
        sqlx::query(statement)
            .bind(work_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    let pages_dir = work_pages_dir(cache_dir, work_id);
    if pages_dir.starts_with(cache_dir.join("pages")) {
        let _ = std::fs::remove_dir_all(&pages_dir);
    }
    Ok(())
}

async fn purge_entry_artwork_and_palette(
    db: &Db,
    cache_dir: &Path,
    entry_kind: &'static str,
    entry_id: i64,
) -> AppResult<()> {
    let art_paths: Vec<String> = sqlx::query(
        "SELECT cache_path FROM artwork_cache
         WHERE space = 'read' AND entry_kind = ?1 AND entry_id = ?2 AND cache_path <> ''",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .fetch_all(db.media())
    .await?
    .iter()
    .filter_map(|row| row.try_get::<String, _>("cache_path").ok())
    .collect();
    let mut tx = db.media().begin().await?;
    for statement in [
        "DELETE FROM artwork_cache WHERE space = 'read' AND entry_kind = ?1 AND entry_id = ?2",
        "DELETE FROM palette_cache WHERE space = 'read' AND entry_kind = ?1 AND entry_id = ?2",
    ] {
        sqlx::query(statement)
            .bind(entry_kind)
            .bind(entry_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    remove_artwork_files(cache_dir, &art_paths);
    Ok(())
}

/// Purge every rebuildable media cache row/file of a work, including artwork
/// and palette rows (error cleanup, prune).
pub async fn purge_work_media(db: &Db, cache_dir: &Path, work_id: i64) -> AppResult<()> {
    purge_work_content_keep_cover(db, cache_dir, work_id).await?;
    purge_entry_artwork_and_palette(db, cache_dir, "read_work", work_id).await
}

/// Delete local works whose `fs_path` is no longer discovered and purge their
/// media caches (cascade rows + cached files). Returns the number of pruned
/// works.
pub async fn prune_works(
    db: &Db,
    library_id: i64,
    works: &[(i64, String)],
    seen: &HashSet<String>,
    cache_dir: &Path,
) -> AppResult<u64> {
    let mut pruned = 0u64;
    for (work_id, fs_path) in works {
        if seen.contains(fs_path) {
            continue;
        }
        let deleted = sqlx::query("DELETE FROM read_works WHERE id = ?1 AND library_id = ?2")
            .bind(work_id)
            .bind(library_id)
            .execute(db.library())
            .await?;
        if deleted.rows_affected() > 0 {
            pruned += 1;
        }
        purge_work_media(db, cache_dir, *work_id).await?;
    }
    Ok(pruned)
}

/// Purge media cache rows/files for one series entry.
pub async fn purge_series_media(db: &Db, cache_dir: &Path, series_id: i64) -> AppResult<()> {
    purge_entry_artwork_and_palette(db, cache_dir, "read_series", series_id).await
}

/// Delete series rows of a library that no longer have any works (after
/// pruning), cleaning their cached artwork. Returns the deleted series ids.
pub async fn prune_empty_series(db: &Db, library_id: i64, cache_dir: &Path) -> AppResult<Vec<i64>> {
    let rows = sqlx::query(
        "SELECT s.id AS id FROM read_series s
         WHERE s.library_id = ?1
           AND NOT EXISTS (SELECT 1 FROM read_works w WHERE w.series_id = s.id)",
    )
    .bind(library_id)
    .fetch_all(db.library())
    .await?;
    let mut deleted = Vec::new();
    for row in rows {
        let id: i64 = row.try_get("id")?;
        sqlx::query("DELETE FROM read_series WHERE id = ?1")
            .bind(id)
            .execute(db.library())
            .await?;
        purge_series_media(db, cache_dir, id).await?;
        deleted.push(id);
    }
    Ok(deleted)
}
