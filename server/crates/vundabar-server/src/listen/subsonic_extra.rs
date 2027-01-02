//! Extended Subsonic 1.16.1 & OpenSubsonic endpoints required by real clients
//! (Symfonium, Feishin, DSub, Tempo, Substreamer, Ultrasonic):
//! `getOpenSubsonicExtensions`, `getLicense`, `getUser`, `getArtists`,
//! `getIndexes`, `getGenres`, `getStarred`, `getStarred2`, `getPlaylists`,
//! `getPlaylist`, `getSongsByGenre`, `getRandomSongs`, `search3`, `star`,
//! `unstar`, and `getLyricsBySongId`.

use serde_json::{Map, Value, json};
use sqlx::Row;
use vundabar_types::{ApiKeyScope, MediaSpace};

use crate::auth::acl::{AuthContext, accessible_libraries};
use crate::progress_sync::set_like;
use crate::state::AppState;

use super::access::{primary_audio_file, require_album_access, require_track_access};
use super::cards;
use super::query::{Bind, FilterBuilder};
use super::subsonic_auth::{SubsonicError, SubsonicParams, map_app_error, param, require_scope};
use super::subsonic_map::{
    SONG_SELECT_FROM, albums_json, artist_index_json, artist_summary_json, song_rows_json,
    user_json,
};

fn parse_i64_param(params: &SubsonicParams, key: &str, default: i64) -> i64 {
    param(params, key)
        .and_then(|raw| raw.parse::<i64>().ok())
        .unwrap_or(default)
}

fn parse_id(raw: &str, label: &str) -> Result<i64, SubsonicError> {
    raw.trim()
        .parse::<i64>()
        .map_err(|_| SubsonicError::invalid(&format!("invalid {label} id")))
}

fn add_acl_and_folder(
    filters: &mut FilterBuilder,
    auth: &AuthContext,
    table_alias: &str,
    params: &SubsonicParams,
) {
    let admin = i64::from(auth.bypasses_library_acl());
    let account_id = auth.account.id;
    filters.clause(
        &format!(
            "(? = 1 OR EXISTS (SELECT 1 FROM account_library_access al WHERE al.account_id = ? AND al.library_id = {table_alias}.library_id))"
        ),
        [Bind::Int(admin), Bind::Int(account_id)],
    );
    if let Some(raw_folder) = param(params, "musicFolderId")
        && let Ok(folder_id) = raw_folder.parse::<i64>()
    {
        filters.clause(
            &format!("{table_alias}.library_id = ?"),
            [Bind::Int(folder_id)],
        );
    }
}

/// Unauthenticated OpenSubsonic capability advertisement.
pub(crate) fn open_subsonic_extensions_fields() -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert(
        "openSubsonicExtensions".to_owned(),
        json!([
            { "name": "apiKeyAuthentication", "versions": [1] },
            { "name": "formPost", "versions": [1] },
            { "name": "songLyrics", "versions": [1] },
        ]),
    );
    fields
}

pub(crate) fn license_fields() -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert("license".to_owned(), json!({ "valid": true }));
    fields
}

pub(crate) async fn user_fields(
    state: &AppState,
    auth: &AuthContext,
) -> Result<Map<String, Value>, SubsonicError> {
    let folders = accessible_libraries(&state.db, auth, MediaSpace::Listen)
        .await
        .map_err(map_app_error)?;
    let mut fields = Map::new();
    fields.insert("user".to_owned(), user_json(auth, &folders));
    Ok(fields)
}

pub(crate) async fn artists_fields(
    state: &AppState,
    auth: &AuthContext,
    params: &SubsonicParams,
    root_key: &str,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::ReadListen)?;
    let mut filters = FilterBuilder::new();
    add_acl_and_folder(&mut filters, auth, "ar", params);
    let where_sql = filters.where_sql();
    let sql = format!(
        "SELECT ar.id FROM listen_artists ar WHERE {where_sql} ORDER BY ar.sort_name ASC, ar.id ASC LIMIT 5000"
    );
    let rows = filters
        .build_query(sql, &[], &[])
        .fetch_all(state.db.library_ro())
        .await
        .map_err(|_| SubsonicError::invalid("artists query failed"))?;
    let ids: Vec<i64> = rows
        .iter()
        .filter_map(|r| r.try_get::<i64, _>("id").ok())
        .collect();
    let artists = cards::artist_cards(state, &ids)
        .await
        .map_err(map_app_error)?;
    let indexes = artist_index_json(&artists);
    let mut body = json!({
        "ignoredArticles": "The El La Los Las Le Les",
        "index": indexes,
    });
    if root_key == "indexes"
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert("lastModified".to_owned(), json!(0));
    }
    let mut fields = Map::new();
    fields.insert(root_key.to_owned(), body);
    Ok(fields)
}

