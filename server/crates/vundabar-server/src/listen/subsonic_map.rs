//! Subsonic JSON mappers for Listen catalog rows: `album`, `song`, `artist`
//! and `musicFolder` objects.
//!
//! IDs are emitted as strings (Subsonic convention). Cover art ids use the
//! `al-{album_id}` form handled by `getCoverArt`; `ar-{artist_id}` resolves to
//! the artist's first album cover. Song `path` values are library-relative (the
//! server's absolute library root is never exposed).

use serde_json::{Map, Value, json};
use sqlx::Row;
use vundabar_types::{ListenAlbumCard, ListenArtistCard};

use crate::error::AppResult;
use crate::state::AppState;
use crate::watch::playback::codec::direct_audio_content_type;

use super::access::ListenArtistRow;
use super::cards;

/// Cover-art id for an album (`getCoverArt` accepts `al-{id}` or the bare id).
#[must_use]
pub(crate) fn album_cover_art_id(album_id: i64) -> String {
    format!("al-{album_id}")
}

/// ISO 8601 UTC timestamp for Unix milliseconds (`""` when out of range).
#[must_use]
pub(crate) fn iso8601(ms: i64) -> String {
    let seconds = if ms <= 0 { 0 } else { ms / 1000 };
    time::OffsetDateTime::from_unix_timestamp(seconds)
        .ok()
        .and_then(|value| {
            value
                .format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_default()
}

/// Library-relative path for display (`path` field), falling back to the bare
/// file name so the server's absolute root is never leaked.
fn relative_path(fs_path: Option<&str>, root_path: Option<&str>, title: &str) -> String {
    let Some(fs_path) = fs_path.filter(|value| !value.is_empty()) else {
        return title.to_owned();
    };
    if let Some(root) = root_path.filter(|value| !value.is_empty())
        && let Ok(stripped) = std::path::Path::new(fs_path).strip_prefix(std::path::Path::new(root))
        && let Some(rel) = stripped.to_str().filter(|s| !s.is_empty())
    {
        return rel.to_owned();
    }
    std::path::Path::new(fs_path)
        .file_name()
        .and_then(|value| value.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| title.to_owned())
}

#[derive(Debug, Clone)]
struct SongFields {
    id: i64,
    title: String,
    album_id: Option<i64>,
    album_title: String,
    artist_id: Option<i64>,
    artist_name: String,
    track_no: Option<i64>,
    disc_no: i64,
    year: Option<i64>,
    duration_ms: i64,
    play_count: i64,
    added_at: i64,
    genre: Option<String>,
    container: Option<String>,
    fs_size: Option<i64>,
    bit_rate: Option<i64>,
    fs_path: Option<String>,
    root_path: Option<String>,
}

fn song_json(fields: &SongFields, album_has_cover: bool) -> Value {
    let content_type = fields
        .container
        .as_deref()
        .map(direct_audio_content_type)
        .unwrap_or("application/octet-stream");
    let mut object = Map::new();
    object.insert("id".into(), json!(fields.id.to_string()));
    object.insert(
        "parent".into(),
        json!(fields.album_id.unwrap_or(0).to_string()),
    );
    object.insert("isDir".into(), json!(false));
    object.insert("isVideo".into(), json!(false));
    object.insert("title".into(), json!(fields.title));
    object.insert("album".into(), json!(fields.album_title));
    object.insert("artist".into(), json!(fields.artist_name));
    object.insert("track".into(), json!(fields.track_no.unwrap_or(0)));
    object.insert("discNumber".into(), json!(fields.disc_no));
    object.insert("year".into(), json!(fields.year.unwrap_or(0)));
    object.insert(
        "genre".into(),
        json!(fields.genre.clone().unwrap_or_default()),
    );
    object.insert("size".into(), json!(fields.fs_size.unwrap_or(0)));
    object.insert("contentType".into(), json!(content_type));
    object.insert(
        "suffix".into(),
        json!(fields.container.clone().unwrap_or_default()),
    );
    object.insert("duration".into(), json!(fields.duration_ms / 1000));
    object.insert("bitRate".into(), json!(fields.bit_rate.unwrap_or(0) / 1000));
    object.insert(
        "path".into(),
        json!(relative_path(
            fields.fs_path.as_deref(),
            fields.root_path.as_deref(),
            &fields.title
        )),
    );
    object.insert("type".into(), json!("music"));
    object.insert("mediaType".into(), json!("song"));
    object.insert("playCount".into(), json!(fields.play_count));
    object.insert("created".into(), json!(iso8601(fields.added_at)));
    if let Some(album_id) = fields.album_id {
        object.insert("albumId".into(), json!(album_id.to_string()));
        if album_has_cover {
            object.insert("coverArt".into(), json!(album_cover_art_id(album_id)));
        }
    }
    if let Some(artist_id) = fields.artist_id {
        object.insert("artistId".into(), json!(artist_id.to_string()));
    }
    Value::Object(object)
}

/// Load the ordered songs of one album as Subsonic `child` objects.
pub(crate) async fn album_songs_json(
    state: &AppState,
    album_id: i64,
    album_has_cover: bool,
) -> AppResult<Vec<Value>> {
    let rows = sqlx::query(
        "SELECT t.id, t.title, t.album_id, coalesce(t.album_title, a.title) AS album_title,
                t.artist_id, coalesce(t.artist_name, 'Unknown Artist') AS artist_name,
                t.track_no, t.disc_no, t.year, t.duration_ms, t.play_count, t.added_at,
                f.container, f.fs_size, f.bit_rate, f.fs_path, l.root_path,
                (SELECT g.name FROM listen_track_genres tg JOIN listen_genres g ON g.id = tg.genre_id
                  WHERE tg.track_id = t.id ORDER BY g.name COLLATE NOCASE LIMIT 1) AS genre
         FROM listen_tracks t
         LEFT JOIN listen_albums a ON a.id = t.album_id
         LEFT JOIN libraries l ON l.id = t.library_id
         LEFT JOIN listen_audio_files f
                ON f.id = (SELECT min(f2.id) FROM listen_audio_files f2 WHERE f2.track_id = t.id)
         WHERE t.album_id = ?1
         ORDER BY t.disc_no ASC, (t.track_no IS NULL) ASC, t.track_no ASC, t.sort_title ASC, t.id ASC",
    )
    .bind(album_id)
    .fetch_all(state.db.library_ro())
    .await?;
    let mut songs = Vec::with_capacity(rows.len());
    for row in &rows {
        let fields = SongFields {
            id: row.try_get("id")?,
            title: row.try_get("title")?,
            album_id: row.try_get("album_id")?,
            album_title: row.try_get("album_title")?,
            artist_id: row.try_get("artist_id")?,
            artist_name: row.try_get("artist_name")?,
            track_no: row.try_get("track_no")?,
            disc_no: row.try_get("disc_no")?,
            year: row.try_get("year")?,
            duration_ms: row.try_get("duration_ms")?,
            play_count: row.try_get("play_count")?,
            added_at: row.try_get("added_at")?,
            genre: row.try_get("genre")?,
            container: row.try_get("container")?,
            fs_size: row.try_get("fs_size")?,
            bit_rate: row.try_get("bit_rate")?,
            fs_path: row.try_get("fs_path")?,
            root_path: row.try_get("root_path")?,
        };
        songs.push(song_json(&fields, album_has_cover));
    }
    Ok(songs)
}

/// Map an album card to a Subsonic `albumID3` object.
fn album_json(card: &ListenAlbumCard, songs: Option<Vec<Value>>) -> Value {
    let mut object = Map::new();
    object.insert("id".into(), json!(card.id.to_string()));
    object.insert("name".into(), json!(card.title));
    object.insert("artist".into(), json!(card.artist_name));
    if let Some(artist_id) = card.artist_id {
        object.insert("artistId".into(), json!(artist_id.to_string()));
    }
    if card.cover_url.is_some() {
        object.insert("coverArt".into(), json!(album_cover_art_id(card.id)));
    }
    object.insert("songCount".into(), json!(card.track_count));
    object.insert("duration".into(), json!(card.duration_ms / 1000));
    object.insert("year".into(), json!(card.year.unwrap_or(0)));
    object.insert("created".into(), json!(iso8601(card.added_at)));
    if let Some(songs) = songs {
        object.insert("song".into(), Value::Array(songs));
    }
    Value::Object(object)
}

/// `album` object for `getAlbum`, including its ordered `song` array.
pub(crate) async fn album_detail_json(state: &AppState, album_id: i64) -> AppResult<Option<Value>> {
    let Some(card) = cards::album_cards(state, &[album_id])
        .await?
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    let songs = album_songs_json(state, album_id, card.cover_url.is_some()).await?;
    Ok(Some(album_json(&card, Some(songs))))
}

/// `album` objects for `getAlbumList2` (no song arrays).
pub(crate) async fn albums_json(state: &AppState, album_ids: &[i64]) -> AppResult<Vec<Value>> {
    let cards = cards::album_cards(state, album_ids).await?;
    Ok(cards.iter().map(|card| album_json(card, None)).collect())
}

/// Load the album ids that belong to an artist (album-artist relation).
pub(crate) async fn artist_album_ids(state: &AppState, artist_id: i64) -> AppResult<Vec<i64>> {
    let rows = sqlx::query(
        "SELECT id FROM listen_albums WHERE album_artist_id = ?1
         ORDER BY (year IS NULL) ASC, year ASC, sort_title ASC, id ASC",
    )
    .bind(artist_id)
    .fetch_all(state.db.library_ro())
    .await?;
    rows.iter()
        .map(|row| Ok(row.try_get::<i64, _>("id")?))
        .collect()
}

fn artist_json(card: &ListenArtistCard, albums: Vec<Value>, cover_art: Option<String>) -> Value {
    let mut object = Map::new();
    object.insert("id".into(), json!(card.id.to_string()));
    object.insert("name".into(), json!(card.name));
    object.insert("albumCount".into(), json!(card.album_count));
    if let Some(cover_art) = cover_art {
        object.insert("coverArt".into(), json!(cover_art));
    }
    object.insert("album".into(), Value::Array(albums));
    Value::Object(object)
}

/// `artist` object for `getArtist` (with `album` array).
pub(crate) async fn artist_detail_json(
    state: &AppState,
    artist: &ListenArtistRow,
) -> AppResult<Value> {
    let card = cards::artist_card(state, artist).await?;
    let album_ids = artist_album_ids(state, artist.id).await?;
    let cards = cards::album_cards(state, &album_ids).await?;
    let cover_art = cards
        .iter()
        .find(|album| album.cover_url.is_some())
        .map(|album| album_cover_art_id(album.id));
    let albums: Vec<Value> = cards.iter().map(|album| album_json(album, None)).collect();
    Ok(artist_json(&card, albums, cover_art))
}

/// `musicFolder` objects for `getMusicFolders`.
pub(crate) fn music_folders_json(libraries: &[vundabar_types::LibraryDto]) -> Vec<Value> {
    libraries
        .iter()
        .map(|library| json!({ "id": library.id, "name": library.name }))
        .collect()
}

/// Map a list of SQLite song rows (matching `SONG_SELECT_COLUMNS`) into Subsonic
/// `child` objects, batching cover-art lookup in one query (zero N+1).
pub(crate) async fn song_rows_json(
    state: &AppState,
    rows: &[sqlx::sqlite::SqliteRow],
) -> AppResult<Vec<Value>> {
    let mut album_ids: Vec<i64> = rows
        .iter()
        .filter_map(|r| r.try_get::<Option<i64>, _>("album_id").ok().flatten())
        .collect();
    album_ids.sort_unstable();
    album_ids.dedup();
    let covered = super::access::cover_album_ids(&state.db, &album_ids).await?;
    let mut songs = Vec::with_capacity(rows.len());
    for row in rows {
        let album_id: Option<i64> = row.try_get("album_id")?;
        let fields = SongFields {
            id: row.try_get("id")?,
            title: row.try_get("title")?,
            album_id,
            album_title: row
                .try_get::<Option<String>, _>("album_title")?
                .unwrap_or_default(),
            artist_id: row.try_get("artist_id")?,
            artist_name: row.try_get("artist_name")?,
            track_no: row.try_get("track_no")?,
            disc_no: row.try_get("disc_no")?,
            year: row.try_get("year")?,
            duration_ms: row.try_get("duration_ms")?,
            play_count: row.try_get("play_count")?,
            added_at: row.try_get("added_at")?,
            genre: row.try_get("genre")?,
            container: row.try_get("container")?,
            fs_size: row.try_get("fs_size")?,
            bit_rate: row.try_get("bit_rate")?,
            fs_path: row.try_get("fs_path")?,
            root_path: row.try_get("root_path")?,
        };
        let has_cover = album_id.is_some_and(|id| covered.contains(&id));
        songs.push(song_json(&fields, has_cover));
    }
    Ok(songs)
}

/// Shared SELECT column list for `song_rows_json`.
pub(crate) const SONG_SELECT_FROM: &str =
    "SELECT t.id, t.title, t.album_id, coalesce(t.album_title, a.title) AS album_title,
        t.artist_id, coalesce(t.artist_name, 'Unknown Artist') AS artist_name,
        t.track_no, t.disc_no, t.year, t.duration_ms, t.play_count, t.added_at,
        f.container, f.fs_size, f.bit_rate, f.fs_path, l.root_path,
        (SELECT g.name FROM listen_track_genres tg JOIN listen_genres g ON g.id = tg.genre_id
          WHERE tg.track_id = t.id ORDER BY g.name COLLATE NOCASE LIMIT 1) AS genre
 FROM listen_tracks t
 LEFT JOIN listen_albums a ON a.id = t.album_id
 LEFT JOIN libraries l ON l.id = t.library_id
 LEFT JOIN listen_audio_files f
        ON f.id = (SELECT min(f2.id) FROM listen_audio_files f2 WHERE f2.track_id = t.id)";

/// Group artist cards into Subsonic `index: [{ name, artist: [...] }]` buckets.
pub(crate) fn artist_index_json(artists: &[ListenArtistCard]) -> Vec<Value> {
    let mut buckets: std::collections::BTreeMap<String, Vec<Value>> =
        std::collections::BTreeMap::new();
    for artist in artists {
        let ch = artist
            .name
            .chars()
            .next()
            .map(|c| c.to_ascii_uppercase())
            .unwrap_or('#');
        let bucket = if ch.is_ascii_alphabetic() {
            ch.to_string()
        } else {
            "#".to_owned()
        };
        let mut obj = Map::new();
        obj.insert("id".into(), json!(artist.id.to_string()));
        obj.insert("name".into(), json!(artist.name));
        obj.insert("albumCount".into(), json!(artist.album_count));
        if artist.cover_url.is_some() {
            obj.insert("coverArt".into(), json!(format!("ar-{}", artist.id)));
        }
        buckets.entry(bucket).or_default().push(Value::Object(obj));
    }
    buckets
        .into_iter()
        .map(|(name, list)| json!({ "name": name, "artist": list }))
        .collect()
}

/// Compact `artistID3` object (without albums) for `getStarred2` / `search3`.
pub(crate) fn artist_summary_json(card: &ListenArtistCard) -> Value {
    let mut obj = Map::new();
    obj.insert("id".into(), json!(card.id.to_string()));
    obj.insert("name".into(), json!(card.name));
    obj.insert("albumCount".into(), json!(card.album_count));
    if card.cover_url.is_some() {
        obj.insert("coverArt".into(), json!(format!("ar-{}", card.id)));
    }
    Value::Object(obj)
}

/// `user` object for `getUser`.
pub(crate) fn user_json(
    auth: &crate::auth::acl::AuthContext,
    folders: &[vundabar_types::LibraryDto],
) -> Value {
    let is_admin = auth.account.role == vundabar_types::AccountRole::Admin;
    let folder_ids: Vec<i64> = folders.iter().map(|f| f.id).collect();
    json!({
        "username": auth.account.username,
        "scrobblingEnabled": true,
        "adminRole": is_admin,
        "settingsRole": is_admin,
        "downloadRole": true,
        "uploadRole": false,
        "playlistRole": true,
        "coverArtRole": true,
        "commentRole": false,
        "podcastRole": false,
        "streamRole": true,
        "jukeboxRole": false,
        "shareRole": false,
        "videoConversionRole": false,
        "folder": folder_ids,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_never_leak_roots() {
        assert_eq!(
            relative_path(Some("/music/Artist/Album/01.flac"), Some("/music"), "Song"),
            "Artist/Album/01.flac"
        );
        assert_eq!(
            relative_path(Some("/other/root/01.flac"), Some("/music"), "Song"),
            "01.flac"
        );
        assert_eq!(relative_path(None, Some("/music"), "Song"), "Song");
    }

    #[test]
    fn iso8601_formats_unix_milliseconds() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601(1_700_000_000_000), "2023-11-14T22:13:20Z");
    }
}
