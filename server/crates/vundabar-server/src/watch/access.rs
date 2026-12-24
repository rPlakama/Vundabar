//! Shared Watch access primitives: load rows and enforce `read:watch` scope +
//! library ACL for items and series. Every Watch endpoint (catalog, progress,
//! artwork, playback, trickplay, subtitles, streams) resolves through here so
//! ACL isolation cannot be forgotten on a new route.

use sqlx::Row;
use vundabar_types::{MediaSpace, WatchItemKind};

use crate::auth::acl::{AuthContext, LibraryRow, get_library, require_library_access};
use crate::db::Db;
use crate::error::{AppError, AppResult};

/// Raw `watch_items` row.
#[derive(Debug, Clone)]
pub struct WatchItemRow {
    pub id: i64,
    pub library_id: i64,
    pub series_id: Option<i64>,
    pub season_id: Option<i64>,
    pub kind: String,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i32>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub overview: Option<String>,
    pub duration_ms: i64,
    pub rating: Option<f32>,
    pub palette_seed: Option<u32>,
    pub added_at: i64,
    pub updated_at: i64,
}

impl WatchItemRow {
    /// Parse the item kind (falls back to `Film` for unexpected values).
    #[must_use]
    pub fn item_kind(&self) -> WatchItemKind {
        match self.kind.as_str() {
            "episode" => WatchItemKind::Episode,
            "extra" => WatchItemKind::Extra,
            _ => WatchItemKind::Film,
        }
    }
}

const ITEM_COLUMNS: &str = "id, library_id, series_id, season_id, kind, title, sort_title, year, season_number, episode_number, overview, duration_ms, rating, palette_seed, added_at, updated_at";

fn item_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<WatchItemRow> {
    Ok(WatchItemRow {
        id: row.try_get("id")?,
        library_id: row.try_get("library_id")?,
        series_id: row.try_get("series_id")?,
        season_id: row.try_get("season_id")?,
        kind: row.try_get("kind")?,
        title: row.try_get("title")?,
        sort_title: row.try_get("sort_title")?,
        year: row.try_get("year")?,
        season_number: row.try_get("season_number")?,
        episode_number: row.try_get("episode_number")?,
        overview: row.try_get("overview")?,
        duration_ms: row.try_get("duration_ms")?,
        rating: row.try_get::<Option<f64>, _>("rating")?.map(|v| v as f32),
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .map(|v| v as u32),
        added_at: row.try_get("added_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Raw `watch_series` row.
#[derive(Debug, Clone)]
pub struct WatchSeriesRow {
    pub id: i64,
    pub library_id: i64,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub rating: Option<f32>,
    pub palette_seed: Option<u32>,
    pub added_at: i64,
    pub updated_at: i64,
}

const SERIES_COLUMNS: &str =
    "id, library_id, title, sort_title, year, overview, rating, palette_seed, added_at, updated_at";

fn series_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<WatchSeriesRow> {
    Ok(WatchSeriesRow {
        id: row.try_get("id")?,
        library_id: row.try_get("library_id")?,
        title: row.try_get("title")?,
        sort_title: row.try_get("sort_title")?,
        year: row.try_get("year")?,
        overview: row.try_get("overview")?,
        rating: row.try_get::<Option<f64>, _>("rating")?.map(|v| v as f32),
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .map(|v| v as u32),
        added_at: row.try_get("added_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Load one Watch item by id (404 when absent).
pub async fn load_item(db: &Db, item_id: i64) -> AppResult<WatchItemRow> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM watch_items WHERE id = ?1");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(item_id)
        .fetch_optional(db.library())
        .await?;
    match row {
        Some(row) => item_from_row(&row),
        None => Err(AppError::not_found("watch item not found")),
    }
}

/// Load one Watch series by id (404 when absent).
pub async fn load_series(db: &Db, series_id: i64) -> AppResult<WatchSeriesRow> {
    let sql = format!("SELECT {SERIES_COLUMNS} FROM watch_series WHERE id = ?1");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(series_id)
        .fetch_optional(db.library())
        .await?;
    match row {
        Some(row) => series_from_row(&row),
        None => Err(AppError::not_found("watch series not found")),
    }
}

/// Require the `read:watch` scope and library ACL for a Watch library.
pub async fn require_watch_library_access(
    db: &Db,
    auth: &AuthContext,
    library_id: i64,
) -> AppResult<LibraryRow> {
    auth.require_scope(vundabar_types::ApiKeyScope::ReadWatch)?;
    let library = require_library_access(db, auth, library_id).await?;
    if library.space != MediaSpace::Watch {
        return Err(AppError::not_found("watch library not found"));
    }
    Ok(library)
}

/// Resolve an item + its library and enforce scope + ACL.
pub async fn require_item_access(
    db: &Db,
    auth: &AuthContext,
    item_id: i64,
) -> AppResult<(WatchItemRow, LibraryRow)> {
    let item = load_item(db, item_id).await?;
    let library = require_watch_library_access(db, auth, item.library_id).await?;
    Ok((item, library))
}

/// Resolve a series + its library and enforce scope + ACL.
pub async fn require_series_access(
    db: &Db,
    auth: &AuthContext,
    series_id: i64,
) -> AppResult<(WatchSeriesRow, LibraryRow)> {
    let series = load_series(db, series_id).await?;
    let library = require_watch_library_access(db, auth, series.library_id).await?;
    Ok((series, library))
}

/// Require access to a Watch library by id and return its row (scope checked).
pub async fn require_library_row(
    db: &Db,
    auth: &AuthContext,
    library_id: i64,
) -> AppResult<LibraryRow> {
    auth.require_scope(vundabar_types::ApiKeyScope::ReadWatch)?;
    let library = get_library(db, library_id).await?;
    if library.space != MediaSpace::Watch {
        return Err(AppError::not_found("watch library not found"));
    }
    require_library_access(db, auth, library_id).await
}
