//! Listen scanner persistence helpers: identity/taxonomy upserts, the
//! per-file track + audio-file write, aggregate refresh, orphan pruning and
//! cover-art candidate selection.
//!
//! Identity model (one audio file → one track row, kept stable across rescans
//! via `listen_audio_files.fs_path`):
//! * artists are keyed by `(library_id, sort_name)`; display name refreshed;
//! * albums by `(library_id, sort_title, coalesce(album_artist_id, 0))`;
//! * genres/tags are global name tables linked through `listen_track_genres`
//!   and `listen_track_tags` (genres are mirrored into tags so `@tag` search
//!   browsing works in the Listen space).
//!
//! All SQL is parameterized; values are bound, never interpolated.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use sqlx::{Row, Sqlite, Transaction};
use vundabar_probe::AudioProbeMeta;

use crate::db::Db;
use crate::error::{AppError, AppResult};

use super::artwork::AlbumCoverSource;
use super::discover::DiscoveredAudio;
use super::tags::EmbeddedTags;

/// Existing `listen_audio_files` row used for the incremental stat-gate.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExistingAudioFile {
    pub file_id: i64,
    pub track_id: i64,
    pub fs_size: i64,
    pub fs_mtime_ns: i64,
    pub probe_version: i32,
}

/// Probed metadata + embedded tags for one discovered file.
#[derive(Debug, Clone)]
pub(crate) struct ProbedAudio {
    pub meta: AudioProbeMeta,
    pub tags: EmbeddedTags,
}

/// Outcome of persisting one file.
#[derive(Debug, Clone, Copy)]
pub(crate) struct UpsertOutcome {
    pub created: bool,
    pub album_id: i64,
}

/// In-memory identity caches for one scan (avoids repeated lookups).
#[derive(Debug, Default)]
pub(crate) struct PersistCaches {
    /// `sort_name` → `(id, display name)`.
    artists: HashMap<String, (i64, String)>,
    /// `(album sort_title, album artist id)` → `(id, title)`.
    albums: HashMap<(String, i64), (i64, String)>,
    /// Lowercased genre name → id.
    genres: HashMap<String, i64>,
    /// Lowercased tag name → id.
    tags: HashMap<String, i64>,
}

/// Lowercased sort key used for `sort_name` / `sort_title` / `album_title`
/// identity.
#[must_use]
pub(crate) fn sort_key(value: &str) -> String {
    value.trim().to_lowercase()
}

