//! Watch scanner persistence: upsert series/season/item/media file/streams/
//! chapters/attachments/segments and taxonomy for one probed media file, and
//! record external subtitle sidecars. All writes target `library.db`; the
//! media root is read-only.

use std::collections::HashMap;
use std::path::Path;

use sqlx::Row;
use vundabar_probe::{ParsedKind, ProbeOutput, StreamKind, parse_watch_path};

use crate::db::now_ms;
use crate::error::AppResult;
use crate::watch::scanner_fs::{DiscoveredFile, ExistingFile};
use crate::watch::scanner_resolve::{
    Resolved, SeriesMeta, read_optional_nfo, resolve_episode, resolve_film,
};
use crate::watch::scanner_sidecars::{ExternalSub, collect_external_subtitles};
use crate::watch::scanner_taxonomy::replace_item_taxonomy;

/// Scan-scoped cache of already-upserted series/season IDs to eliminate
/// redundant per-episode upserts within one scan.
#[derive(Default)]
pub struct PersistCache {
    series_ids: HashMap<String, i64>,
    season_ids: HashMap<(i64, i32), i64>,
}

/// Filesystem sidecars (NFO + external subtitles) preloaded outside the SQLite
/// write transaction so no disk I/O happens while holding the DB writer lock.
pub struct PreparedPersist {
    resolved: Resolved,
    label: Option<String>,
    subtitles: Vec<ExternalSub>,
}

pub async fn prepare_persist(
    root: &Path,
    file: &DiscoveredFile,
    probe: &ProbeOutput,
) -> PreparedPersist {
    let parsed = parse_watch_path(Path::new(&file.rel_key));
    let rel_dir = file.rel_path.parent().unwrap_or_else(|| Path::new(""));
    let media_dir = root.join(rel_dir);
    let stem = file
        .rel_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");

    let resolved = match parsed.kind {
        ParsedKind::Film => {
            let mut movie = read_optional_nfo(&media_dir.join(format!("{stem}.nfo"))).await;
            if movie.is_none() {
                movie = read_optional_nfo(&media_dir.join("movie.nfo")).await;
            }
            resolve_film(&parsed, probe, movie.as_ref())
        }
        ParsedKind::Episode => {
            let episode_nfo = read_optional_nfo(&media_dir.join(format!("{stem}.nfo"))).await;
            let series_nfo = match parsed.series_dir.as_deref() {
                Some(series_dir) if !series_dir.is_empty() => {
                    read_optional_nfo(&root.join(series_dir).join("tvshow.nfo")).await
                }
                _ => None,
            };
            resolve_episode(&parsed, probe, episode_nfo.as_ref(), series_nfo.as_ref())
        }
    };
    let subtitles = collect_external_subtitles(root, &media_dir, stem).await;
    PreparedPersist {
        resolved,
        label: parsed.label,
        subtitles,
    }
}

pub struct PersistOutcome {
    pub item_id: i64,
    pub series_id: Option<i64>,
    /// `true` when a new item/media file row was created, `false` when an
    /// existing row was re-probed and updated.
    pub created: bool,
}

