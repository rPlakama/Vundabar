//! Shared Listen access primitives: row loaders plus `read:listen` scope and
//! library ACL enforcement for tracks, albums, artists, audio files and cover
//! art. Every Listen route resolves rows through this module so ACL isolation
//! cannot be forgotten on a new route.
//!
//! ACL semantics mirror Watch/Read: admins bypass per-library grants; members
//! only see libraries granted through `account_library_access`. Missing rows
//! and wrong-space ids return `404`; an ungranted Listen library returns `403`
//! (checked after the row exists so ids cannot be probed across spaces).

use std::collections::HashSet;

use sqlx::Row;
use vundabar_types::{ApiKeyScope, MediaSpace, PageInfo, PaletteScheme};

use crate::auth::acl::{AuthContext, LibraryRow, require_space_library_access};
use crate::db::Db;
use crate::error::{AppError, AppResult};

/// Cover URL for one album (`None` when no artwork row exists).
#[must_use]
pub fn album_cover_url(album_id: i64) -> String {
    format!("/api/v1/listen/artwork/albums/{album_id}/cover")
}

/// Stream URL for one `listen_audio_files` row.
#[must_use]
pub fn audio_stream_url(audio_file_id: i64) -> String {
    format!("/api/v1/listen/stream/direct/{audio_file_id}")
}

/// Raw `listen_tracks` row (joined with album artist name for detail views).
#[derive(Debug, Clone)]
pub struct ListenTrackRow {
    pub id: i64,
    pub library_id: i64,
    pub album_id: Option<i64>,
    pub artist_id: Option<i64>,
    pub title: String,
    pub sort_title: String,
    pub artist_name: String,
    pub album_artist_name: Option<String>,
    pub album_title: Option<String>,
    pub disc_no: i32,
    pub track_no: Option<i32>,
    pub year: Option<i32>,
    pub duration_ms: i64,
    pub overview: Option<String>,
    pub play_count: i64,
    pub last_played_at: Option<i64>,
    pub palette_seed: Option<u32>,
    pub added_at: i64,
}

const TRACK_COLUMNS: &str = "t.id, t.library_id, t.album_id, t.artist_id, t.title, t.sort_title, \
     coalesce(t.artist_name, 'Unknown Artist') AS artist_name, t.album_artist_name, \
     t.album_title, t.disc_no, t.track_no, t.year, t.duration_ms, t.overview, \
     t.play_count, t.last_played_at, t.palette_seed, t.added_at";

fn track_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<ListenTrackRow> {
    Ok(ListenTrackRow {
        id: row.try_get("id")?,
        library_id: row.try_get("library_id")?,
        album_id: row.try_get("album_id")?,
        artist_id: row.try_get("artist_id")?,
        title: row.try_get("title")?,
        sort_title: row.try_get("sort_title")?,
        artist_name: row.try_get("artist_name")?,
        album_artist_name: row.try_get("album_artist_name")?,
        album_title: row.try_get("album_title")?,
        disc_no: row.try_get::<i64, _>("disc_no")?.try_into().unwrap_or(1),
        track_no: row
            .try_get::<Option<i64>, _>("track_no")?
            .and_then(|value| i32::try_from(value).ok()),
        year: row
            .try_get::<Option<i64>, _>("year")?
            .and_then(|value| i32::try_from(value).ok()),
        duration_ms: row.try_get("duration_ms")?,
        overview: row.try_get("overview")?,
        play_count: row.try_get("play_count")?,
        last_played_at: row.try_get("last_played_at")?,
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .and_then(|value| u32::try_from(value).ok()),
        added_at: row.try_get("added_at")?,
    })
}

/// Raw `listen_albums` row.
#[derive(Debug, Clone)]
pub struct ListenAlbumRow {
    pub id: i64,
    pub library_id: i64,
    pub album_artist_id: Option<i64>,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i32>,
    pub release_date: Option<String>,
    pub release_type: Option<String>,
    pub track_count: i64,
    pub duration_ms: i64,
    pub mb_release_id: Option<String>,
    pub label: Option<String>,
    pub catalog_number: Option<String>,
    pub overview: Option<String>,
    pub palette_seed: Option<u32>,
    pub added_at: i64,
}

const ALBUM_COLUMNS: &str = "a.id, a.library_id, a.album_artist_id, a.title, a.sort_title, a.year, \
     a.release_date, a.release_type, a.track_count, a.duration_ms, a.mb_release_id, a.label, \
     a.catalog_number, a.overview, a.palette_seed, a.added_at";