fn clean_meta(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Load existing audio files for one library, keyed by canonical `fs_path`.
pub(crate) async fn load_existing_audio_files(
    db: &Db,
    library_id: i64,
) -> AppResult<HashMap<String, ExistingAudioFile>> {
    let rows = sqlx::query(
        "SELECT id, track_id, fs_path, fs_size, fs_mtime_ns, probe_version
         FROM listen_audio_files WHERE library_id = ?1",
    )
    .bind(library_id)
    .fetch_all(db.library_ro())
    .await?;
    let mut map = HashMap::with_capacity(rows.len());
    for row in rows {
        let fs_path: String = row.try_get("fs_path")?;
        map.insert(
            fs_path,
            ExistingAudioFile {
                file_id: row.try_get("id")?,
                track_id: row.try_get("track_id")?,
                fs_size: row.try_get("fs_size")?,
                fs_mtime_ns: row.try_get("fs_mtime_ns")?,
                probe_version: row.try_get("probe_version")?,
            },
        );
    }
    Ok(map)
}

/// Load identity caches for one library.
pub(crate) async fn load_caches(db: &Db, library_id: i64) -> AppResult<PersistCaches> {
    let mut caches = PersistCaches::default();
    for row in sqlx::query("SELECT id, sort_name, name FROM listen_artists WHERE library_id = ?1")
        .bind(library_id)
        .fetch_all(db.library_ro())
        .await?
    {
        caches.artists.insert(
            row.try_get("sort_name")?,
            (row.try_get("id")?, row.try_get("name")?),
        );
    }
    for row in sqlx::query(
        "SELECT id, sort_title, title, album_artist_id FROM listen_albums WHERE library_id = ?1",
    )
    .bind(library_id)
    .fetch_all(db.library_ro())
    .await?
    {
        let album_artist_id: i64 = row
            .try_get::<Option<i64>, _>("album_artist_id")?
            .unwrap_or(0);
        caches.albums.insert(
            (row.try_get("sort_title")?, album_artist_id),
            (row.try_get("id")?, row.try_get("title")?),
        );
    }
    for row in sqlx::query("SELECT id, name FROM listen_genres")
        .fetch_all(db.library_ro())
        .await?
    {
        caches.genres.insert(
            sort_key(&row.try_get::<String, _>("name")?),
            row.try_get("id")?,
        );
    }
    for row in sqlx::query("SELECT id, name FROM listen_tags")
        .fetch_all(db.library_ro())
        .await?
    {
        caches.tags.insert(
            sort_key(&row.try_get::<String, _>("name")?),
            row.try_get("id")?,
        );
    }
    Ok(caches)
}

/// Map every existing track id in a library to its album id (used when a file
/// disappears and its album must be re-aggregated / cover-refreshed).
pub(crate) async fn load_track_albums(
    db: &Db,
    library_id: i64,
) -> AppResult<HashMap<i64, Option<i64>>> {
    let rows = sqlx::query("SELECT id, album_id FROM listen_tracks WHERE library_id = ?1")
        .bind(library_id)
        .fetch_all(db.library_ro())
        .await?;
    let mut map = HashMap::with_capacity(rows.len());
    for row in rows {
        map.insert(row.try_get("id")?, row.try_get("album_id")?);
    }
    Ok(map)
}

async fn ensure_artist(
    tx: &mut Transaction<'_, Sqlite>,
    caches: &mut PersistCaches,
    library_id: i64,
    name: &str,
    now: i64,
) -> AppResult<i64> {
    let key = sort_key(name);
    if let Some((id, existing_name)) = caches.artists.get(&key) {
        let id = *id;
        if existing_name != name {
            sqlx::query("UPDATE listen_artists SET name = ?1, updated_at = ?2 WHERE id = ?3")
                .bind(name)
                .bind(now)
                .bind(id)
                .execute(&mut **tx)
                .await?;
            caches.artists.insert(key, (id, name.to_owned()));
        }
        return Ok(id);
    }
    sqlx::query(
        "INSERT INTO listen_artists (library_id, name, sort_name, added_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?4)
         ON CONFLICT(library_id, sort_name) DO NOTHING",
    )
    .bind(library_id)
    .bind(name)
    .bind(&key)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    let row =
        sqlx::query("SELECT id, name FROM listen_artists WHERE library_id = ?1 AND sort_name = ?2")
            .bind(library_id)
            .bind(&key)
            .fetch_one(&mut **tx)
            .await?;
    let id: i64 = row.try_get("id")?;
    let stored_name: String = row.try_get("name")?;
    if stored_name != name {
        sqlx::query("UPDATE listen_artists SET name = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(name)
            .bind(now)
            .bind(id)
            .execute(&mut **tx)
            .await?;
    }
    caches.artists.insert(key, (id, name.to_owned()));
    Ok(id)
}

async fn ensure_album(
    tx: &mut Transaction<'_, Sqlite>,
    caches: &mut PersistCaches,
    library_id: i64,
    album_artist_id: i64,
    title: &str,
    year: Option<i64>,
    now: i64,
) -> AppResult<i64> {
    let key = (sort_key(title), album_artist_id);
    if let Some((id, existing_title)) = caches.albums.get(&key) {
        let id = *id;
        if existing_title != title {
            sqlx::query("UPDATE listen_albums SET title = ?1, updated_at = ?2 WHERE id = ?3")
                .bind(title)
                .bind(now)
                .bind(id)
                .execute(&mut **tx)
                .await?;
            caches.albums.insert(key, (id, title.to_owned()));
        }
        return Ok(id);
    }
    sqlx::query(
        "INSERT INTO listen_albums (library_id, album_artist_id, title, sort_title, year, added_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
         ON CONFLICT DO NOTHING",
    )
    .bind(library_id)
    .bind(album_artist_id)
    .bind(title)
    .bind(&key.0)
    .bind(year)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    let row = sqlx::query(
        "SELECT id, title FROM listen_albums
         WHERE library_id = ?1 AND sort_title = ?2 AND coalesce(album_artist_id, 0) = ?3",
    )
    .bind(library_id)
    .bind(&key.0)
    .bind(album_artist_id)
    .fetch_one(&mut **tx)
    .await?;
    let id: i64 = row.try_get("id")?;
    let stored_title: String = row.try_get("title")?;
    if stored_title != title {
        sqlx::query("UPDATE listen_albums SET title = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(title)
            .bind(now)
            .bind(id)
            .execute(&mut **tx)
            .await?;
    }
    caches.albums.insert(key, (id, title.to_owned()));
    Ok(id)
}

async fn ensure_lookup(
    tx: &mut Transaction<'_, Sqlite>,
    table: &'static str,
    cache: &mut HashMap<String, i64>,
    name: &str,
) -> AppResult<i64> {
    let key = sort_key(name);
    if let Some(id) = cache.get(&key) {
        return Ok(*id);
    }
    let insert = format!("INSERT INTO {table} (name) VALUES (?1) ON CONFLICT(name) DO NOTHING");
    sqlx::query(sqlx::AssertSqlSafe(insert))
        .bind(name)
        .execute(&mut **tx)
        .await?;
    let select = format!("SELECT id FROM {table} WHERE name = ?1");
    let id: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(select))
        .bind(name)
        .fetch_one(&mut **tx)
        .await?;
    cache.insert(key, id);
    Ok(id)
}

fn to_i64(value: Option<u64>) -> Option<i64> {
    value.and_then(|v| i64::try_from(v).ok())
}

fn is_lossless(container: &str, codec: &str) -> bool {
    matches!(container, "flac" | "wav") || codec == "flac" || codec.starts_with("pcm")
}

/// Insert or update one track + its audio file + taxonomy links inside the
/// caller's transaction.
pub(crate) async fn upsert_file(
    tx: &mut Transaction<'_, Sqlite>,
    caches: &mut PersistCaches,
    library_id: i64,
    file: &DiscoveredAudio,
    probed: &ProbedAudio,
    existing: Option<ExistingAudioFile>,
    now: i64,
) -> AppResult<UpsertOutcome> {
    let meta = &probed.meta;
    let stem = file
        .abs_path
        .file_stem()
        .and_then(|value| value.to_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("Untitled");
    let title = clean_meta(&meta.title).unwrap_or(stem);
    let artist_name = clean_meta(&meta.artist)
        .or_else(|| clean_meta(&meta.album_artist))
        .unwrap_or("Unknown Artist");
    let album_artist_name = clean_meta(&meta.album_artist)
        .or_else(|| clean_meta(&meta.artist))
        .unwrap_or("Unknown Artist");
    let album_title = clean_meta(&meta.album).unwrap_or("Unknown Album");
    let duration_ms = meta.duration_ms.unwrap_or(0).max(0);
    let year = meta.year.map(i64::from);
    let track_no = meta.track_no.map(i64::from);
    let disc_no = i64::from(meta.disc_no.unwrap_or(1).max(1));
    let cover_offset = to_i64(meta.cover_offset);
    let cover_len = to_i64(meta.cover_len);
    let sample_rate = meta.sample_rate.map(i64::from);
    let channels = meta.channels.map(i64::from);
    let bits_per_sample = meta.bits_per_sample.map(i64::from);
    let bit_rate = meta
        .bit_rate
        .map(|value| i64::try_from(value).unwrap_or(i64::MAX));
    let lossless = i64::from(is_lossless(&meta.container, &meta.codec));

    let artist_id = ensure_artist(tx, caches, library_id, artist_name, now).await?;
    let album_artist_id = ensure_artist(tx, caches, library_id, album_artist_name, now).await?;
    let album_id = ensure_album(
        tx,
        caches,
        library_id,
        album_artist_id,
        album_title,
        year,
        now,
    )
    .await?;

    let (track_id, created) = match existing {
        Some(existing) => {
            sqlx::query(
                "UPDATE listen_tracks SET
                    album_id = ?1, artist_id = ?2, title = ?3, sort_title = ?4,
                    artist_name = ?5, album_artist_name = ?6, album_title = ?7,
                    disc_no = ?8, track_no = ?9, year = ?10, duration_ms = ?11,
                    isrc = ?12, mb_recording_id = ?13, mb_release_id = ?14, updated_at = ?15
                 WHERE id = ?16",
            )
            .bind(album_id)
            .bind(artist_id)
            .bind(title)
            .bind(sort_key(title))
            .bind(artist_name)
            .bind(album_artist_name)
            .bind(album_title)
            .bind(disc_no)
            .bind(track_no)
            .bind(year)
            .bind(duration_ms)
            .bind(meta.isrc.as_deref())
            .bind(meta.mb_recording_id.as_deref())
            .bind(meta.mb_release_id.as_deref())
            .bind(now)
            .bind(existing.track_id)
            .execute(&mut **tx)
            .await?;
            sqlx::query(
                "UPDATE listen_audio_files SET
                    fs_inode = ?1, fs_size = ?2, fs_mtime_ns = ?3, container = ?4, codec = ?5,
                    sample_rate = ?6, channels = ?7, bits_per_sample = ?8, bit_rate = ?9,
                    duration_ms = ?10, is_lossless = ?11, has_embedded_cover = ?12,
                    cover_offset = ?13, cover_len = ?14, probe_version = ?15, probed_at = ?16
                 WHERE id = ?17",
            )
            .bind(file.inode)
            .bind(file.size)
            .bind(file.mtime_ns)
            .bind(&meta.container)
            .bind(&meta.codec)
            .bind(sample_rate)
            .bind(channels)
            .bind(bits_per_sample)
            .bind(bit_rate)
            .bind(duration_ms)
            .bind(lossless)
            .bind(i64::from(meta.has_embedded_cover))
            .bind(cover_offset)
            .bind(cover_len)
            .bind(i64::from(vundabar_probe::PROBE_SCHEMA_VERSION))
            .bind(now)
            .bind(existing.file_id)
            .execute(&mut **tx)
            .await?;
            (existing.track_id, false)
        }
        None => {
            let inserted = sqlx::query(
                "INSERT INTO listen_tracks
                    (library_id, album_id, artist_id, title, sort_title, artist_name,
                     album_artist_name, album_title, disc_no, track_no, year, duration_ms,
                     isrc, mb_recording_id, mb_release_id, added_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16)",
            )
            .bind(library_id)
            .bind(album_id)
            .bind(artist_id)
            .bind(title)
            .bind(sort_key(title))
            .bind(artist_name)
            .bind(album_artist_name)
            .bind(album_title)
            .bind(disc_no)
            .bind(track_no)
            .bind(year)
            .bind(duration_ms)
            .bind(meta.isrc.as_deref())
            .bind(meta.mb_recording_id.as_deref())
            .bind(meta.mb_release_id.as_deref())
            .bind(now)
            .execute(&mut **tx)
            .await?;
            let track_id = inserted.last_insert_rowid();
            sqlx::query(
                "INSERT INTO listen_audio_files
                    (track_id, library_id, fs_path, fs_inode, fs_size, fs_mtime_ns, container,
                     codec, sample_rate, channels, bits_per_sample, bit_rate, duration_ms,
                     is_lossless, has_embedded_cover, cover_offset, cover_len, probe_version, probed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            )
            .bind(track_id)
            .bind(library_id)
            .bind(&file.abs_key)
            .bind(file.inode)
            .bind(file.size)
            .bind(file.mtime_ns)
            .bind(&meta.container)
            .bind(&meta.codec)
            .bind(sample_rate)
            .bind(channels)
            .bind(bits_per_sample)
            .bind(bit_rate)
            .bind(duration_ms)
            .bind(lossless)
            .bind(i64::from(meta.has_embedded_cover))
            .bind(cover_offset)
            .bind(cover_len)
            .bind(i64::from(vundabar_probe::PROBE_SCHEMA_VERSION))
            .bind(now)
            .execute(&mut **tx)
            .await?;
            (track_id, true)
        }
    };

    // Taxonomy: replace genre links (genres are mirrored into tags so `@tag`
    // search browsing finds Listen tracks; explicit TAG comments add tags).
    sqlx::query("DELETE FROM listen_track_genres WHERE track_id = ?1")
        .bind(track_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM listen_track_tags WHERE track_id = ?1")
        .bind(track_id)
        .execute(&mut **tx)
        .await?;
    for genre in &probed.tags.genres {
        let genre_id = ensure_lookup(tx, "listen_genres", &mut caches.genres, genre).await?;
        sqlx::query(
            "INSERT OR IGNORE INTO listen_track_genres (track_id, genre_id) VALUES (?1, ?2)",
        )
        .bind(track_id)
        .bind(genre_id)
        .execute(&mut **tx)
        .await?;
        let tag_id = ensure_lookup(tx, "listen_tags", &mut caches.tags, genre).await?;
        sqlx::query("INSERT OR IGNORE INTO listen_track_tags (track_id, tag_id) VALUES (?1, ?2)")
            .bind(track_id)
            .bind(tag_id)
            .execute(&mut **tx)
            .await?;
    }
    for tag in &probed.tags.tags {
        let tag_id = ensure_lookup(tx, "listen_tags", &mut caches.tags, tag).await?;
        sqlx::query("INSERT OR IGNORE INTO listen_track_tags (track_id, tag_id) VALUES (?1, ?2)")
            .bind(track_id)
            .bind(tag_id)
            .execute(&mut **tx)
            .await?;
    }

    Ok(UpsertOutcome { created, album_id })
}

/// Delete audio files whose paths disappeared; returns the removed track ids
/// and album ids that must be re-aggregated.
pub(crate) async fn delete_missing_files(
    db: &Db,
    missing: &[ExistingAudioFile],
    track_albums: &HashMap<i64, Option<i64>>,
) -> AppResult<(u64, HashSet<i64>)> {
    if missing.is_empty() {
        return Ok((0, HashSet::new()));
    }
    let mut removed_tracks = 0u64;
    let mut touched_albums = HashSet::new();
    let mut tx = db.library().begin().await?;
    for file in missing {
        sqlx::query("DELETE FROM listen_audio_files WHERE id = ?1")
            .bind(file.file_id)
            .execute(&mut *tx)
            .await?;
        let deleted = sqlx::query(
            "DELETE FROM listen_tracks WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM listen_audio_files f WHERE f.track_id = ?1)",
        )
        .bind(file.track_id)
        .execute(&mut *tx)
        .await?;
        if deleted.rows_affected() > 0 {
            removed_tracks = removed_tracks.saturating_add(1);
            if let Some(Some(album_id)) = track_albums.get(&file.track_id) {
                touched_albums.insert(*album_id);
            }
        }
    }
    tx.commit().await?;
    if removed_tracks > 0 {
        db.bump_write_epoch();
    }
    Ok((removed_tracks, touched_albums))
}

/// Recompute `track_count` / `duration_ms` / `disc_count` (and fill a missing
/// `year`) for every album in one library (single SQL statement).
pub(crate) async fn recompute_album_aggregates(
    db: &Db,
    library_id: i64,
    now: i64,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE listen_albums SET
            track_count = (SELECT count(*) FROM listen_tracks t WHERE t.album_id = listen_albums.id),
            duration_ms = (SELECT COALESCE(sum(t.duration_ms), 0) FROM listen_tracks t WHERE t.album_id = listen_albums.id),
            disc_count = (SELECT COALESCE(max(t.disc_no), 1) FROM listen_tracks t WHERE t.album_id = listen_albums.id),
            year = COALESCE((SELECT min(t.year) FROM listen_tracks t WHERE t.album_id = listen_albums.id AND t.year IS NOT NULL), year),
            updated_at = ?2
         WHERE library_id = ?1",
    )
    .bind(library_id)
    .bind(now)
    .execute(db.library())
    .await?;
    Ok(())
}

/// Delete orphan albums, artists, genres and tags after a scan; returns the
/// removed album ids so their cached artwork can be purged.
pub(crate) async fn prune_orphans(db: &Db, library_id: i64) -> AppResult<Vec<i64>> {
    let mut tx = db.library().begin().await?;
    let orphan_album_ids: Vec<i64> = sqlx::query_scalar(
        "SELECT a.id FROM listen_albums a
         WHERE a.library_id = ?1
           AND NOT EXISTS (SELECT 1 FROM listen_tracks t WHERE t.album_id = a.id)",
    )
    .bind(library_id)
    .fetch_all(&mut *tx)
    .await?;
    if !orphan_album_ids.is_empty() {
        for album_id in &orphan_album_ids {
            sqlx::query("DELETE FROM listen_albums WHERE id = ?1")
                .bind(album_id)
                .execute(&mut *tx)
                .await?;
        }
    }
    sqlx::query(
        "DELETE FROM listen_artists WHERE library_id = ?1
           AND NOT EXISTS (SELECT 1 FROM listen_tracks t WHERE t.artist_id = listen_artists.id)
           AND NOT EXISTS (SELECT 1 FROM listen_albums a WHERE a.album_artist_id = listen_artists.id)",
    )
    .bind(library_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM listen_genres WHERE NOT EXISTS (SELECT 1 FROM listen_track_genres tg WHERE tg.genre_id = listen_genres.id)",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM listen_tags WHERE NOT EXISTS (SELECT 1 FROM listen_track_tags tt WHERE tt.tag_id = listen_tags.id)",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if !orphan_album_ids.is_empty() {
        db.bump_write_epoch();
    }
    Ok(orphan_album_ids)
}

/// Cached cover rows for Listen albums: `album_id → (content_hash, cache_path)`.
pub(crate) async fn load_cover_artwork(db: &Db) -> AppResult<HashMap<i64, (String, String)>> {
    let rows = sqlx::query(
        "SELECT entry_id, content_hash, cache_path FROM artwork_cache
         WHERE space = 'listen' AND entry_kind = 'listen_album' AND kind = 'cover'",
    )
    .fetch_all(db.media())
    .await?;
    let mut map = HashMap::with_capacity(rows.len());
    for row in rows {
        map.insert(
            row.try_get("entry_id")?,
            (row.try_get("content_hash")?, row.try_get("cache_path")?),
        );
    }
    Ok(map)
}

/// Build the list of albums that need cover extraction this scan:
/// albums whose artwork row is missing or whose cached file vanished, plus
/// every album touched by this scan (new/changed/removed files).
pub(crate) async fn pending_cover_sources(
    db: &Db,
    library_id: i64,
    touched_albums: &HashSet<i64>,
    existing_artwork: &HashMap<i64, (String, String)>,
) -> AppResult<Vec<AlbumCoverSource>> {
    let rows = sqlx::query(
        "SELECT a.id AS album_id, f.fs_path, f.container, f.has_embedded_cover, f.cover_offset, f.cover_len
         FROM listen_albums a
         JOIN listen_tracks t ON t.album_id = a.id
         JOIN listen_audio_files f ON f.track_id = t.id
         WHERE a.library_id = ?1
         ORDER BY a.id ASC, (f.has_embedded_cover = 0) ASC, f.id ASC",
    )
    .bind(library_id)
    .fetch_all(db.library_ro())
    .await?;
    let mut candidates: HashMap<i64, AlbumCoverSource> = HashMap::new();
    for row in rows {
        let album_id: i64 = row.try_get("album_id")?;
        if candidates.contains_key(&album_id) {
            continue;
        }
        let Some(source) = album_source_from_row(&row)? else {
            continue;
        };
        candidates.insert(album_id, source);
    }
    let check_paths: Vec<(i64, PathBuf)> = candidates
        .keys()
        .filter_map(|&album_id| {
            if touched_albums.contains(&album_id) {
                return None;
            }
            let (_, cache_path) = existing_artwork.get(&album_id)?;
            (!cache_path.is_empty()).then(|| (album_id, PathBuf::from(cache_path)))
        })
        .collect();
    let existing_on_disk: HashSet<i64> = if check_paths.is_empty() {
        HashSet::new()
    } else {
        tokio::task::spawn_blocking(move || {
            check_paths
                .into_iter()
                .filter_map(|(album_id, path)| path.is_file().then_some(album_id))
                .collect()
        })
        .await
        .map_err(|err| AppError::internal(format!("artwork stat worker failed: {err}")))?
    };
    let mut sources: Vec<AlbumCoverSource> = Vec::new();
    for (album_id, source) in candidates {
        let needs_refresh = touched_albums.contains(&album_id)
            || match existing_artwork.get(&album_id) {
                Some((_, cache_path)) => {
                    cache_path.is_empty() || !existing_on_disk.contains(&album_id)
                }
                None => true,
            };
        if needs_refresh {
            sources.push(source);
        }
    }
    sources.sort_by_key(|source| source.album_id);
    Ok(sources)
}

/// Build one [`AlbumCoverSource`] from an album/audio-file join row.
pub(crate) fn album_source_from_row(
    row: &sqlx::sqlite::SqliteRow,
) -> AppResult<Option<AlbumCoverSource>> {
    let album_id: i64 = row.try_get("album_id")?;
    let fs_path: String = row.try_get("fs_path")?;
    let container: String = row.try_get("container")?;
    let has_embedded: i64 = row.try_get("has_embedded_cover")?;
    let cover_offset: Option<i64> = row.try_get("cover_offset")?;
    let cover_len: Option<i64> = row.try_get("cover_len")?;
    let audio_path = PathBuf::from(&fs_path);
    let Some(album_dir) = audio_path.parent().map(std::path::Path::to_path_buf) else {
        return Ok(None);
    };
    Ok(Some(AlbumCoverSource {
        album_id,
        audio_path,
        container,
        cover_offset: if has_embedded != 0 {
            cover_offset.and_then(|value| u64::try_from(value).ok())
        } else {
            None
        },
        cover_len: if has_embedded != 0 {
            cover_len.and_then(|value| u64::try_from(value).ok())
        } else {
            None
        },
        album_dir,
    }))
}