#[allow(
    clippy::too_many_arguments,
    reason = "transactional watch item upsert takes scan context and preloaded sidecars"
)]
pub async fn persist_probed_file_tx(
    conn: &mut sqlx::SqliteConnection,
    cache: &mut PersistCache,
    library_id: i64,
    existing: Option<&ExistingFile>,
    file: &DiscoveredFile,
    probe: &ProbeOutput,
    prepared: PreparedPersist,
    scan_ts: i64,
) -> AppResult<PersistOutcome> {
    let resolved = prepared.resolved;
    let now = now_ms();

    // --- series + season ---------------------------------------------------
    let series_id = match &resolved.series {
        Some(meta) => {
            if let Some(&cached) = cache.series_ids.get(&meta.sort_title) {
                Some(cached)
            } else {
                let id = upsert_series(conn, library_id, meta, scan_ts).await?;
                cache.series_ids.insert(meta.sort_title.clone(), id);
                Some(id)
            }
        }
        None => None,
    };
    let season_id = match (series_id, resolved.season_number) {
        (Some(series_id), Some(season_number)) => {
            if let Some(&cached) = cache.season_ids.get(&(series_id, season_number)) {
                Some(cached)
            } else {
                let id = upsert_season(conn, series_id, season_number).await?;
                cache.season_ids.insert((series_id, season_number), id);
                Some(id)
            }
        }
        _ => None,
    };

    // --- item --------------------------------------------------------------
    let (item_id, created) = match existing {
        Some(existing) => {
            // Preserve previously identified external metadata (title, sort_title,
            // year, overview, rating) when a rescan has no local NFO metadata.
            sqlx::query(
                "UPDATE watch_items SET
                    series_id = COALESCE(series_id, ?1),
                    season_id = COALESCE(season_id, ?2),
                    kind = ?3,
                    title = CASE WHEN overview IS NOT NULL AND trim(overview) != '' AND (?9 IS NULL OR trim(?9) = '') THEN title ELSE ?4 END,
                    sort_title = CASE WHEN overview IS NOT NULL AND trim(overview) != '' AND (?9 IS NULL OR trim(?9) = '') THEN sort_title ELSE ?5 END,
                    year = COALESCE(?6, year),
                    season_number = ?7,
                    episode_number = ?8,
                    overview = COALESCE(?9, overview),
                    duration_ms = ?10,
                    rating = COALESCE(?11, rating),
                    updated_at = ?12
                 WHERE id = ?13",
            )
            .bind(series_id)
            .bind(season_id)
            .bind(resolved.kind)
            .bind(&resolved.title)
            .bind(&resolved.sort_title)
            .bind(resolved.year)
            .bind(resolved.season_number)
            .bind(resolved.episode_number)
            .bind(&resolved.overview)
            .bind(probe.duration_ms)
            .bind(resolved.rating.map(f64::from))
            .bind(now)
            .bind(existing.item_id)
            .execute(&mut *conn)
            .await?;
            (existing.item_id, false)
        }
        None => {
            let row = sqlx::query(
                "INSERT INTO watch_items
                    (library_id, series_id, season_id, kind, title, sort_title, year,
                     season_number, episode_number, overview, duration_ms, rating,
                     palette_seed, added_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, ?13, ?13)
                 RETURNING id",
            )
            .bind(library_id)
            .bind(series_id)
            .bind(season_id)
            .bind(resolved.kind)
            .bind(&resolved.title)
            .bind(&resolved.sort_title)
            .bind(resolved.year)
            .bind(resolved.season_number)
            .bind(resolved.episode_number)
            .bind(&resolved.overview)
            .bind(probe.duration_ms)
            .bind(resolved.rating.map(f64::from))
            .bind(scan_ts)
            .fetch_one(&mut *conn)
            .await?;
            (row.try_get::<i64, _>("id")?, true)
        }
    };
    // Skip empty taxonomy deletes on newly inserted items; passing
    // `preserve_when_empty = true` also skips DELETEs for any empty taxonomy
    // group without changing behavior for either new or existing items.
    if !created
        || !resolved.genres.is_empty()
        || !resolved.tags.is_empty()
        || !resolved.studios.is_empty()
        || !resolved.people.is_empty()
    {
        replace_item_taxonomy(
            conn,
            item_id,
            &resolved.genres,
            &resolved.tags,
            &resolved.studios,
            &resolved.people,
            true,
        )
        .await?;
    }

    // --- media file --------------------------------------------------------
    let video = probe.video_stream();
    let audio = probe.audio_stream();
    let container = probe.container(&file.abs_path);
    let fs_size = file.size;
    let label = prepared.label;
    let media_file_id = match existing {
        Some(existing) => {
            sqlx::query(
                "UPDATE watch_media_files SET item_id = ?1, fs_inode = ?2, fs_size = ?3,
                    fs_mtime_ns = ?4, label = ?5, container = ?6, duration_ms = ?7,
                    width = ?8, height = ?9, video_codec = ?10, audio_codec = ?11, probed_at = ?12,
                    probe_version = ?13, bit_rate = ?14
                 WHERE id = ?15",
            )
            .bind(item_id)
            .bind(file.inode)
            .bind(fs_size)
            .bind(file.mtime_ns)
            .bind(&label)
            .bind(&container)
            .bind(probe.duration_ms)
            .bind(video.and_then(|v| v.width))
            .bind(video.and_then(|v| v.height))
            .bind(video.map(|v| v.codec.as_str()))
            .bind(audio.map(|a| a.codec.as_str()))
            .bind(now)
            .bind(vundabar_probe::PROBE_SCHEMA_VERSION)
            .bind(probe.bit_rate)
            .bind(existing.media_file_id)
            .execute(&mut *conn)
            .await?;
            existing.media_file_id
        }
        None => {
            let row = sqlx::query(
                "INSERT INTO watch_media_files
                    (item_id, library_id, fs_path, fs_inode, fs_size, fs_mtime_ns, label,
                     container, duration_ms, width, height, video_codec, audio_codec, probed_at,
                     probe_version, bit_rate)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                 RETURNING id",
            )
            .bind(item_id)
            .bind(library_id)
            .bind(&file.abs_key)
            .bind(file.inode)
            .bind(fs_size)
            .bind(file.mtime_ns)
            .bind(&label)
            .bind(&container)
            .bind(probe.duration_ms)
            .bind(video.and_then(|v| v.width))
            .bind(video.and_then(|v| v.height))
            .bind(video.map(|v| v.codec.as_str()))
            .bind(audio.map(|a| a.codec.as_str()))
            .bind(now)
            .bind(vundabar_probe::PROBE_SCHEMA_VERSION)
            .bind(probe.bit_rate)
            .fetch_one(&mut *conn)
            .await?;
            row.try_get::<i64, _>("id")?
        }
    };

    // --- child rows (replace on re-probe; brand-new rows have no children) -
    if !created {
        for table in [
            "watch_streams",
            "watch_chapters",
            "watch_attachments",
            "watch_segments",
        ] {
            let sql = format!("DELETE FROM {table} WHERE media_file_id = ?1");
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(media_file_id)
                .execute(&mut *conn)
                .await?;
        }
    }
    write_streams(conn, probe, media_file_id, &prepared.subtitles).await?;
    write_chapters_and_segments(conn, probe, media_file_id).await?;
    write_attachments(conn, probe, media_file_id).await?;

    Ok(PersistOutcome {
        item_id,
        series_id,
        created,
    })
}