pub(crate) async fn genres_fields(
    state: &AppState,
    auth: &AuthContext,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::ReadListen)?;
    let admin = i64::from(auth.bypasses_library_acl());
    let account_id = auth.account.id;
    let rows = sqlx::query(
        "SELECT g.name AS name,
                COUNT(DISTINCT t.album_id) AS album_count,
                COUNT(DISTINCT t.id) AS song_count
         FROM listen_genres g
         JOIN listen_track_genres tg ON tg.genre_id = g.id
         JOIN listen_tracks t ON t.id = tg.track_id
         WHERE (?1 = 1 OR EXISTS (SELECT 1 FROM account_library_access al WHERE al.account_id = ?2 AND al.library_id = t.library_id))
         GROUP BY g.id, g.name
         ORDER BY g.name COLLATE NOCASE ASC",
    )
    .bind(admin)
    .bind(account_id)
    .fetch_all(state.db.library_ro())
    .await
    .map_err(|_| SubsonicError::invalid("genres query failed"))?;
    let mut genres = Vec::with_capacity(rows.len());
    for row in rows {
        let name: String = row.try_get("name").unwrap_or_default();
        let album_count: i64 = row.try_get("album_count").unwrap_or(0);
        let song_count: i64 = row.try_get("song_count").unwrap_or(0);
        genres.push(json!({
            "value": name,
            "songCount": song_count,
            "albumCount": album_count,
        }));
    }
    let mut fields = Map::new();
    fields.insert("genres".to_owned(), json!({ "genre": genres }));
    Ok(fields)
}

pub(crate) async fn starred_fields(
    state: &AppState,
    auth: &AuthContext,
    params: &SubsonicParams,
    root_key: &str,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::ReadListen)?;
    let account_id = auth.account.id;

    let mut album_filters = FilterBuilder::new();
    add_acl_and_folder(&mut album_filters, auth, "a", params);
    let album_sql = format!(
        "SELECT a.id FROM listen_albums a
         JOIN listen_album_likes al2 ON al2.album_id = a.id AND al2.account_id = ?
         WHERE {} ORDER BY al2.created_at DESC, a.id DESC LIMIT 500",
        album_filters.where_sql()
    );
    let album_rows = album_filters
        .build_query(album_sql, &[Bind::Int(account_id)], &[])
        .fetch_all(state.db.library_ro())
        .await
        .map_err(|_| SubsonicError::invalid("starred albums query failed"))?;
    let album_ids: Vec<i64> = album_rows
        .iter()
        .filter_map(|r| r.try_get::<i64, _>("id").ok())
        .collect();
    let albums = albums_json(state, &album_ids)
        .await
        .map_err(map_app_error)?;

    let mut song_filters = FilterBuilder::new();
    add_acl_and_folder(&mut song_filters, auth, "t", params);
    let song_sql = format!(
        "{SONG_SELECT_FROM}
         JOIN likes k ON k.entry_id = t.id AND k.space = 'listen' AND k.account_id = ?
         WHERE {} ORDER BY k.created_at DESC, t.id DESC LIMIT 500",
        song_filters.where_sql()
    );
    let song_rows = song_filters
        .build_query(song_sql, &[Bind::Int(account_id)], &[])
        .fetch_all(state.db.library_ro())
        .await
        .map_err(|_| SubsonicError::invalid("starred songs query failed"))?;
    let songs = song_rows_json(state, &song_rows)
        .await
        .map_err(map_app_error)?;

    let mut fields = Map::new();
    fields.insert(
        root_key.to_owned(),
        json!({ "artist": [], "album": albums, "song": songs }),
    );
    Ok(fields)
}

pub(crate) fn empty_playlists_fields() -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert("playlists".to_owned(), json!({ "playlist": [] }));
    fields
}

pub(crate) async fn songs_by_genre_fields(
    state: &AppState,
    auth: &AuthContext,
    params: &SubsonicParams,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::ReadListen)?;
    let genre = param(params, "genre").unwrap_or_default();
    let count = parse_i64_param(params, "count", 10).clamp(1, 500);
    let offset = parse_i64_param(params, "offset", 0).max(0);
    let mut filters = FilterBuilder::new();
    add_acl_and_folder(&mut filters, auth, "t", params);
    filters.clause(
        "EXISTS (SELECT 1 FROM listen_track_genres tg2 JOIN listen_genres g2 ON g2.id = tg2.genre_id WHERE tg2.track_id = t.id AND g2.name = ? COLLATE NOCASE)",
        [Bind::Text(genre.to_owned())],
    );
    let sql = format!(
        "{SONG_SELECT_FROM} WHERE {} ORDER BY t.sort_title ASC, t.id ASC LIMIT ? OFFSET ?",
        filters.where_sql()
    );
    let rows = filters
        .build_query(sql, &[], &[Bind::Int(count), Bind::Int(offset)])
        .fetch_all(state.db.library_ro())
        .await
        .map_err(|_| SubsonicError::invalid("songsByGenre query failed"))?;
    let songs = song_rows_json(state, &rows).await.map_err(map_app_error)?;
    let mut fields = Map::new();
    fields.insert("songsByGenre".to_owned(), json!({ "song": songs }));
    Ok(fields)
}