fn album_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<ListenAlbumRow> {
    Ok(ListenAlbumRow {
        id: row.try_get("id")?,
        library_id: row.try_get("library_id")?,
        album_artist_id: row.try_get("album_artist_id")?,
        title: row.try_get("title")?,
        sort_title: row.try_get("sort_title")?,
        year: row
            .try_get::<Option<i64>, _>("year")?
            .and_then(|value| i32::try_from(value).ok()),
        release_date: row.try_get("release_date")?,
        release_type: row.try_get("release_type")?,
        track_count: row.try_get("track_count")?,
        duration_ms: row.try_get("duration_ms")?,
        mb_release_id: row.try_get("mb_release_id")?,
        label: row.try_get("label")?,
        catalog_number: row.try_get("catalog_number")?,
        overview: row.try_get("overview")?,
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .and_then(|value| u32::try_from(value).ok()),
        added_at: row.try_get("added_at")?,
    })
}

/// Raw `listen_artists` row.
#[derive(Debug, Clone)]
pub struct ListenArtistRow {
    pub id: i64,
    pub library_id: i64,
    pub name: String,
    pub sort_name: String,
    pub mb_artist_id: Option<String>,
    pub disambiguation: Option<String>,
    pub bio: Option<String>,
    pub palette_seed: Option<u32>,
}

const ARTIST_COLUMNS: &str = "ar.id, ar.library_id, ar.name, ar.sort_name, ar.mb_artist_id, \
     ar.disambiguation, ar.bio, ar.palette_seed";

fn artist_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<ListenArtistRow> {
    Ok(ListenArtistRow {
        id: row.try_get("id")?,
        library_id: row.try_get("library_id")?,
        name: row.try_get("name")?,
        sort_name: row.try_get("sort_name")?,
        mb_artist_id: row.try_get("mb_artist_id")?,
        disambiguation: row.try_get("disambiguation")?,
        bio: row.try_get("bio")?,
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .and_then(|value| u32::try_from(value).ok()),
    })
}

/// Raw `listen_audio_files` row used by track detail and streaming.
#[derive(Debug, Clone)]
pub struct ListenAudioFileRow {
    pub id: i64,
    pub track_id: i64,
    pub library_id: i64,
    pub fs_path: String,
    pub fs_size: i64,
    pub container: String,
    pub codec: String,
    pub sample_rate: Option<i32>,
    pub channels: Option<i32>,
    pub bits_per_sample: Option<i32>,
    pub bit_rate: Option<i64>,
    pub duration_ms: i64,
    pub is_lossless: bool,
    pub has_embedded_cover: bool,
    pub fs_mtime_ns: i64,
    pub probe_version: i32,
}

const AUDIO_COLUMNS: &str = "f.id, f.track_id, f.library_id, f.fs_path, f.fs_size, f.container, \
     f.codec, f.sample_rate, f.channels, f.bits_per_sample, f.bit_rate, f.duration_ms, \
     f.is_lossless, f.has_embedded_cover, f.fs_mtime_ns, f.probe_version";

fn audio_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<ListenAudioFileRow> {
    let into_i32 = |value: Option<i64>| value.and_then(|v| i32::try_from(v).ok());
    Ok(ListenAudioFileRow {
        id: row.try_get("id")?,
        track_id: row.try_get("track_id")?,
        library_id: row.try_get("library_id")?,
        fs_path: row.try_get("fs_path")?,
        fs_size: row.try_get("fs_size")?,
        container: row.try_get("container")?,
        codec: row.try_get("codec")?,
        sample_rate: into_i32(row.try_get::<Option<i64>, _>("sample_rate")?),
        channels: into_i32(row.try_get::<Option<i64>, _>("channels")?),
        bits_per_sample: into_i32(row.try_get::<Option<i64>, _>("bits_per_sample")?),
        bit_rate: row.try_get("bit_rate")?,
        duration_ms: row.try_get("duration_ms")?,
        is_lossless: row.try_get::<i64, _>("is_lossless")? != 0,
        has_embedded_cover: row.try_get::<i64, _>("has_embedded_cover")? != 0,
        fs_mtime_ns: row.try_get("fs_mtime_ns")?,
        probe_version: row
            .try_get::<i64, _>("probe_version")?
            .try_into()
            .unwrap_or(0),
    })
}

/// Authorized audio file metadata loaded with scope + space + ACL in one query.
#[derive(Debug, Clone)]
pub struct AuthorizedAudioFile {
    pub id: i64,
    pub track_id: i64,
    pub library_id: i64,
    pub fs_path: String,
    pub container: String,
}

