//! Shared Read catalog queries: row loading, batched card enrichment (progress,
//! likes, tags, cover/palette caches), chapter summaries, bookmarks/annotations
//! and library-sequence neighbors.
//!
//! Everything here is batched (no per-row queries) and ACL-agnostic: callers
//! resolve libraries through `read::access` first, then pass the work rows in.
//! AO3-cached works (`library_id = None`) are represented on cards with
//! `library_id = 0` because the wire DTO uses a non-optional library id; they
//! are never returned by library-scoped listings.

use std::collections::{HashMap, HashSet};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::Row;
use vundabar_types::{
    AnnotationDto, BookmarkDto, NeighborsDto, PaletteScheme, ReadChapterSummary, ReadProgressDto,
    ReadSeriesSummary, ReadWorkCard,
};

use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::read::access::{ReadSeriesRow, ReadWorkRow};
use crate::read::series_order;

/// Works kept on the home "Continue reading" shelf etc.
pub const HOME_CONTINUE_LIMIT: usize = 12;
/// Works kept on the home "Recently added" shelf.
pub const HOME_RECENT_LIMIT: usize = 24;
/// Progress at/above this fraction counts as finished (excluded from continue).
pub const CONTINUE_MAX_PCT: f64 = 0.98;
/// Maximum page size for list endpoints.
pub const MAX_LIST_LIMIT: u32 = 100;

const WORK_COLUMNS: &str = "id, library_id, series_id, kind, format, title, sort_title, author, year, overview, language, page_count, chapter_count, word_count, palette_seed, cover_rel, fs_path, fs_size, fs_mtime_ns, source, external_id, metadata_json, added_at, updated_at";

