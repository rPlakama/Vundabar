//! Batched Listen card builders: turn track / album / artist ids into the
//! stable wire DTOs (`ListenTrackCard`, `ListenAlbumCard`, `ListenArtistCard`)
//! with zero N+1 queries.
//!
//! Each builder runs one `library.db` query for the requested ids plus at most
//! one batched `media.db:artwork_cache` lookup to decide cover URLs, and keeps
//! the caller-supplied id order.

use std::collections::HashMap;

use sqlx::Row;
use vundabar_types::{ListenAlbumCard, ListenArtistCard, ListenTrackCard};

use crate::error::AppResult;
use crate::state::AppState;

use super::access::{ListenArtistRow, album_cover_url, audio_stream_url, cover_album_ids};

/// Load track cards for `track_ids` in exactly that order. Unknown ids are
/// skipped (they cannot be returned without an ACL check in the caller).
pub(crate) async fn track_cards(
    state: &AppState,
    account_id: i64,
    track_ids: &[i64],
) -> AppResult<Vec<ListenTrackCard>> {
    if track_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut unique: Vec<i64> = track_ids.to_vec();
    unique.sort_unstable();
    unique.dedup();
    let in_sql = crate::db::placeholders(2, unique.len());
    let sql = format!(
        "SELECT t.id, t.title, t.artist_id, coalesce(t.artist_name, 'Unknown Artist') AS artist_name,
                t.album_id, coalesce(t.album_title, a.title) AS album_title, t.duration_ms,
                t.track_no, t.disc_no, t.library_id,
                coalesce(t.palette_seed, a.palette_seed) AS palette_seed, t.added_at,
                (SELECT f.id FROM listen_audio_files f WHERE f.track_id = t.id ORDER BY f.id ASC LIMIT 1) AS audio_file_id,
                EXISTS (SELECT 1 FROM likes k WHERE k.account_id = ?1 AND k.space = 'listen' AND k.entry_id = t.id) AS liked
         FROM listen_tracks t
         LEFT JOIN listen_albums a ON a.id = t.album_id
         WHERE t.id IN ({in_sql})"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(account_id);
    for &id in &unique {
        query = query.bind(id);
    }
    let rows = query.fetch_all(state.db.library_ro()).await?;

    let mut album_ids: Vec<i64> = Vec::new();
    for row in &rows {
        if let Some(album_id) = row.try_get::<Option<i64>, _>("album_id")? {
            album_ids.push(album_id);
        }
    }
    let covered = cover_album_ids(&state.db, &album_ids).await?;

    let mut by_id: HashMap<i64, ListenTrackCard> = HashMap::with_capacity(rows.len());
    for row in &rows {
        let id: i64 = row.try_get("id")?;
        let album_id: Option<i64> = row.try_get("album_id")?;
        let audio_file_id: Option<i64> = row.try_get("audio_file_id")?;
        let cover_url = album_id
            .filter(|album_id| covered.contains(album_id))
            .map(album_cover_url);
        let card = ListenTrackCard {
            id,
            title: row.try_get("title")?,
            artist_id: row.try_get("artist_id")?,
            artist_name: row.try_get("artist_name")?,
            album_id,
            album_title: row.try_get("album_title")?,
            duration_ms: row.try_get("duration_ms")?,
            track_no: row
                .try_get::<Option<i64>, _>("track_no")?
                .and_then(|value| i32::try_from(value).ok()),
            disc_no: row.try_get::<i64, _>("disc_no")?.try_into().unwrap_or(1),
            library_id: row.try_get("library_id")?,
            cover_url,
            palette_seed: row
                .try_get::<Option<i64>, _>("palette_seed")?
                .and_then(|value| u32::try_from(value).ok()),
            liked: row.try_get::<i64, _>("liked")? != 0,
            audio_file_id,
            stream_url: audio_file_id.map(audio_stream_url),
            added_at: row.try_get("added_at")?,
        };
        by_id.insert(id, card);
    }
    Ok(track_ids
        .iter()
        .filter_map(|id| by_id.get(id).cloned())
        .collect())
}

/// Load album cards for `album_ids` in exactly that order.
pub(crate) async fn album_cards(
    state: &AppState,
    album_ids: &[i64],
) -> AppResult<Vec<ListenAlbumCard>> {
    if album_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut unique: Vec<i64> = album_ids.to_vec();
    unique.sort_unstable();
    unique.dedup();
    let in_sql = crate::db::placeholders(1, unique.len());
    let sql = format!(
        "SELECT a.id, a.title, a.album_artist_id AS artist_id,
                coalesce(ar.name, 'Unknown Artist') AS artist_name,
                a.year, a.track_count, a.duration_ms, a.library_id,
                coalesce(a.palette_seed, ar.palette_seed) AS palette_seed, a.added_at
         FROM listen_albums a
         LEFT JOIN listen_artists ar ON ar.id = a.album_artist_id
         WHERE a.id IN ({in_sql})"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for &id in &unique {
        query = query.bind(id);
    }
    let rows = query.fetch_all(state.db.library_ro()).await?;
    let covered = cover_album_ids(&state.db, &unique).await?;

    let mut by_id: HashMap<i64, ListenAlbumCard> = HashMap::with_capacity(rows.len());
    for row in &rows {
        let id: i64 = row.try_get("id")?;
        let card = ListenAlbumCard {
            id,
            title: row.try_get("title")?,
            artist_id: row.try_get("artist_id")?,
            artist_name: row.try_get("artist_name")?,
            year: row
                .try_get::<Option<i64>, _>("year")?
                .and_then(|value| i32::try_from(value).ok()),
            track_count: row.try_get("track_count")?,
            duration_ms: row.try_get("duration_ms")?,
            library_id: row.try_get("library_id")?,
            cover_url: covered.contains(&id).then(|| album_cover_url(id)),
            palette_seed: row
                .try_get::<Option<i64>, _>("palette_seed")?
                .and_then(|value| u32::try_from(value).ok()),
            added_at: row.try_get("added_at")?,
        };
        by_id.insert(id, card);
    }
    Ok(album_ids
        .iter()
        .filter_map(|id| by_id.get(id).cloned())
        .collect())
}

/// Build one artist card (counts + representative album cover).
pub(crate) async fn artist_card(
    state: &AppState,
    artist: &ListenArtistRow,
) -> AppResult<ListenArtistCard> {
    let row = sqlx::query(
        "SELECT (SELECT count(*) FROM listen_albums a WHERE a.album_artist_id = ?1) AS album_count,
                (SELECT count(*) FROM listen_tracks t WHERE t.artist_id = ?1) AS track_count",
    )
    .bind(artist.id)
    .fetch_one(state.db.library_ro())
    .await?;
    let mut card = ListenArtistCard {
        id: artist.id,
        name: artist.name.clone(),
        library_id: artist.library_id,
        album_count: row.try_get("album_count")?,
        track_count: row.try_get("track_count")?,
        cover_url: None,
        palette_seed: artist.palette_seed,
    };
    // Representative artwork: first album (year, title, id) with a cached cover;
    // palette falls back to the first album with a palette seed.
    let albums: Vec<(i64, Option<i64>)> = sqlx::query_as(
        "SELECT id, palette_seed FROM listen_albums WHERE album_artist_id = ?1
         ORDER BY (year IS NULL), year, sort_title, id",
    )
    .bind(artist.id)
    .fetch_all(state.db.library_ro())
    .await?;
    let album_ids: Vec<i64> = albums.iter().map(|(id, _)| *id).collect();
    let covered = cover_album_ids(&state.db, &album_ids).await?;
    if card.palette_seed.is_none() {
        card.palette_seed = albums
            .iter()
            .find_map(|(_, seed)| seed.and_then(|value| u32::try_from(value).ok()));
    }
    if let Some((album_id, _)) = albums.iter().find(|(id, _)| covered.contains(id)) {
        card.cover_url = Some(album_cover_url(*album_id));
    }
    Ok(card)
}

/// Load artist cards for `artist_ids` in exactly that order with zero N+1
/// queries (counts + representative album cover/palette batched).
pub(crate) async fn artist_cards(
    state: &AppState,
    artist_ids: &[i64],
) -> AppResult<Vec<ListenArtistCard>> {
    if artist_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut unique: Vec<i64> = artist_ids.to_vec();
    unique.sort_unstable();
    unique.dedup();
    let in_sql = crate::db::placeholders(1, unique.len());
    let sql = format!(
        "SELECT ar.id, ar.name, ar.library_id, ar.palette_seed,
                (SELECT count(*) FROM listen_albums a WHERE a.album_artist_id = ar.id) AS album_count,
                (SELECT count(*) FROM listen_tracks t WHERE t.artist_id = ar.id) AS track_count
         FROM listen_artists ar
         WHERE ar.id IN ({in_sql})"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for &id in &unique {
        query = query.bind(id);
    }
    let rows = query.fetch_all(state.db.library_ro()).await?;

    let albums_sql = format!(
        "SELECT album_artist_id, id, palette_seed
         FROM listen_albums
         WHERE album_artist_id IN ({in_sql})
         ORDER BY album_artist_id ASC, (year IS NULL) ASC, year ASC, sort_title ASC, id ASC"
    );
    let mut albums_query = sqlx::query(sqlx::AssertSqlSafe(albums_sql));
    for &id in &unique {
        albums_query = albums_query.bind(id);
    }
    let album_rows = albums_query.fetch_all(state.db.library_ro()).await?;

    let mut albums_by_artist: HashMap<i64, Vec<(i64, Option<u32>)>> = HashMap::new();
    let mut all_album_ids: Vec<i64> = Vec::with_capacity(album_rows.len());
    for row in &album_rows {
        let Some(artist_id): Option<i64> = row.try_get("album_artist_id")? else {
            continue;
        };
        let album_id: i64 = row.try_get("id")?;
        let seed = row
            .try_get::<Option<i64>, _>("palette_seed")?
            .and_then(|value| u32::try_from(value).ok());
        all_album_ids.push(album_id);
        albums_by_artist
            .entry(artist_id)
            .or_default()
            .push((album_id, seed));
    }
    let covered = cover_album_ids(&state.db, &all_album_ids).await?;

    let mut by_id: HashMap<i64, ListenArtistCard> = HashMap::with_capacity(rows.len());
    for row in &rows {
        let id: i64 = row.try_get("id")?;
        let mut palette_seed = row
            .try_get::<Option<i64>, _>("palette_seed")?
            .and_then(|value| u32::try_from(value).ok());
        let mut cover_url = None;
        if let Some(albums) = albums_by_artist.get(&id) {
            if palette_seed.is_none() {
                palette_seed = albums.iter().find_map(|(_, seed)| *seed);
            }
            if let Some((album_id, _)) = albums.iter().find(|(aid, _)| covered.contains(aid)) {
                cover_url = Some(album_cover_url(*album_id));
            }
        }
        by_id.insert(
            id,
            ListenArtistCard {
                id,
                name: row.try_get("name")?,
                library_id: row.try_get("library_id")?,
                album_count: row.try_get("album_count")?,
                track_count: row.try_get("track_count")?,
                cover_url,
                palette_seed,
            },
        );
    }
    Ok(artist_ids
        .iter()
        .filter_map(|id| by_id.get(id).cloned())
        .collect())
}