pub(crate) async fn random_songs_fields(
    state: &AppState,
    auth: &AuthContext,
    params: &SubsonicParams,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::ReadListen)?;
    let size = parse_i64_param(params, "size", 10).clamp(1, 500);
    let mut filters = FilterBuilder::new();
    add_acl_and_folder(&mut filters, auth, "t", params);
    if let Some(genre) = param(params, "genre") {
        filters.clause(
            "EXISTS (SELECT 1 FROM listen_track_genres tg2 JOIN listen_genres g2 ON g2.id = tg2.genre_id WHERE tg2.track_id = t.id AND g2.name = ? COLLATE NOCASE)",
            [Bind::Text(genre.to_owned())],
        );
    }
    if let Some(from_year) = param(params, "fromYear").and_then(|v| v.parse::<i64>().ok()) {
        filters.clause("COALESCE(t.year, a.year) >= ?", [Bind::Int(from_year)]);
    }
    if let Some(to_year) = param(params, "toYear").and_then(|v| v.parse::<i64>().ok()) {
        filters.clause("COALESCE(t.year, a.year) <= ?", [Bind::Int(to_year)]);
    }
    let sql = format!(
        "{SONG_SELECT_FROM} WHERE {} ORDER BY RANDOM() LIMIT ?",
        filters.where_sql()
    );
    let rows = filters
        .build_query(sql, &[], &[Bind::Int(size)])
        .fetch_all(state.db.library_ro())
        .await
        .map_err(|_| SubsonicError::invalid("randomSongs query failed"))?;
    let songs = song_rows_json(state, &rows).await.map_err(map_app_error)?;
    let mut fields = Map::new();
    fields.insert("randomSongs".to_owned(), json!({ "song": songs }));
    Ok(fields)
}

pub(crate) async fn search3_fields(
    state: &AppState,
    auth: &AuthContext,
    params: &SubsonicParams,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::ReadListen)?;
    let query = param(params, "query").unwrap_or_default();
    let pattern = if query.is_empty() {
        None
    } else {
        Some(format!("%{query}%"))
    };
    let artist_count = parse_i64_param(params, "artistCount", 20).clamp(0, 500);
    let artist_offset = parse_i64_param(params, "artistOffset", 0).max(0);
    let album_count = parse_i64_param(params, "albumCount", 20).clamp(0, 500);
    let album_offset = parse_i64_param(params, "albumOffset", 0).max(0);
    let song_count = parse_i64_param(params, "songCount", 20).clamp(0, 500);
    let song_offset = parse_i64_param(params, "songOffset", 0).max(0);

    let artists = if artist_count > 0 {
        let mut f = FilterBuilder::new();
        add_acl_and_folder(&mut f, auth, "ar", params);
        if let Some(ref p) = pattern {
            f.clause("ar.name LIKE ? COLLATE NOCASE", [Bind::Text(p.clone())]);
        }
        let sql = format!(
            "SELECT ar.id FROM listen_artists ar WHERE {} ORDER BY ar.sort_name ASC, ar.id ASC LIMIT ? OFFSET ?",
            f.where_sql()
        );
        let rows = f
            .build_query(
                sql,
                &[],
                &[Bind::Int(artist_count), Bind::Int(artist_offset)],
            )
            .fetch_all(state.db.library_ro())
            .await
            .map_err(|_| SubsonicError::invalid("search3 artists failed"))?;
        let ids: Vec<i64> = rows
            .iter()
            .filter_map(|r| r.try_get::<i64, _>("id").ok())
            .collect();
        cards::artist_cards(state, &ids)
            .await
            .map_err(map_app_error)?
            .iter()
            .map(artist_summary_json)
            .collect()
    } else {
        Vec::new()
    };

    let albums = if album_count > 0 {
        let mut f = FilterBuilder::new();
        add_acl_and_folder(&mut f, auth, "a", params);
        if let Some(ref p) = pattern {
            f.clause("a.title LIKE ? COLLATE NOCASE", [Bind::Text(p.clone())]);
        }
        let sql = format!(
            "SELECT a.id FROM listen_albums a WHERE {} ORDER BY a.sort_title ASC, a.id ASC LIMIT ? OFFSET ?",
            f.where_sql()
        );
        let rows = f
            .build_query(sql, &[], &[Bind::Int(album_count), Bind::Int(album_offset)])
            .fetch_all(state.db.library_ro())
            .await
            .map_err(|_| SubsonicError::invalid("search3 albums failed"))?;
        let ids: Vec<i64> = rows
            .iter()
            .filter_map(|r| r.try_get::<i64, _>("id").ok())
            .collect();
        albums_json(state, &ids).await.map_err(map_app_error)?
    } else {
        Vec::new()
    };

    let songs = if song_count > 0 {
        let mut f = FilterBuilder::new();
        add_acl_and_folder(&mut f, auth, "t", params);
        if let Some(ref p) = pattern {
            f.clause(
                "(t.title LIKE ? COLLATE NOCASE OR coalesce(t.artist_name, '') LIKE ? COLLATE NOCASE OR coalesce(t.album_title, '') LIKE ? COLLATE NOCASE)",
                [Bind::Text(p.clone()), Bind::Text(p.clone()), Bind::Text(p.clone())],
            );
        }
        let sql = format!(
            "{SONG_SELECT_FROM} WHERE {} ORDER BY t.sort_title ASC, t.id ASC LIMIT ? OFFSET ?",
            f.where_sql()
        );
        let rows = f
            .build_query(sql, &[], &[Bind::Int(song_count), Bind::Int(song_offset)])
            .fetch_all(state.db.library_ro())
            .await
            .map_err(|_| SubsonicError::invalid("search3 songs failed"))?;
        song_rows_json(state, &rows).await.map_err(map_app_error)?
    } else {
        Vec::new()
    };

    let mut fields = Map::new();
    fields.insert(
        "searchResult3".to_owned(),
        json!({ "artist": artists, "album": albums, "song": songs }),
    );
    Ok(fields)
}

