//! Shared Read access primitives: load rows and enforce `read:read` scope +
//! library ACL for works, series and AO3-cached works. Every Read endpoint
//! (catalog, pages, chapters, resources, progress, annotations, translate,
//! AO3) resolves through here.

use sqlx::Row;
use vundabar_types::{MediaSpace, ReadFormat, ReadWorkKind, ReaderKind};

use crate::auth::acl::{AuthContext, LibraryRow, get_library, require_library_access};
use crate::db::Db;
use crate::error::{AppError, AppResult};

/// Raw `read_works` row.
#[derive(Debug, Clone)]
pub struct ReadWorkRow {
    pub id: i64,
    /// `None` for AO3-cached works (global across authenticated users).
    pub library_id: Option<i64>,
    pub series_id: Option<i64>,
    pub kind: String,
    pub format: String,
    pub title: String,
    pub sort_title: String,
    pub author: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub language: Option<String>,
    pub page_count: i64,
    pub chapter_count: i64,
    pub word_count: i64,
    pub palette_seed: Option<u32>,
    pub cover_rel: Option<String>,
    pub fs_path: Option<String>,
    pub fs_size: i64,
    pub fs_mtime_ns: i64,
    pub source: String,
    pub external_id: Option<String>,
    pub metadata_json: Option<String>,
    pub added_at: i64,
    pub updated_at: i64,
}

impl ReadWorkRow {
    /// Parsed work kind (falls back to `Novel`).
    #[must_use]
    pub fn work_kind(&self) -> ReadWorkKind {
        ReadWorkKind::parse(&self.kind).unwrap_or(ReadWorkKind::Novel)
    }

    /// Parsed source format (falls back to `Txt`).
    #[must_use]
    pub fn read_format(&self) -> ReadFormat {
        ReadFormat::parse(&self.format).unwrap_or(ReadFormat::Txt)
    }

    /// Reader family derived from the format.
    #[must_use]
    pub fn reader_kind(&self) -> ReaderKind {
        ReaderKind::for_format(self.read_format())
    }
}

/// Raw `read_series` row.
#[derive(Debug, Clone)]
pub struct ReadSeriesRow {
    pub id: i64,
    pub library_id: i64,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub palette_seed: Option<u32>,
    pub added_at: i64,
    pub updated_at: i64,
}

pub const WORK_COLUMNS: &str = "id, library_id, series_id, kind, format, title, sort_title, author, year, overview, language, page_count, chapter_count, word_count, palette_seed, cover_rel, fs_path, fs_size, fs_mtime_ns, source, external_id, metadata_json, added_at, updated_at";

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
            .map(|v| v as u32),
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

const SERIES_COLUMNS: &str =
    "id, library_id, title, sort_title, year, overview, palette_seed, added_at, updated_at";

fn series_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<ReadSeriesRow> {
    Ok(ReadSeriesRow {
        id: row.try_get("id")?,
        library_id: row.try_get("library_id")?,
        title: row.try_get("title")?,
        sort_title: row.try_get("sort_title")?,
        year: row.try_get("year")?,
        overview: row.try_get("overview")?,
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .map(|v| v as u32),
        added_at: row.try_get("added_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Load one work by id (404 when absent).
pub async fn load_work(db: &Db, work_id: i64) -> AppResult<ReadWorkRow> {
    let sql = format!("SELECT {WORK_COLUMNS} FROM read_works WHERE id = ?1");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(work_id)
        .fetch_optional(db.library())
        .await?;
    match row {
        Some(row) => work_from_row(&row),
        None => Err(AppError::not_found("read work not found")),
    }
}

/// Load one series by id (404 when absent).
pub async fn load_series(db: &Db, series_id: i64) -> AppResult<ReadSeriesRow> {
    let sql = format!("SELECT {SERIES_COLUMNS} FROM read_series WHERE id = ?1");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(series_id)
        .fetch_optional(db.library())
        .await?;
    match row {
        Some(row) => series_from_row(&row),
        None => Err(AppError::not_found("read series not found")),
    }
}

/// Require the `read:read` scope and library ACL for a Read library.
pub async fn require_read_library_access(
    db: &Db,
    auth: &AuthContext,
    library_id: i64,
) -> AppResult<LibraryRow> {
    auth.require_scope(vundabar_types::ApiKeyScope::ReadRead)?;
    let library = require_library_access(db, auth, library_id).await?;
    if library.space != MediaSpace::Read {
        return Err(AppError::not_found("read library not found"));
    }
    Ok(library)
}

/// Require access to a Read library by id and return its row.
pub async fn require_library_row(
    db: &Db,
    auth: &AuthContext,
    library_id: i64,
) -> AppResult<LibraryRow> {
    auth.require_scope(vundabar_types::ApiKeyScope::ReadRead)?;
    let library = get_library(db, library_id).await?;
    if library.space != MediaSpace::Read {
        return Err(AppError::not_found("read library not found"));
    }
    require_library_access(db, auth, library_id).await
}

/// Resolve a work + its library and enforce scope + ACL. AO3-cached works
/// (`library_id = None`) are visible to any authenticated account holding the
/// `read:read` scope.
pub async fn require_work_access(
    db: &Db,
    auth: &AuthContext,
    work_id: i64,
) -> AppResult<(ReadWorkRow, Option<LibraryRow>)> {
    auth.require_scope(vundabar_types::ApiKeyScope::ReadRead)?;
    let work = load_work(db, work_id).await?;
    match work.library_id {
        Some(library_id) => {
            let library = require_read_library_access(db, auth, library_id).await?;
            Ok((work, Some(library)))
        }
        None => Ok((work, None)),
    }
}

/// Resolve a series + its library and enforce scope + ACL.
pub async fn require_series_access(
    db: &Db,
    auth: &AuthContext,
    series_id: i64,
) -> AppResult<(ReadSeriesRow, LibraryRow)> {
    auth.require_scope(vundabar_types::ApiKeyScope::ReadRead)?;
    let series = load_series(db, series_id).await?;
    let library = require_read_library_access(db, auth, series.library_id).await?;
    Ok((series, library))
}
