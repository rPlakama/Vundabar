//! Row loaders shared by the playback planner, direct stream, subtitle and
//! font endpoints: media files, container streams, lazy `probe_version`
//! backfill, and route-id parsing.

use std::path::PathBuf;

use sqlx::Row;
use vundabar_probe::{PROBE_SCHEMA_VERSION, probe_path_fast};
use vundabar_types::WatchStreamDto;

use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::watch::scanner_persist::{insert_probed_streams, write_attachments};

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
    pub probe_version: i32,
    pub bit_rate: Option<i64>,
}

/// Raw `watch_streams` row.
#[derive(Debug, Clone, Default)]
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
    pub color_primaries: Option<String>,
    pub color_transfer: Option<String>,
    pub color_space: Option<String>,
    pub color_range: Option<String>,
    pub pix_fmt: Option<String>,
    pub bit_depth: Option<i32>,
    pub dv_profile: Option<i32>,
    pub dv_level: Option<i32>,
    pub dv_bl_compat_id: Option<i32>,
    pub dv_rpu_present: Option<bool>,
    pub dv_el_present: Option<bool>,
    pub dv_bl_present: Option<bool>,
    pub hdr_max_cll: Option<i32>,
    pub hdr_max_fall: Option<i32>,
    pub frame_rate: Option<String>,
    pub channel_layout: Option<String>,
    pub sample_rate: Option<i32>,
    pub audio_bit_depth: Option<i32>,
    pub audio_profile: Option<String>,
    pub spatial_format: Option<String>,
    pub is_lossless: Option<bool>,
}

impl StreamRow {
    /// Fine-grained HDR kind derived from Dolby Vision profile + `hdr_format`.
    #[must_use]
    pub fn hdr_kind(&self) -> Option<String> {
        if let Some(profile) = self.dv_profile {
            let kind =
                vundabar_probe::dovi::dovi_hdr_kind(profile, self.dv_bl_compat_id.unwrap_or(0));
            return Some(kind.to_owned());
        }
        self.hdr_format.clone()
    }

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
            hdr_kind: self.hdr_kind(),
            dv_profile: self.dv_profile,
            dv_level: self.dv_level,
            dv_bl_compat_id: self.dv_bl_compat_id,
            color_primaries: self.color_primaries.clone(),
            color_transfer: self.color_transfer.clone(),
            color_space: self.color_space.clone(),
            bit_depth: self.bit_depth,
            frame_rate: self.frame_rate.clone(),
            channel_layout: self.channel_layout.clone(),
            sample_rate: self.sample_rate,
            audio_profile: self.audio_profile.clone(),
            spatial_format: self.spatial_format.clone(),
            is_lossless: self.is_lossless,
        }
    }
}

const MEDIA_COLUMNS: &str = "id, item_id, library_id, fs_path, fs_size, container, duration_ms, width, height, video_codec, audio_codec, label, probe_version, bit_rate";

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
        probe_version: row.try_get("probe_version")?,
        bit_rate: row.try_get("bit_rate")?,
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

/// Lazily re-probe an existing media file on playback when `probe_version < PROBE_SCHEMA_VERSION`.
///
/// Strictly read-only on disk; preserves external subtitle rows (`is_external = 1`).
/// Returns `Ok(true)` if the row was refreshed, `Ok(false)` if already current or
/// if the file could not be re-probed (non-fatal: playback proceeds with existing metadata).
pub async fn ensure_fresh_probe(db: &Db, media: &mut MediaFileRow) -> AppResult<bool> {
    if media.probe_version >= PROBE_SCHEMA_VERSION {
        return Ok(false);
    }
    let path = PathBuf::from(&media.fs_path);
    let probed = match tokio::task::spawn_blocking(move || probe_path_fast(&path)).await {
        Ok(Ok(out)) => out,
        Ok(Err(err)) => {
            tracing::debug!(media_file_id = media.id, error = %err, "lazy re-probe skipped");
            return Ok(false);
        }
        Err(_) => return Ok(false),
    };

    let mut tx = db.library().begin().await?;
    sqlx::query("DELETE FROM watch_streams WHERE media_file_id = ?1 AND is_external = 0")
        .bind(media.id)
        .execute(&mut *tx)
        .await?;
    insert_probed_streams(&mut tx, &probed, media.id).await?;
    sqlx::query("DELETE FROM watch_attachments WHERE media_file_id = ?1")
        .bind(media.id)
        .execute(&mut *tx)
        .await?;
    write_attachments(&mut tx, &probed, media.id).await?;
    sqlx::query(
        "UPDATE watch_media_files SET probe_version = ?1, bit_rate = COALESCE(?2, bit_rate), probed_at = ?3
         WHERE id = ?4",
    )
    .bind(PROBE_SCHEMA_VERSION)
    .bind(probed.bit_rate)
    .bind(now_ms())
    .bind(media.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    db.bump_write_epoch();

    media.probe_version = PROBE_SCHEMA_VERSION;
    if probed.bit_rate.is_some() {
        media.bit_rate = probed.bit_rate;
    }
    Ok(true)
}

const STREAM_COLUMNS: &str = "stream_index, kind, codec, profile, language, title, width, height, channels, bitrate, level, is_default, is_forced, is_external, hdr_format, ext_path, color_primaries, color_transfer, color_space, color_range, pix_fmt, bit_depth, dv_profile, dv_level, dv_bl_compat_id, dv_rpu_present, dv_el_present, dv_bl_present, hdr_max_cll, hdr_max_fall, frame_rate, channel_layout, sample_rate, audio_bit_depth, audio_profile, spatial_format, is_lossless";

fn opt_bool(row: &sqlx::sqlite::SqliteRow, col: &str) -> Result<Option<bool>, sqlx::Error> {
    Ok(row.try_get::<Option<i64>, _>(col)?.map(|v| v != 0))
}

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
                color_primaries: row.try_get("color_primaries")?,
                color_transfer: row.try_get("color_transfer")?,
                color_space: row.try_get("color_space")?,
                color_range: row.try_get("color_range")?,
                pix_fmt: row.try_get("pix_fmt")?,
                bit_depth: row.try_get("bit_depth")?,
                dv_profile: row.try_get("dv_profile")?,
                dv_level: row.try_get("dv_level")?,
                dv_bl_compat_id: row.try_get("dv_bl_compat_id")?,
                dv_rpu_present: opt_bool(row, "dv_rpu_present")?,
                dv_el_present: opt_bool(row, "dv_el_present")?,
                dv_bl_present: opt_bool(row, "dv_bl_present")?,
                hdr_max_cll: row.try_get("hdr_max_cll")?,
                hdr_max_fall: row.try_get("hdr_max_fall")?,
                frame_rate: row.try_get("frame_rate")?,
                channel_layout: row.try_get("channel_layout")?,
                sample_rate: row.try_get("sample_rate")?,
                audio_bit_depth: row.try_get("audio_bit_depth")?,
                audio_profile: row.try_get("audio_profile")?,
                spatial_format: row.try_get("spatial_format")?,
                is_lossless: opt_bool(row, "is_lossless")?,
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