const SELECT_AUTHORIZED_AUDIO_FILE: &str = "SELECT f.id, f.track_id, f.library_id, f.fs_path, \
     f.container, l.space, EXISTS (
         SELECT 1 FROM account_library_access a
         WHERE a.account_id = ?2 AND a.library_id = l.id
     ) AS has_access
 FROM listen_audio_files f
 JOIN libraries l ON l.id = f.library_id
 WHERE f.id = ?1";

/// Load one Listen audio file and enforce `read:listen` scope + library ACL in
/// a single JOIN query against `library_ro()`.
///
/// Missing file/library or a non-`listen` space returns `404`; a member
/// without a grant for the owning library returns `403`.
pub async fn load_authorized_audio_file(
    db: &Db,
    auth: &AuthContext,
    audio_file_id: i64,
) -> AppResult<AuthorizedAudioFile> {
    auth.require_scope(ApiKeyScope::ReadListen)?;
    let row = sqlx::query(SELECT_AUTHORIZED_AUDIO_FILE)
        .bind(audio_file_id)
        .bind(auth.account.id)
        .fetch_optional(db.library_ro())
        .await?;
    let Some(row) = row else {
        return Err(AppError::not_found("audio file not found"));
    };
    let space: String = row.try_get("space")?;
    if space != MediaSpace::Listen.as_str() {
        return Err(AppError::not_found("listen library not found"));
    }
    let has_access: i64 = row.try_get("has_access")?;
    if !auth.bypasses_library_acl() && has_access == 0 {
        return Err(AppError::forbidden(
            "you do not have access to this library",
        ));
    }
    Ok(AuthorizedAudioFile {
        id: row.try_get("id")?,
        track_id: row.try_get("track_id")?,
        library_id: row.try_get("library_id")?,
        fs_path: row.try_get("fs_path")?,
        container: row.try_get("container")?,
    })
}

/// Require `read:listen` + Listen library ACL for one library id.
pub async fn require_listen_library_access(
    db: &Db,
    auth: &AuthContext,
    library_id: i64,
) -> AppResult<LibraryRow> {
    require_space_library_access(db, auth, MediaSpace::Listen, library_id).await
}

/// Load one track by id (no ACL; callers must authorize).
pub async fn load_track(db: &Db, track_id: i64) -> AppResult<ListenTrackRow> {
    let sql = format!("SELECT {TRACK_COLUMNS} FROM listen_tracks t WHERE t.id = ?1");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(track_id)
        .fetch_optional(db.library_ro())
        .await?;
    match row {
        Some(row) => track_from_row(&row),
        None => Err(AppError::not_found("listen track not found")),
    }
}

/// Load one album by id (no ACL; callers must authorize).
pub async fn load_album(db: &Db, album_id: i64) -> AppResult<ListenAlbumRow> {
    let sql = format!("SELECT {ALBUM_COLUMNS} FROM listen_albums a WHERE a.id = ?1");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(album_id)
        .fetch_optional(db.library_ro())
        .await?;
    match row {
        Some(row) => album_from_row(&row),
        None => Err(AppError::not_found("listen album not found")),
    }
}

/// Load one artist by id (no ACL; callers must authorize).
pub async fn load_artist(db: &Db, artist_id: i64) -> AppResult<ListenArtistRow> {
    let sql = format!("SELECT {ARTIST_COLUMNS} FROM listen_artists ar WHERE ar.id = ?1");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(artist_id)
        .fetch_optional(db.library_ro())
        .await?;
    match row {
        Some(row) => artist_from_row(&row),
        None => Err(AppError::not_found("listen artist not found")),
    }
}

/// Resolve a track + its library and enforce `read:listen` scope + library ACL.
pub async fn require_track_access(
    db: &Db,
    auth: &AuthContext,
    track_id: i64,
) -> AppResult<(ListenTrackRow, LibraryRow)> {
    let track = load_track(db, track_id).await?;
    let library = require_listen_library_access(db, auth, track.library_id).await?;
    Ok((track, library))
}

/// Resolve an album + its library and enforce `read:listen` scope + library ACL.
pub async fn require_album_access(
    db: &Db,
    auth: &AuthContext,
    album_id: i64,
) -> AppResult<(ListenAlbumRow, LibraryRow)> {
    let album = load_album(db, album_id).await?;
    let library = require_listen_library_access(db, auth, album.library_id).await?;
    Ok((album, library))
}

/// Resolve an artist + its library and enforce `read:listen` scope + library ACL.
pub async fn require_artist_access(
    db: &Db,
    auth: &AuthContext,
    artist_id: i64,
) -> AppResult<(ListenArtistRow, LibraryRow)> {
    let artist = load_artist(db, artist_id).await?;
    let library = require_listen_library_access(db, auth, artist.library_id).await?;
    Ok((artist, library))
}

