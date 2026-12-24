//! Row loaders shared by the playback planner, direct stream, subtitle and
//! font endpoints: media files, container streams and route-id parsing.

use sqlx::Row;
use vundabar_types::WatchStreamDto;

use crate::db::Db;
use crate::error::{AppError, AppResult};

/// Raw `watch_media_files` row joined with nothing else.
#[derive(Debug, Clone)]
pub struct MediaFileRow {
    pub id: i64,
    pub item_id: i64,
    pub library_id: i64,
    pub fs_path: String,
    pub fs_size: i64,
    pub container: String,
    pub duration_ms: i64,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub label: Option<String>,
}

/// Raw `watch_streams` row.
#[derive(Debug, Clone)]
pub struct StreamRow {
    pub stream_index: i32,
    pub kind: String,
    pub codec: String,
    pub profile: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub channels: Option<i32>,
    pub bitrate: Option<i64>,
    pub level: Option<i32>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_external: bool,
    pub hdr_format: Option<String>,
    pub ext_path: Option<String>,
}

impl StreamRow {
    /// Wire DTO for this stream.
    #[must_use]
    pub fn to_dto(&self) -> WatchStreamDto {
        WatchStreamDto {
            index: self.stream_index,
            kind: self.kind.clone(),
            codec: self.codec.clone(),
            profile: self.profile.clone(),
            language: self.language.clone(),
            title: self.title.clone(),
            width: self.width,
            height: self.height,
            channels: self.channels,
            bitrate: self.bitrate,
            level: self.level,
            is_default: self.is_default,
            is_forced: self.is_forced,
            is_external: self.is_external,
            hdr_format: self.hdr_format.clone(),
        }
    }
}

const MEDIA_COLUMNS: &str = "id, item_id, library_id, fs_path, fs_size, container, duration_ms, width, height, video_codec, audio_codec, label";

fn media_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<MediaFileRow> {
    Ok(MediaFileRow {
        id: row.try_get("id")?,
        item_id: row.try_get("item_id")?,
        library_id: row.try_get("library_id")?,
        fs_path: row.try_get("fs_path")?,
        fs_size: row.try_get("fs_size")?,
        container: row.try_get("container")?,
        duration_ms: row.try_get("duration_ms")?,
        width: row.try_get("width")?,
        height: row.try_get("height")?,
        video_codec: row.try_get("video_codec")?,
        audio_codec: row.try_get("audio_codec")?,
        label: row.try_get("label")?,
    })
}

/// Load one media file by id (404 when absent).
pub async fn load_media_file(db: &Db, media_file_id: i64) -> AppResult<MediaFileRow> {
    let sql = format!("SELECT {MEDIA_COLUMNS} FROM watch_media_files WHERE id = ?1");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(media_file_id)
        .fetch_optional(db.library())
        .await?;
    match row {
        Some(row) => media_from_row(&row),
        None => Err(AppError::not_found("media file not found")),
    }
}

/// Load the primary (lowest-id) media file of a Watch item.
pub async fn load_primary_media_file(db: &Db, item_id: i64) -> AppResult<Option<MediaFileRow>> {
    let sql = format!(
        "SELECT {MEDIA_COLUMNS} FROM watch_media_files WHERE item_id = ?1 ORDER BY id LIMIT 1"
    );
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(item_id)
        .fetch_optional(db.library())
        .await?;
    row.as_ref().map(media_from_row).transpose()
}

const STREAM_COLUMNS: &str = "stream_index, kind, codec, profile, language, title, width, height, channels, bitrate, level, is_default, is_forced, is_external, hdr_format, ext_path";

/// Load every stream row of a media file, ordered by container index.
pub async fn load_streams(db: &Db, media_file_id: i64) -> AppResult<Vec<StreamRow>> {
    let sql = format!(
        "SELECT {STREAM_COLUMNS} FROM watch_streams WHERE media_file_id = ?1 ORDER BY stream_index"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(media_file_id)
        .fetch_all(db.library())
        .await?;
    rows.iter()
        .map(|row| {
            Ok(StreamRow {
                stream_index: row.try_get("stream_index")?,
                kind: row.try_get("kind")?,
                codec: row.try_get("codec")?,
                profile: row.try_get("profile")?,
                language: row.try_get("language")?,
                title: row.try_get("title")?,
                width: row.try_get("width")?,
                height: row.try_get("height")?,
                channels: row.try_get("channels")?,
                bitrate: row.try_get("bitrate")?,
                level: row.try_get("level")?,
                is_default: row.try_get::<i64, _>("is_default")? != 0,
                is_forced: row.try_get::<i64, _>("is_forced")? != 0,
                is_external: row.try_get::<i64, _>("is_external")? != 0,
                hdr_format: row.try_get("hdr_format")?,
                ext_path: row.try_get("ext_path")?,
            })
        })
        .collect()
}

/// Parse a positive integer route id with a typed `400 bad_request` envelope
/// instead of axum's plain-text `Path` rejection.
pub fn parse_id_i64(raw: &str, label: &str) -> AppResult<i64> {
    raw.trim()
        .parse::<i64>()
        .map_err(|_| AppError::bad_request(format!("invalid {label} id")))
}

/// Parse an integer route index (stream index / attachment index).
pub fn parse_index_i32(raw: &str, label: &str) -> AppResult<i32> {
    raw.trim()
        .parse::<i32>()
        .map_err(|_| AppError::bad_request(format!("invalid {label} index")))
}