async fn upsert_series(
    conn: &mut sqlx::SqliteConnection,
    library_id: i64,
    meta: &SeriesMeta,
    scan_ts: i64,
) -> AppResult<i64> {
    let row = sqlx::query(
        "INSERT INTO watch_series
            (library_id, title, sort_title, year, overview, rating, palette_seed, added_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?7)
         ON CONFLICT(library_id, sort_title) DO UPDATE SET
            title = CASE WHEN watch_series.overview IS NOT NULL AND trim(watch_series.overview) != '' AND (excluded.overview IS NULL OR trim(excluded.overview) = '') THEN watch_series.title ELSE excluded.title END,
            year = COALESCE(excluded.year, watch_series.year),
            overview = COALESCE(excluded.overview, watch_series.overview),
            rating = COALESCE(excluded.rating, watch_series.rating),
            updated_at = excluded.updated_at
         RETURNING id",
    )
    .bind(library_id)
    .bind(&meta.title)
    .bind(&meta.sort_title)
    .bind(meta.year)
    .bind(&meta.overview)
    .bind(meta.rating.map(f64::from))
    .bind(scan_ts)
    .fetch_one(&mut *conn)
    .await?;
    Ok(row.try_get("id")?)
}

async fn upsert_season(
    conn: &mut sqlx::SqliteConnection,
    series_id: i64,
    season_number: i32,
) -> AppResult<i64> {
    let title = if season_number == 0 {
        "Specials".to_owned()
    } else {
        format!("Season {season_number:02}")
    };
    let row = sqlx::query(
        "INSERT INTO watch_seasons (series_id, season_number, title, overview)
         VALUES (?1, ?2, ?3, NULL)
         ON CONFLICT(series_id, season_number) DO UPDATE SET title = excluded.title
         RETURNING id",
    )
    .bind(series_id)
    .bind(season_number)
    .bind(&title)
    .fetch_one(&mut *conn)
    .await?;
    Ok(row.try_get("id")?)
}