/// Build `?N, ?N+1, ...` placeholders for a dynamic `IN (...)` list.
pub fn placeholders(start: usize, count: usize) -> String {
    (start..start + count)
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Clamp a requested page size into `1..=MAX_LIST_LIMIT`.
#[must_use]
pub fn clamp_limit(limit: Option<u32>, default: u32) -> u32 {
    limit.unwrap_or(default).clamp(1, MAX_LIST_LIMIT)
}

/// Decode one `read_works` row (same column list as `read::access`).
pub fn work_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<ReadWorkRow> {
    Ok(ReadWorkRow {
        id: row.try_get("id")?,
        library_id: row.try_get("library_id")?,
        series_id: row.try_get("series_id")?,
        kind: row.try_get("kind")?,
        format: row.try_get("format")?,
        title: row.try_get("title")?,
        sort_title: row.try_get("sort_title")?,
        author: row.try_get("author")?,
        year: row.try_get("year")?,
        overview: row.try_get("overview")?,
        language: row.try_get("language")?,
        page_count: row.try_get("page_count")?,
        chapter_count: row.try_get("chapter_count")?,
        word_count: row.try_get("word_count")?,
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .map(|value| value as u32),
        cover_rel: row.try_get("cover_rel")?,
        fs_path: row.try_get("fs_path")?,
        fs_size: row.try_get("fs_size")?,
        fs_mtime_ns: row.try_get("fs_mtime_ns")?,
        source: row.try_get("source")?,
        external_id: row.try_get("external_id")?,
        metadata_json: row.try_get("metadata_json")?,
        added_at: row.try_get("added_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Every work of a library (unordered; callers sort/filter as needed).
pub async fn list_library_works(db: &Db, library_id: i64) -> AppResult<Vec<ReadWorkRow>> {
    let sql = format!("SELECT {WORK_COLUMNS} FROM read_works WHERE library_id = ?1");
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(library_id)
        .fetch_all(db.library())
        .await?;
    rows.iter().map(work_from_row).collect()
}

/// Works of one series ordered by natural work key (then title, id).
pub async fn list_series_works(db: &Db, series_id: i64) -> AppResult<Vec<ReadWorkRow>> {
    let sql = format!("SELECT {WORK_COLUMNS} FROM read_works WHERE series_id = ?1");
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(series_id)
        .fetch_all(db.library())
        .await?;
    let mut works: Vec<ReadWorkRow> = rows.iter().map(work_from_row).collect::<AppResult<_>>()?;
    works.sort_by(|a, b| {
        natural_work_key(a)
            .cmp(&natural_work_key(b))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(works)
}

fn natural_work_key(work: &ReadWorkRow) -> String {
    if work.sort_title.trim().is_empty() {
        series_order::natural_key(&work.title)
    } else {
        work.sort_title.clone()
    }
}

// ---------------------------------------------------------------------------
// Keyset cursor helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CursorPayload {
    k: serde_json::Value,
    i: i64,
}

/// Encode a `(sort key, id)` keyset cursor as URL-safe base64 JSON.
#[must_use]
pub fn encode_cursor(key: serde_json::Value, id: i64) -> String {
    let payload = CursorPayload { k: key, i: id };
    match serde_json::to_vec(&payload) {
        Ok(bytes) => base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes),
        Err(_) => String::new(),
    }
}

/// Decode a keyset cursor; malformed cursors map to `400 bad_request`.
pub fn decode_cursor(raw: &str) -> AppResult<(serde_json::Value, i64)> {
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(raw.trim())
        .map_err(|_| AppError::bad_request("invalid cursor"))?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| AppError::bad_request("invalid cursor"))?;
    let key = value
        .get("k")
        .cloned()
        .ok_or_else(|| AppError::bad_request("invalid cursor"))?;
    let id = value
        .get("i")
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| AppError::bad_request("invalid cursor"))?;
    Ok((key, id))
}

pub use crate::read::cover_proxy::versioned_artwork_url;

/// Map of work id -> `content_hash` for works that have a cached cover row.
pub async fn cover_work_hashes(db: &Db, ids: &[i64]) -> AppResult<HashMap<i64, String>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let in_sql = placeholders(1, ids.len());
    let sql = format!(
        "SELECT entry_id, content_hash FROM artwork_cache WHERE space = 'read' AND entry_kind = 'read_work' AND kind = 'cover' AND entry_id IN ({in_sql})"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for id in ids {
        query = query.bind(*id);
    }
    let rows = query.fetch_all(db.media()).await?;
    let mut out = HashMap::with_capacity(rows.len());
    for row in rows {
        out.insert(
            row.try_get::<i64, _>("entry_id")?,
            row.try_get::<String, _>("content_hash")?,
        );
    }
    Ok(out)
}

/// Ids of the works in `ids` that have a cached cover row, for ACL/list
/// helpers that only need the boolean existence check.
pub async fn cover_work_ids(db: &Db, ids: &[i64]) -> AppResult<HashSet<i64>> {
    Ok(cover_work_hashes(db, ids).await?.into_keys().collect())
}

/// Content hash of the cached cover for a work/series entry, if any.
pub async fn cover_hash(db: &Db, entry_kind: &str, entry_id: i64) -> AppResult<Option<String>> {
    let found: Option<String> = sqlx::query_scalar(
        "SELECT content_hash FROM artwork_cache WHERE space = 'read' AND entry_kind = ?1 AND kind = 'cover' AND entry_id = ?2 LIMIT 1",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .fetch_optional(db.media())
    .await?;
    Ok(found)
}

/// Whether a cached cover exists for a work/series entry.
pub async fn has_cover(db: &Db, entry_kind: &str, entry_id: i64) -> AppResult<bool> {
    Ok(cover_hash(db, entry_kind, entry_id).await?.is_some())
}

// ---------------------------------------------------------------------------
// Batched card enrichment
// ---------------------------------------------------------------------------

/// Batched per-account/per-work state used to build [`ReadWorkCard`]s with a
/// constant number of queries.
#[derive(Debug, Default)]
pub struct CardContext {
    pub progress: HashMap<i64, ReadProgressDto>,
    pub liked: HashSet<i64>,
    pub tags: HashMap<i64, Vec<String>>,
    pub cover_hashes: HashMap<i64, String>,
    pub series_titles: HashMap<i64, String>,
}

/// Load progress, likes, tags, cover existence and series titles for `works`.
pub async fn load_card_context(
    db: &Db,
    account_id: i64,
    works: &[ReadWorkRow],
) -> AppResult<CardContext> {
    let mut ctx = CardContext::default();
    let mut work_ids: Vec<i64> = works.iter().map(|work| work.id).collect();
    work_ids.sort_unstable();
    work_ids.dedup();
    if work_ids.is_empty() {
        return Ok(ctx);
    }

    // Progress.
    let in_sql = placeholders(2, work_ids.len());
    let sql = format!(
        "SELECT work_id, chapter_idx, block_idx, char_offset, pct, page_idx, updated_at FROM read_progress WHERE account_id = ?1 AND work_id IN ({in_sql})"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(account_id);
    for id in &work_ids {
        query = query.bind(*id);
    }
    for row in query.fetch_all(db.library()).await? {
        let dto = ReadProgressDto {
            work_id: row.try_get("work_id")?,
            chapter_idx: row.try_get("chapter_idx")?,
            block_idx: row.try_get("block_idx")?,
            char_offset: row.try_get("char_offset")?,
            pct: row.try_get("pct")?,
            page_idx: row.try_get("page_idx")?,
            updated_at: row.try_get("updated_at")?,
        };
        ctx.progress.insert(dto.work_id, dto);
    }

    // Likes.
    let sql = format!(
        "SELECT entry_id FROM likes WHERE account_id = ?1 AND space = 'read' AND entry_id IN ({in_sql})"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(account_id);
    for id in &work_ids {
        query = query.bind(*id);
    }
    for row in query.fetch_all(db.library()).await? {
        ctx.liked.insert(row.try_get("entry_id")?);
    }

    // Tags.
    let in_sql = placeholders(1, work_ids.len());
    let sql = format!(
        "SELECT wt.work_id, t.name FROM read_work_tags wt JOIN read_tags t ON t.id = wt.tag_id WHERE wt.work_id IN ({in_sql}) ORDER BY t.name COLLATE NOCASE"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for id in &work_ids {
        query = query.bind(*id);
    }
    for row in query.fetch_all(db.library()).await? {
        let work_id: i64 = row.try_get("work_id")?;
        let name: String = row.try_get("name")?;
        ctx.tags.entry(work_id).or_default().push(name);
    }

    // Cover hashes (batch on media.db).
    ctx.cover_hashes = cover_work_hashes(db, &work_ids).await?;

    // Series titles.
    let mut series_ids: Vec<i64> = works.iter().filter_map(|work| work.series_id).collect();
    series_ids.sort_unstable();
    series_ids.dedup();
    if !series_ids.is_empty() {
        let in_sql = placeholders(1, series_ids.len());
        let sql = format!("SELECT id, title FROM read_series WHERE id IN ({in_sql})");
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for id in &series_ids {
            query = query.bind(*id);
        }
        for row in query.fetch_all(db.library()).await? {
            ctx.series_titles
                .insert(row.try_get("id")?, row.try_get("title")?);
        }
    }
    Ok(ctx)
}

/// Build one work card from loaded context.
#[must_use]
pub fn work_card(work: &ReadWorkRow, ctx: &CardContext) -> ReadWorkCard {
    let progress = ctx.progress.get(&work.id).cloned();
    let progress_pct = progress
        .as_ref()
        .map(|p| (p.pct.clamp(0.0, 1.0)) * 100.0)
        .unwrap_or(0.0);
    let cover_url = ctx
        .cover_hashes
        .get(&work.id)
        .map(|hash| versioned_artwork_url(format!("/api/v1/read/artwork/{}/cover", work.id), hash));
    let series_title = work
        .series_id
        .and_then(|series_id| ctx.series_titles.get(&series_id).cloned());
    ReadWorkCard {
        id: work.id,
        // AO3 works have no library; the wire DTO uses a non-optional id.
        library_id: work.library_id.unwrap_or(0),
        series_id: work.series_id,
        series_title,
        kind: work.work_kind(),
        format: work.read_format(),
        reader_kind: work.reader_kind(),
        title: work.title.clone(),
        author: work.author.clone(),
        year: work.year,
        overview: work.overview.clone(),
        page_count: work.page_count,
        chapter_count: work.chapter_count,
        word_count: work.word_count,
        palette_seed: work.palette_seed,
        cover_url,
        added_at: work.added_at,
        progress,
        progress_pct,
        liked: ctx.liked.contains(&work.id),
        tags: ctx.tags.get(&work.id).cloned().unwrap_or_default(),
    }
}

/// Build cards for a batch of work rows (constant query count).
pub async fn build_cards(
    db: &Db,
    account_id: i64,
    works: &[ReadWorkRow],
) -> AppResult<Vec<ReadWorkCard>> {
    if works.is_empty() {
        return Ok(Vec::new());
    }
    let ctx = load_card_context(db, account_id, works).await?;
    Ok(works.iter().map(|work| work_card(work, &ctx)).collect())
}

/// Build a single card (convenience wrapper).
pub async fn build_card(db: &Db, account_id: i64, work: &ReadWorkRow) -> AppResult<ReadWorkCard> {
    let ctx = load_card_context(db, account_id, std::slice::from_ref(work)).await?;
    Ok(work_card(work, &ctx))
}

/// Series summary with work count and cached cover URL.
pub async fn series_summary(db: &Db, series: &ReadSeriesRow) -> AppResult<ReadSeriesSummary> {
    let work_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM read_works WHERE series_id = ?1")
            .bind(series.id)
            .fetch_one(db.library())
            .await?;
    let cover = cover_hash(db, "read_series", series.id).await?;
    Ok(ReadSeriesSummary {
        id: series.id,
        library_id: series.library_id,
        title: series.title.clone(),
        sort_title: series.sort_title.clone(),
        year: series.year,
        overview: series.overview.clone(),
        cover_url: cover.map(|hash| {
            versioned_artwork_url(
                format!("/api/v1/read/artwork/series/{}/cover", series.id),
                &hash,
            )
        }),
        palette_seed: series.palette_seed,
        work_count,
        progress_pct: 0.0,
        added_at: series.added_at,
        updated_at: series.updated_at,
    })
}

// ---------------------------------------------------------------------------
// Palettes
// ---------------------------------------------------------------------------

/// Read a cached palette for one entry kind/id.
pub async fn palette_for(
    db: &Db,
    entry_kind: &str,
    entry_id: i64,
) -> AppResult<Option<PaletteScheme>> {
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT scheme_json FROM palette_cache WHERE space = 'read' AND entry_kind = ?1 AND entry_id = ?2",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .fetch_optional(db.media())
    .await?;
    match raw {
        Some(raw) => match serde_json::from_str::<PaletteScheme>(&raw) {
            Ok(scheme) => Ok(Some(scheme)),
            Err(err) => {
                tracing::warn!(
                    entry_kind,
                    entry_id,
                    error = %err,
                    "ignoring invalid palette_cache scheme_json"
                );
                Ok(None)
            }
        },
        None => Ok(None),
    }
}

/// Palette for a work (work palette, falling back to its series palette).
pub async fn work_palette(
    db: &Db,
    work_id: i64,
    series_id: Option<i64>,
) -> AppResult<Option<PaletteScheme>> {
    if let Some(scheme) = palette_for(db, "read_work", work_id).await? {
        return Ok(Some(scheme));
    }
    match series_id {
        Some(series_id) => palette_for(db, "read_series", series_id).await,
        None => Ok(None),
    }
}

/// Palette for a series (series palette, falling back to the first work that
/// has a cached palette).
pub async fn series_palette(
    db: &Db,
    series_id: i64,
    work_ids: &[i64],
) -> AppResult<Option<PaletteScheme>> {
    if let Some(scheme) = palette_for(db, "read_series", series_id).await? {
        return Ok(Some(scheme));
    }
    for work_id in work_ids {
        if let Some(scheme) = palette_for(db, "read_work", *work_id).await? {
            return Ok(Some(scheme));
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// Chapters, bookmarks, annotations
// ---------------------------------------------------------------------------

/// Chapter listing for a work plus per-chapter translation availability.
pub async fn load_chapters(db: &Db, work_id: i64) -> AppResult<Vec<ReadChapterSummary>> {
    let rows = sqlx::query(
        "SELECT chapter_idx, title, word_count FROM read_chapters WHERE work_id = ?1 ORDER BY chapter_idx ASC",
    )
    .bind(work_id)
    .fetch_all(db.library())
    .await?;
    let translated: Vec<i64> =
        sqlx::query_scalar("SELECT DISTINCT chapter_idx FROM translation_cache WHERE work_id = ?1")
            .bind(work_id)
            .fetch_all(db.library())
            .await?;
    let translated: HashSet<i64> = translated.into_iter().collect();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let index: i64 = row.try_get("chapter_idx")?;
        out.push(ReadChapterSummary {
            index,
            title: row.try_get("title")?,
            word_count: row.try_get("word_count")?,
            has_translation: translated.contains(&index),
        });
    }
    Ok(out)
}

/// Bookmarks for one account + work, newest first.
pub async fn load_bookmarks(db: &Db, account_id: i64, work_id: i64) -> AppResult<Vec<BookmarkDto>> {
    let rows = sqlx::query(
        "SELECT id, work_id, chapter_idx, block_idx, char_offset, pct, label, created_at FROM read_bookmarks WHERE account_id = ?1 AND work_id = ?2 ORDER BY created_at DESC, id DESC",
    )
    .bind(account_id)
    .bind(work_id)
    .fetch_all(db.library())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(BookmarkDto {
            id: row.try_get("id")?,
            work_id: row.try_get("work_id")?,
            chapter_idx: row.try_get("chapter_idx")?,
            block_idx: row.try_get("block_idx")?,
            char_offset: row.try_get("char_offset")?,
            pct: row.try_get("pct")?,
            label: row.try_get("label")?,
            created_at: row.try_get("created_at")?,
        });
    }
    Ok(out)
}

/// Annotations for one account + work in reading order.
pub async fn load_annotations(
    db: &Db,
    account_id: i64,
    work_id: i64,
) -> AppResult<Vec<AnnotationDto>> {
    let rows = sqlx::query(
        "SELECT id, work_id, chapter_idx, start_block, start_char, end_block, end_char, quote, note, color, created_at, updated_at FROM read_annotations WHERE account_id = ?1 AND work_id = ?2 ORDER BY chapter_idx ASC, start_block ASC, start_char ASC, id ASC",
    )
    .bind(account_id)
    .bind(work_id)
    .fetch_all(db.library())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(annotation_from_row(&row)?);
    }
    Ok(out)
}

/// Map one `read_annotations` row.
pub fn annotation_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<AnnotationDto> {
    Ok(AnnotationDto {
        id: row.try_get("id")?,
        work_id: row.try_get("work_id")?,
        chapter_idx: row.try_get("chapter_idx")?,
        start_block: row.try_get("start_block")?,
        start_char: row.try_get("start_char")?,
        end_block: row.try_get("end_block")?,
        end_char: row.try_get("end_char")?,
        quote: row.try_get("quote")?,
        note: row.try_get("note")?,
        color: row.try_get("color")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

// ---------------------------------------------------------------------------
// Neighbors: library sequence ordering
// ---------------------------------------------------------------------------

/// Ordering key for works within a library: `(series key, natural work key,
/// title)`. Series works share the series' natural `sort_title`; standalone
/// works use their own natural `sort_title`, so standalone works sort alongside
/// series by title while every series stays contiguous in volume/chapter order.
fn order_key(work: &ReadWorkRow, series_sort: &HashMap<i64, String>) -> (String, String, String) {
    let series_key = work
        .series_id
        .and_then(|series_id| series_sort.get(&series_id).cloned())
        .filter(|key| !key.trim().is_empty())
        .unwrap_or_else(|| natural_work_key(work));
    (
        series_key,
        natural_work_key(work),
        work.title.to_lowercase(),
    )
}

/// Compute the neighbor chain for a work. AO3 works (`library_id = None`) have
/// no library sequence: `index = 0`, `total = 1`, no neighbors.
pub async fn resolve_neighbors(
    db: &Db,
    account_id: i64,
    work: &ReadWorkRow,
) -> AppResult<NeighborsDto> {
    let Some(library_id) = work.library_id else {
        return Ok(NeighborsDto {
            prev_work: None,
            next_work: None,
            index: 0,
            total: 1,
        });
    };
    let works = list_library_works(db, library_id).await?;
    let series_rows = sqlx::query("SELECT id, sort_title FROM read_series WHERE library_id = ?1")
        .bind(library_id)
        .fetch_all(db.library())
        .await?;
    let mut series_sort: HashMap<i64, String> = HashMap::new();
    for row in series_rows {
        series_sort.insert(row.try_get("id")?, row.try_get("sort_title")?);
    }
    let mut ordered: Vec<&ReadWorkRow> = works.iter().collect();
    ordered.sort_by(|a, b| {
        order_key(a, &series_sort)
            .cmp(&order_key(b, &series_sort))
            .then_with(|| a.id.cmp(&b.id))
    });
    let total = i64::try_from(ordered.len()).unwrap_or(i64::MAX);
    let position = ordered
        .iter()
        .position(|candidate| candidate.id == work.id)
        .unwrap_or(0);
    let previous = position.checked_sub(1).and_then(|index| ordered.get(index));
    let next = ordered.get(position + 1);

    let mut rows: Vec<ReadWorkRow> = Vec::new();
    if let Some(prev) = previous {
        rows.push((*prev).clone());
    }
    if let Some(next) = next {
        rows.push((*next).clone());
    }
    let cards = build_cards(db, account_id, &rows).await?;
    let mut cards_iter = cards.into_iter();
    let prev_work = previous.and_then(|_| cards_iter.next());
    let next_work = next.and_then(|_| cards_iter.next());
    Ok(NeighborsDto {
        prev_work,
        next_work,
        index: i64::try_from(position).unwrap_or(i64::MAX),
        total,
    })
}

// ---------------------------------------------------------------------------
// Metadata provenance
// ---------------------------------------------------------------------------

/// Where a work's metadata came from: an explicit `metadata_source`/`provider`
/// key in `metadata_json`, else `ao3` for AO3-cached works.
#[must_use]
pub fn metadata_source(work: &ReadWorkRow) -> Option<String> {
    if let Some(raw) = &work.metadata_json
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(raw)
    {
        for key in ["metadata_source", "provider", "matched_provider"] {
            if let Some(found) = value
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                return Some(found.to_owned());
            }
        }
    }
    if work.source == "ao3" {
        Some("ao3".to_owned())
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Shared taxonomy / hashing helpers
// ---------------------------------------------------------------------------

/// Trim, drop empties, truncate and case-insensitively de-duplicate names
/// (authors/tags) while preserving first-seen order.
#[must_use]
pub fn normalize_names(values: &[String], max_items: usize, max_chars: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in values {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let name: String = trimmed.chars().take(max_chars).collect();
        if out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&name))
        {
            continue;
        }
        if out.len() >= max_items {
            break;
        }
        out.push(name);
    }
    out
}

/// Replace the `read_work_authors` links for one work, upserting `read_authors`.
pub async fn replace_work_authors(
    conn: &mut sqlx::SqliteConnection,
    work_id: i64,
    authors: &[String],
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM read_work_authors WHERE work_id = ?1")
        .bind(work_id)
        .execute(&mut *conn)
        .await?;
    for author in authors {
        sqlx::query("INSERT OR IGNORE INTO read_authors (name) VALUES (?1)")
            .bind(author)
            .execute(&mut *conn)
            .await?;
        let author_id: Option<i64> =
            sqlx::query_scalar("SELECT id FROM read_authors WHERE name = ?1 COLLATE NOCASE")
                .bind(author)
                .fetch_optional(&mut *conn)
                .await?;
        if let Some(author_id) = author_id {
            sqlx::query(
                "INSERT OR IGNORE INTO read_work_authors (work_id, author_id, role) VALUES (?1, ?2, 'author')",
            )
            .bind(work_id)
            .bind(author_id)
            .execute(&mut *conn)
            .await?;
        }
    }
    Ok(())
}

/// Replace the `read_work_tags` links for one work, upserting `read_tags`.
pub async fn replace_work_tags(
    conn: &mut sqlx::SqliteConnection,
    work_id: i64,
    tags: &[String],
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM read_work_tags WHERE work_id = ?1")
        .bind(work_id)
        .execute(&mut *conn)
        .await?;
    for tag in tags {
        sqlx::query("INSERT OR IGNORE INTO read_tags (name) VALUES (?1)")
            .bind(tag)
            .execute(&mut *conn)
            .await?;
        let tag_id: Option<i64> =
            sqlx::query_scalar("SELECT id FROM read_tags WHERE name = ?1 COLLATE NOCASE")
                .bind(tag)
                .fetch_optional(&mut *conn)
                .await?;
        if let Some(tag_id) = tag_id {
            sqlx::query("INSERT OR IGNORE INTO read_work_tags (work_id, tag_id) VALUES (?1, ?2)")
                .bind(work_id)
                .bind(tag_id)
                .execute(&mut *conn)
                .await?;
        }
    }
    Ok(())
}

/// Lowercase SHA-256 hex digest (content hashes for chapter/artwork caches).
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_round_trips_and_rejects_garbage() {
        let encoded = encode_cursor(serde_json::json!("hello world"), 42);
        let (key, id) = decode_cursor(&encoded).expect("decode");
        assert_eq!(key, serde_json::json!("hello world"));
        assert_eq!(id, 42);
        let encoded = encode_cursor(serde_json::json!(1234), 7);
        let (key, id) = decode_cursor(&encoded).expect("decode");
        assert_eq!(key.as_i64(), Some(1234));
        assert_eq!(id, 7);
        assert!(decode_cursor("not-base64!!").is_err());
        assert!(decode_cursor("aGVsbG8").is_err());
    }

    #[test]
    fn placeholders_and_limit_clamp() {
        assert_eq!(placeholders(2, 3), "?2, ?3, ?4");
        assert_eq!(placeholders(1, 1), "?1");
        assert_eq!(clamp_limit(None, 24), 24);
        assert_eq!(clamp_limit(Some(0), 24), 1);
        assert_eq!(clamp_limit(Some(500), 24), MAX_LIST_LIMIT);
    }
}