pub(crate) async fn set_star_fields(
    state: &AppState,
    auth: &AuthContext,
    params: &SubsonicParams,
    starred: bool,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::WriteProgress)?;
    if let Some(raw_ids) = param(params, "id") {
        for raw in raw_ids
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .take(50)
        {
            let track_id = parse_id(raw, "track")?;
            let (track, _lib) = require_track_access(&state.db, auth, track_id)
                .await
                .map_err(map_app_error)?;
            set_like(
                &state.db,
                auth.account.id,
                MediaSpace::Listen,
                track.id,
                starred,
            )
            .await
            .map_err(map_app_error)?;
        }
    }
    if let Some(raw_ids) = param(params, "albumId") {
        for raw in raw_ids
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .take(50)
        {
            let album_id = parse_id(raw, "album")?;
            let (album, _lib) = require_album_access(&state.db, auth, album_id)
                .await
                .map_err(map_app_error)?;
            if starred {
                sqlx::query(
                    "INSERT INTO listen_album_likes (account_id, album_id, created_at)
                     VALUES (?1, ?2, ?3) ON CONFLICT(account_id, album_id) DO NOTHING",
                )
                .bind(auth.account.id)
                .bind(album.id)
                .bind(crate::db::now_ms())
                .execute(state.db.library())
                .await
                .map_err(|_| SubsonicError::invalid("star album failed"))?;
            } else {
                sqlx::query(
                    "DELETE FROM listen_album_likes WHERE account_id = ?1 AND album_id = ?2",
                )
                .bind(auth.account.id)
                .bind(album.id)
                .execute(state.db.library())
                .await
                .map_err(|_| SubsonicError::invalid("unstar album failed"))?;
            }
            state.db.bump_write_epoch();
        }
    }
    Ok(Map::new())
}

pub(crate) async fn lyrics_by_song_fields(
    state: &AppState,
    auth: &AuthContext,
    params: &SubsonicParams,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::ReadListen)?;
    let raw_id = param(params, "id").ok_or_else(|| SubsonicError::invalid("missing id"))?;
    let track_id = parse_id(raw_id, "track")?;
    let (track, library) = require_track_access(&state.db, auth, track_id)
        .await
        .map_err(map_app_error)?;
    let mut structured: Vec<Value> = Vec::new();
    if let Ok(Some(audio)) = primary_audio_file(&state.db, track.id).await {
        let root = std::path::PathBuf::from(library.root_path);
        let audio_path = std::path::PathBuf::from(audio.fs_path);
        let title = track.title.clone();
        let local = tokio::task::spawn_blocking(move || {
            super::lyrics_local::load_local_lrc(&root, &audio_path, &title)
        })
        .await
        .ok()
        .flatten();
        if let Some(local) = local
            && let Some(plain) = local.plain_lyrics
        {
            let lines: Vec<Value> = plain.lines().map(|line| json!({ "value": line })).collect();
            structured.push(json!({
                "displayArtist": track.artist_name,
                "displayTitle": track.title,
                "lang": "und",
                "synced": false,
                "line": lines,
            }));
        }
    }
    let mut fields = Map::new();
    fields.insert(
        "lyricsList".to_owned(),
        json!({ "structuredLyrics": structured }),
    );
    Ok(fields)
}