/// Insert all persistable embedded streams from `probe` into `watch_streams`.
/// Shared by the watch scanner and lazy playback re-probe backfill.
pub async fn insert_probed_streams(
    conn: &mut sqlx::SqliteConnection,
    probe: &ProbeOutput,
    media_file_id: i64,
) -> AppResult<()> {
    for stream in &probe.streams {
        if !stream.kind.is_persistable() {
            continue;
        }
        let t = &stream.tech;
        sqlx::query(
            "INSERT INTO watch_streams
                (media_file_id, stream_index, kind, codec, profile, language, title,
                 width, height, channels, bitrate, level, is_default, is_forced,
                 is_external, hdr_format, ext_path,
                 color_primaries, color_transfer, color_space, color_range, pix_fmt,
                 bit_depth, dv_profile, dv_level, dv_bl_compat_id, dv_rpu_present,
                 dv_el_present, dv_bl_present, hdr_max_cll, hdr_max_fall, frame_rate,
                 channel_layout, sample_rate, audio_bit_depth, audio_profile,
                 spatial_format, is_lossless)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 0, ?15, NULL,
                     ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30,
                     ?31, ?32, ?33, ?34, ?35, ?36)",
        )
        .bind(media_file_id)
        .bind(stream.index)
        .bind(stream.kind.as_str())
        .bind(&stream.codec)
        .bind(&stream.profile)
        .bind(&stream.language)
        .bind(&stream.title)
        .bind(stream.width)
        .bind(stream.height)
        .bind(stream.channels)
        .bind(stream.bit_rate)
        .bind(stream.level)
        .bind(i64::from(stream.is_default))
        .bind(i64::from(stream.is_forced))
        .bind(&stream.hdr_format)
        .bind(&t.color_primaries)
        .bind(&t.color_transfer)
        .bind(&t.color_space)
        .bind(&t.color_range)
        .bind(&t.pix_fmt)
        .bind(t.bit_depth)
        .bind(t.dv_profile)
        .bind(t.dv_level)
        .bind(t.dv_bl_compat_id)
        .bind(t.dv_rpu_present.map(i64::from))
        .bind(t.dv_el_present.map(i64::from))
        .bind(t.dv_bl_present.map(i64::from))
        .bind(t.hdr_max_cll)
        .bind(t.hdr_max_fall)
        .bind(&t.frame_rate)
        .bind(&t.channel_layout)
        .bind(t.sample_rate)
        .bind(t.audio_bit_depth)
        .bind(&t.audio_profile)
        .bind(&t.spatial_format)
        .bind(t.is_lossless.map(i64::from))
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

async fn write_streams(
    conn: &mut sqlx::SqliteConnection,
    probe: &ProbeOutput,
    media_file_id: i64,
    subtitles: &[ExternalSub],
) -> AppResult<()> {
    insert_probed_streams(conn, probe, media_file_id).await?;
    let base_index = probe.streams.iter().map(|s| s.index).max().unwrap_or(-1) + 1;
    for (offset, sub) in subtitles.iter().enumerate() {
        let next_index = base_index + i32::try_from(offset).unwrap_or(0);
        sqlx::query(
            "INSERT INTO watch_streams
                (media_file_id, stream_index, kind, codec, profile, language, title,
                 width, height, channels, bitrate, level, is_default, is_forced,
                 is_external, hdr_format, ext_path)
             VALUES (?1, ?2, 'subtitle', ?3, NULL, ?4, NULL, NULL, NULL, NULL, NULL, NULL, 0, 0, 1, NULL, ?5)",
        )
        .bind(media_file_id)
        .bind(next_index)
        .bind(sub.codec)
        .bind(&sub.language)
        .bind(&sub.path)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

pub fn classify_chapter_title(title: &str) -> Option<&'static str> {
    let lower = title.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    let has = |needle: &str| lower.contains(needle);
    if has("recap") || has("previously") {
        return Some("recap");
    }
    if has("opening")
        || has("intro")
        || lower == "op"
        || lower.starts_with("op ")
        || lower.starts_with("op.")
    {
        return Some("intro");
    }
    if has("ending")
        || has("closing")
        || has("outro")
        || has("end credits")
        || has("credits")
        || lower == "ed"
        || lower.starts_with("ed ")
    {
        return Some("outro");
    }
    if has("preview") || has("next episode") || has("next time") {
        return Some("preview");
    }
    None
}

async fn write_chapters_and_segments(
    conn: &mut sqlx::SqliteConnection,
    probe: &ProbeOutput,
    media_file_id: i64,
) -> AppResult<()> {
    let chapters = &probe.chapters;
    for (index, chapter) in chapters.iter().enumerate() {
        let end_ms = chapter.end_ms.or_else(|| {
            chapters
                .get(index + 1)
                .map(|next| next.start_ms)
                .or(Some(probe.duration_ms))
        });
        sqlx::query(
            "INSERT INTO watch_chapters (media_file_id, start_ms, end_ms, title) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(media_file_id)
        .bind(chapter.start_ms)
        .bind(end_ms)
        .bind(&chapter.title)
        .execute(&mut *conn)
        .await?;

        let Some(title) = chapter.title.as_deref() else {
            continue;
        };
        let Some(kind) = classify_chapter_title(title) else {
            continue;
        };
        let end_ms = end_ms.unwrap_or(probe.duration_ms);
        if end_ms <= chapter.start_ms {
            continue;
        }
        sqlx::query(
            "INSERT OR IGNORE INTO watch_segments (media_file_id, kind, start_ms, end_ms, source)
             VALUES (?1, ?2, ?3, ?4, 'auto')",
        )
        .bind(media_file_id)
        .bind(kind)
        .bind(chapter.start_ms)
        .bind(end_ms)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Insert all probed attachment streams (embedded subtitle fonts, covers)
/// into `watch_attachments`. Shared by the watch scanner and lazy playback
/// re-probe backfill.
pub async fn write_attachments(
    conn: &mut sqlx::SqliteConnection,
    probe: &ProbeOutput,
    media_file_id: i64,
) -> AppResult<()> {
    let attachments: Vec<_> = probe
        .streams
        .iter()
        .filter(|s| s.kind == StreamKind::Attachment)
        .collect();
    for (index, stream) in attachments.iter().enumerate() {
        let file_name = stream
            .file_name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| format!("attachment-{index}"));
        let mime_type = stream
            .mime_type
            .clone()
            .unwrap_or_else(|| "application/octet-stream".to_owned());
        sqlx::query(
            "INSERT OR REPLACE INTO watch_attachments
                (media_file_id, attachment_index, stream_index, file_name, mime_type)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(media_file_id)
        .bind(index as i64)
        .bind(stream.index)
        .bind(&file_name)
        .bind(&mime_type)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_chapter_titles() {
        assert_eq!(classify_chapter_title("Opening"), Some("intro"));
        assert_eq!(classify_chapter_title("Opening Credits"), Some("intro"));
        assert_eq!(classify_chapter_title("Intro"), Some("intro"));
        assert_eq!(classify_chapter_title("OP"), Some("intro"));
        assert_eq!(classify_chapter_title("Closing"), Some("outro"));
        assert_eq!(classify_chapter_title("Ending Credits"), Some("outro"));
        assert_eq!(classify_chapter_title("Outro"), Some("outro"));
        assert_eq!(classify_chapter_title("Recap"), Some("recap"));
        assert_eq!(classify_chapter_title("Previously On"), Some("recap"));
        assert_eq!(classify_chapter_title("Preview"), Some("preview"));
        assert_eq!(classify_chapter_title("Episode 2"), None);
        assert_eq!(classify_chapter_title(""), None);
    }
}
