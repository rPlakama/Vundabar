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

macro_rules! item_columns {
    () => {
        "id, library_id, series_id, season_id, kind, title, sort_title, year, season_number, episode_number, overview, duration_ms, rating, palette_seed, added_at, updated_at"
    };
}

const SELECT_ITEM_BY_ID: &str = concat!(
    "SELECT ",
    item_columns!(),
    " FROM watch_items WHERE id = ?1"
);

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

macro_rules! series_columns {
    () => {
        "id, library_id, title, sort_title, year, overview, rating, palette_seed, added_at, updated_at"
    };
}

const SELECT_SERIES_BY_ID: &str = concat!(
    "SELECT ",
    series_columns!(),
    " FROM watch_series WHERE id = ?1"
);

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

/// Authorized Watch media file metadata loaded with scope + ACL in one query.
#[derive(Debug, Clone)]
pub struct AuthorizedMediaFile {
    pub id: i64,
    pub item_id: i64,
    pub library_id: i64,
    pub fs_path: String,
    pub container: String,
    pub fs_size: i64,
}

const SELECT_AUTHORIZED_MEDIA_FILE: &str =
    "SELECT m.id, m.item_id, l.id AS library_id, m.fs_path, m.container, m.fs_size, l.space,
        EXISTS (
            SELECT 1 FROM account_library_access a
            WHERE a.account_id = ?2 AND a.library_id = l.id
        ) AS has_access
 FROM watch_media_files m
 JOIN watch_items i ON i.id = m.item_id
 JOIN libraries l ON l.id = i.library_id
 WHERE m.id = ?1";

/// Load a Watch media file and enforce `read:watch` scope + library ACL in a
/// single JOIN query against `library_ro()`.
///
/// Missing file/item/library or non-`watch` space returns `404`; a member
/// without library access returns `403`.
pub async fn load_authorized_media_file(
    db: &Db,
    auth: &AuthContext,
    media_file_id: i64,
) -> AppResult<AuthorizedMediaFile> {
    auth.require_scope(vundabar_types::ApiKeyScope::ReadWatch)?;
    let row = sqlx::query(SELECT_AUTHORIZED_MEDIA_FILE)
        .bind(media_file_id)
        .bind(auth.account.id)
        .fetch_optional(db.library_ro())
        .await?;
    let Some(row) = row else {
        return Err(AppError::not_found("media file not found"));
    };
    let space: String = row.try_get("space")?;
    if space != MediaSpace::Watch.as_str() {
        return Err(AppError::not_found("watch library not found"));
    }
    let has_access: i64 = row.try_get("has_access")?;
    if !auth.bypasses_library_acl() && has_access == 0 {
        return Err(AppError::forbidden(
            "you do not have access to this library",
        ));
    }
    Ok(AuthorizedMediaFile {
        id: row.try_get("id")?,
        item_id: row.try_get("item_id")?,
        library_id: row.try_get("library_id")?,
        fs_path: row.try_get("fs_path")?,
        container: row.try_get("container")?,
        fs_size: row.try_get("fs_size")?,
    })
}

/// Load one Watch item by id (404 when absent).
pub async fn load_item(db: &Db, item_id: i64) -> AppResult<WatchItemRow> {
    let row = sqlx::query(SELECT_ITEM_BY_ID)
        .bind(item_id)
        .fetch_optional(db.library_ro())
        .await?;
    match row {
        Some(row) => item_from_row(&row),
        None => Err(AppError::not_found("watch item not found")),
    }
}

/// Load one Watch series by id (404 when absent).
pub async fn load_series(db: &Db, series_id: i64) -> AppResult<WatchSeriesRow> {
    let row = sqlx::query(SELECT_SERIES_BY_ID)
        .bind(series_id)
        .fetch_optional(db.library_ro())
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