/// Primary (lowest-id) audio file for a track, loaded without ACL.
pub async fn primary_audio_file(db: &Db, track_id: i64) -> AppResult<Option<ListenAudioFileRow>> {
    let sql = format!(
        "SELECT {AUDIO_COLUMNS} FROM listen_audio_files f WHERE f.track_id = ?1 ORDER BY f.id ASC LIMIT 1"
    );
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(track_id)
        .fetch_optional(db.library_ro())
        .await?;
    match row {
        Some(row) => Ok(Some(audio_from_row(&row)?)),
        None => Ok(None),
    }
}

/// All audio files belonging to one track (tracks normally have one file).
pub async fn audio_files_for_track(db: &Db, track_id: i64) -> AppResult<Vec<ListenAudioFileRow>> {
    let sql = format!(
        "SELECT {AUDIO_COLUMNS} FROM listen_audio_files f WHERE f.track_id = ?1 ORDER BY f.id ASC"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(track_id)
        .fetch_all(db.library_ro())
        .await?;
    rows.iter().map(audio_from_row).collect()
}

/// Album ids in `album_ids` that have a cached `listen_album` cover row in
/// `media.db:artwork_cache` (one batched query, zero N+1).
pub async fn cover_album_ids(db: &Db, album_ids: &[i64]) -> AppResult<HashSet<i64>> {
    let mut covered = HashSet::new();
    let mut unique: Vec<i64> = album_ids.to_vec();
    unique.sort_unstable();
    unique.dedup();
    if unique.is_empty() {
        return Ok(covered);
    }
    const CHUNK: usize = 500;
    for chunk in unique.chunks(CHUNK) {
        let placeholders = crate::db::placeholders(1, chunk.len());
        let sql = format!(
            "SELECT entry_id FROM artwork_cache WHERE space = 'listen' AND entry_kind = 'listen_album' AND kind = 'cover' AND entry_id IN ({placeholders})"
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for &id in chunk {
            query = query.bind(id);
        }
        for row in query.fetch_all(db.media()).await? {
            covered.insert(row.try_get::<i64, _>("entry_id")?);
        }
    }
    Ok(covered)
}

/// Cached M3 palette scheme for one Listen album cover.
pub async fn album_palette(db: &Db, album_id: i64) -> AppResult<Option<PaletteScheme>> {
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT scheme_json FROM palette_cache WHERE space = 'listen' AND entry_kind = 'listen_album' AND entry_id = ?1",
    )
    .bind(album_id)
    .fetch_optional(db.media())
    .await?;
    match raw {
        Some(raw) => match serde_json::from_str::<PaletteScheme>(&raw) {
            Ok(scheme) => Ok(Some(scheme)),
            Err(err) => {
                tracing::warn!(
                    album_id,
                    error = %err,
                    "ignoring invalid Listen palette_cache scheme_json"
                );
                Ok(None)
            }
        },
        None => Ok(None),
    }
}

/// Batched palette lookup for several Listen albums (`media.db:palette_cache`,
/// one query). Invalid `scheme_json` rows are skipped with a warning.
pub async fn album_palettes(
    db: &Db,
    album_ids: &[i64],
) -> AppResult<std::collections::HashMap<i64, PaletteScheme>> {
    use std::collections::HashMap;
    let mut out = HashMap::new();
    let mut unique: Vec<i64> = album_ids.to_vec();
    unique.sort_unstable();
    unique.dedup();
    if unique.is_empty() {
        return Ok(out);
    }
    let placeholders = crate::db::placeholders(1, unique.len());
    let sql = format!(
        "SELECT entry_id, scheme_json FROM palette_cache WHERE space = 'listen' AND entry_kind = 'listen_album' AND entry_id IN ({placeholders})"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for &id in &unique {
        query = query.bind(id);
    }
    for row in query.fetch_all(db.media()).await? {
        let album_id: i64 = row.try_get("entry_id")?;
        let raw: String = row.try_get("scheme_json")?;
        match serde_json::from_str::<PaletteScheme>(&raw) {
            Ok(scheme) => {
                out.insert(album_id, scheme);
            }
            Err(err) => {
                tracing::warn!(
                    album_id,
                    error = %err,
                    "ignoring invalid Listen palette_cache scheme_json"
                );
            }
        }
    }
    Ok(out)
}

/// Build a [`PageInfo`] with the shared cursor/total fields.
#[must_use]
pub fn page_info(limit: u32, next_cursor: Option<String>, total: Option<i64>) -> PageInfo {
    PageInfo {
        limit,
        next_cursor,
        total,
    }
}
