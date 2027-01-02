//! Subsonic 1.16.1 & OpenSubsonic-compatible API for the Listen space, served
//! under `/rest/*` (plus legacy `.view` aliases) via both `GET` and `POST`
//! (`application/x-www-form-urlencoded`, OpenSubsonic `formPost` extension).
//!
//! Supports both JSON (`f=json`, default) and XML (`f=xml`) envelopes, and
//! advertises `apiKeyAuthentication`, `formPost`, and `songLyrics` on the
//! unauthenticated `/rest/getOpenSubsonicExtensions` endpoint.
//!
//! Also exposes `handle_subsonic_rpc` and `handle_subsonic_stream` so the
//! 3-tier external bridge (`vundabar-external` -> `vundabar-internal` ->
//! `vundabar-server`) shares the exact same logic over IPC.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::response::Response;
use axum::routing::get;
use serde_json::{Map, Value, json};
use sqlx::Row;
use vundabar_types::{ApiKeyScope, MediaSpace};

use crate::auth::acl::{AuthContext, accessible_libraries};
use crate::state::AppState;
use crate::watch::playback::codec::direct_audio_content_type;
use crate::watch::playback::direct::serve_media_file;

use super::access::{
    primary_audio_file, require_album_access, require_artist_access, require_track_access,
};
use super::artwork::cover_response;
use super::cards;
use super::playback::download_disposition;
use super::progress::record_scrobble;
use super::query::{Bind, FilterBuilder};
use super::subsonic_auth::{
    SubsonicError, SubsonicParams, map_app_error, ok_envelope, ok_response, param, require_scope,
    resolve_subsonic_auth,
};
use super::subsonic_extra::{
    artists_fields, empty_playlists_fields, genres_fields, license_fields, lyrics_by_song_fields,
    open_subsonic_extensions_fields, random_songs_fields, search3_fields, set_star_fields,
    songs_by_genre_fields, starred_fields, user_fields,
};
use super::subsonic_map::{
    album_detail_json, albums_json, artist_album_ids, artist_detail_json, music_folders_json,
};

fn parse_id(raw: &str, label: &str) -> Result<i64, SubsonicError> {
    raw.trim()
        .parse::<i64>()
        .map_err(|_| SubsonicError::invalid(&format!("invalid {label} id")))
}

fn parse_i64_param(params: &SubsonicParams, key: &str, default: i64) -> i64 {
    param(params, key)
        .and_then(|raw| raw.parse::<i64>().ok())
        .unwrap_or(default)
}

fn is_false(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "false" | "0" | "no"
    )
}

/// Subsonic bridge routes (mounted at the application root, outside `/api/v1`).
/// Handles `GET`, `POST` (`formPost`), `HEAD` (on streams), and `.view` suffixes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/rest/{endpoint}",
        get(http_entry).post(http_entry).head(http_entry),
    )
}

async fn http_entry(
    State(state): State<Arc<AppState>>,
    method: Method,
    headers: HeaderMap,
    Path(raw_endpoint): Path<String>,
    params: SubsonicParams,
) -> Response {
    let format = params.format();
    let endpoint = vundabar_bridge_proto::normalize_subsonic_endpoint(&raw_endpoint);

    if vundabar_bridge_proto::is_subsonic_stream_endpoint(endpoint) {
        let auth = match resolve_subsonic_auth(&state, &headers, &params).await {
            Ok(a) => a,
            Err(e) => return e.into_response_with_format(format),
        };
        let Some(raw_id) = param(&params, "id") else {
            return SubsonicError::invalid("missing id").into_response_with_format(format);
        };
        let fmt_param = param(&params, "format");
        let max_br = param(&params, "maxBitRate")
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|&k| k > 0);
        return match handle_subsonic_stream(
            &state, &auth, endpoint, raw_id, method, &headers, fmt_param, max_br,
        )
        .await
        {
            Ok(resp) => resp,
            Err(e) => e.into_response_with_format(format),
        };
    }

    if !vundabar_bridge_proto::is_subsonic_json_endpoint(endpoint) {
        return SubsonicError::not_found("Endpoint").into_response_with_format(format);
    }

    let auth = if endpoint == "getOpenSubsonicExtensions" {
        None
    } else {
        match resolve_subsonic_auth(&state, &headers, &params).await {
            Ok(a) => Some(a),
            Err(e) => return e.into_response_with_format(format),
        }
    };

    match dispatch_fields(&state, auth.as_ref(), endpoint, &params).await {
        Ok(fields) => ok_response(&state, &params, fields),
        Err(e) => e.into_response_with_format(format),
    }
}

/// Shared IPC entry point for `ExternalRequest::Subsonic` (called from `internal_rpc`).
pub(crate) async fn handle_subsonic_rpc(
    state: &AppState,
    auth: Option<&AuthContext>,
    endpoint: &str,
    raw_params: &BTreeMap<String, String>,
) -> Value {
    let params = SubsonicParams(
        raw_params
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    match dispatch_fields(state, auth, endpoint, &params).await {
        Ok(fields) => ok_envelope(state, fields).0,
        Err(err) => json!({
            "subsonic-response": {
                "status": "failed",
                "version": super::subsonic_auth::SUBSONIC_VERSION,
                "type": "vundabar",
                "openSubsonic": true,
                "error": { "code": err.code, "message": err.message },
            }
        }),
    }
}

async fn dispatch_fields(
    state: &AppState,
    auth_opt: Option<&AuthContext>,
    endpoint: &str,
    params: &SubsonicParams,
) -> Result<Map<String, Value>, SubsonicError> {
    if endpoint == "getOpenSubsonicExtensions" {
        return Ok(open_subsonic_extensions_fields());
    }
    let auth = auth_opt.ok_or_else(SubsonicError::auth)?;
    if let Some(username) = param(params, "u")
        && !username.eq_ignore_ascii_case(&auth.account.username)
    {
        return Err(SubsonicError::auth());
    }
    match endpoint {
        "ping" => Ok(Map::new()),
        "getLicense" => Ok(license_fields()),
        "getUser" => user_fields(state, auth).await,
        "getMusicFolders" => music_folders_fields(state, auth).await,
        "getArtists" => artists_fields(state, auth, params, "artists").await,
        "getIndexes" => artists_fields(state, auth, params, "indexes").await,
        "getGenres" => genres_fields(state, auth).await,
        "getAlbumList" => album_list_fields(state, auth, params, "albumList").await,
        "getAlbumList2" => album_list_fields(state, auth, params, "albumList2").await,
        "getAlbum" => album_fields(state, auth, params).await,
        "getArtist" => artist_fields(state, auth, params).await,
        "getStarred" => starred_fields(state, auth, params, "starred").await,
        "getStarred2" => starred_fields(state, auth, params, "starred2").await,
        "getPlaylists" => Ok(empty_playlists_fields()),
        "getPlaylist" => Err(SubsonicError::not_found("Playlist")),
        "getSongsByGenre" => songs_by_genre_fields(state, auth, params).await,
        "getRandomSongs" => random_songs_fields(state, auth, params).await,
        "search3" => search3_fields(state, auth, params).await,
        "scrobble" => scrobble_fields(state, auth, params).await,
        "star" => set_star_fields(state, auth, params, true).await,
        "unstar" => set_star_fields(state, auth, params, false).await,
        "getLyricsBySongId" => lyrics_by_song_fields(state, auth, params).await,
        _ => Err(SubsonicError::not_found("Endpoint")),
    }
}

async fn music_folders_fields(
    state: &AppState,
    auth: &AuthContext,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::ReadListen)?;
    let libraries = accessible_libraries(&state.db, auth, MediaSpace::Listen)
        .await
        .map_err(map_app_error)?;
    let mut fields = Map::new();
    fields.insert(
        "musicFolders".to_owned(),
        json!({ "musicFolder": music_folders_json(&libraries) }),
    );
    Ok(fields)
}

async fn album_list_fields(
    state: &AppState,
    auth: &AuthContext,
    params: &SubsonicParams,
    root_key: &str,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::ReadListen)?;
    let account_id = auth.account.id;
    let admin = i64::from(auth.bypasses_library_acl());
    let list_type = param(params, "type").unwrap_or("newest");
    let size = parse_i64_param(params, "size", 10).clamp(1, 500);
    let offset = parse_i64_param(params, "offset", 0).max(0);

    let mut filters = FilterBuilder::new();
    filters.clause(
        "(? = 1 OR EXISTS (SELECT 1 FROM account_library_access al WHERE al.account_id = ? AND al.library_id = a.library_id))",
        [Bind::Int(admin), Bind::Int(account_id)],
    );
    if let Some(raw_folder) = param(params, "musicFolderId")
        && let Ok(folder_id) = raw_folder.parse::<i64>()
    {
        filters.clause("a.library_id = ?", [Bind::Int(folder_id)]);
    }

    let mut pre: Vec<Bind> = Vec::new();
    let (from, order) = match list_type {
        "recent" => {
            pre.push(Bind::Int(account_id));
            (
                "FROM listen_albums a LEFT JOIN listen_artists ar ON ar.id = a.album_artist_id
                 JOIN (SELECT t.album_id AS album_id, MAX(h.played_at) AS last_played
                       FROM listen_play_history h JOIN listen_tracks t ON t.id = h.track_id
                       WHERE h.account_id = ? AND t.album_id IS NOT NULL
                       GROUP BY t.album_id) hp ON hp.album_id = a.id"
                    .to_owned(),
                "hp.last_played DESC, a.id DESC",
            )
        }
        "frequent" => {
            pre.push(Bind::Int(account_id));
            (
                "FROM listen_albums a LEFT JOIN listen_artists ar ON ar.id = a.album_artist_id
                 JOIN (SELECT t.album_id AS album_id, COUNT(*) AS plays
                       FROM listen_play_history h JOIN listen_tracks t ON t.id = h.track_id
                       WHERE h.account_id = ? AND h.completed = 1 AND t.album_id IS NOT NULL
                       GROUP BY t.album_id) fp ON fp.album_id = a.id"
                    .to_owned(),
                "fp.plays DESC, a.id DESC",
            )
        }
        "random" => (
            "FROM listen_albums a LEFT JOIN listen_artists ar ON ar.id = a.album_artist_id"
                .to_owned(),
            "RANDOM()",
        ),
        "alphabeticalByName" => (
            "FROM listen_albums a LEFT JOIN listen_artists ar ON ar.id = a.album_artist_id"
                .to_owned(),
            "a.sort_title ASC, a.id ASC",
        ),
        "alphabeticalByArtist" => (
            "FROM listen_albums a LEFT JOIN listen_artists ar ON ar.id = a.album_artist_id"
                .to_owned(),
            "COALESCE(ar.sort_name, '') ASC, a.sort_title ASC, a.id ASC",
        ),
        "starred" => {
            pre.push(Bind::Int(account_id));
            pre.push(Bind::Int(account_id));
            (
                "FROM listen_albums a LEFT JOIN listen_artists ar ON ar.id = a.album_artist_id
                 JOIN (
                     SELECT album_id, MAX(liked_at) AS liked_at FROM (
                         SELECT album_id, created_at AS liked_at FROM listen_album_likes WHERE account_id = ?
                         UNION ALL
                         SELECT t.album_id AS album_id, k.created_at AS liked_at
                         FROM likes k JOIN listen_tracks t ON t.id = k.entry_id
                         WHERE k.account_id = ? AND k.space = 'listen' AND t.album_id IS NOT NULL
                     ) GROUP BY album_id
                 ) sp ON sp.album_id = a.id"
                    .to_owned(),
                "sp.liked_at DESC, a.id DESC",
            )
        }
        "byYear" => {
            let from_year = parse_i64_param(params, "fromYear", 0);
            let to_year = parse_i64_param(params, "toYear", 9999);
            filters.clause(
                "a.year IS NOT NULL AND a.year BETWEEN ? AND ?",
                [Bind::Int(from_year), Bind::Int(to_year)],
            );
            (
                "FROM listen_albums a LEFT JOIN listen_artists ar ON ar.id = a.album_artist_id"
                    .to_owned(),
                "a.year ASC, a.sort_title ASC, a.id ASC",
            )
        }
        "byGenre" => {
            let genre = param(params, "genre").unwrap_or_default();
            filters.clause(
                "EXISTS (SELECT 1 FROM listen_tracks gt JOIN listen_track_genres gtg ON gtg.track_id = gt.id JOIN listen_genres gg ON gg.id = gtg.genre_id WHERE gt.album_id = a.id AND gg.name = ? COLLATE NOCASE)",
                [Bind::Text(genre.to_owned())],
            );
            (
                "FROM listen_albums a LEFT JOIN listen_artists ar ON ar.id = a.album_artist_id"
                    .to_owned(),
                "a.sort_title ASC, a.id ASC",
            )
        }
        _ => (
            "FROM listen_albums a LEFT JOIN listen_artists ar ON ar.id = a.album_artist_id"
                .to_owned(),
            "a.added_at DESC, a.id DESC",
        ),
    };
    let where_sql = filters.where_sql();
    let sql = format!("SELECT a.id {from} WHERE {where_sql} ORDER BY {order} LIMIT ? OFFSET ?");
    let rows = filters
        .build_query(sql, &pre, &[Bind::Int(size), Bind::Int(offset)])
        .fetch_all(state.db.library_ro())
        .await
        .map_err(|_| SubsonicError::invalid("album list query failed"))?;
    let ids: Vec<i64> = rows
        .iter()
        .map(|row| row.try_get::<i64, _>("id"))
        .collect::<Result<_, _>>()
        .map_err(|_| SubsonicError::invalid("album list query failed"))?;
    let albums = albums_json(state, &ids).await.map_err(map_app_error)?;
    let mut fields = Map::new();
    fields.insert(root_key.to_owned(), json!({ "album": albums }));
    Ok(fields)
}

async fn album_fields(
    state: &AppState,
    auth: &AuthContext,
    params: &SubsonicParams,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::ReadListen)?;
    let raw_id = param(params, "id").ok_or_else(|| SubsonicError::invalid("missing id"))?;
    let album_id = parse_id(raw_id, "album")?;
    require_album_access(&state.db, auth, album_id)
        .await
        .map_err(map_app_error)?;
    let album = album_detail_json(state, album_id)
        .await
        .map_err(map_app_error)?
        .ok_or_else(|| SubsonicError::not_found("Album"))?;
    let mut fields = Map::new();
    fields.insert("album".to_owned(), album);
    Ok(fields)
}

async fn artist_fields(
    state: &AppState,
    auth: &AuthContext,
    params: &SubsonicParams,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::ReadListen)?;
    let raw_id = param(params, "id").ok_or_else(|| SubsonicError::invalid("missing id"))?;
    let artist_id = parse_id(raw_id, "artist")?;
    let (artist, _library) = require_artist_access(&state.db, auth, artist_id)
        .await
        .map_err(map_app_error)?;
    let artist = artist_detail_json(state, &artist)
        .await
        .map_err(map_app_error)?;
    let mut fields = Map::new();
    fields.insert("artist".to_owned(), artist);
    Ok(fields)
}

async fn scrobble_fields(
    state: &AppState,
    auth: &AuthContext,
    params: &SubsonicParams,
) -> Result<Map<String, Value>, SubsonicError> {
    require_scope(auth, ApiKeyScope::WriteProgress)?;
    let raw_ids = param(params, "id").ok_or_else(|| SubsonicError::invalid("missing id"))?;
    let submission = param(params, "submission")
        .map(|raw| !is_false(raw))
        .unwrap_or(true);
    let played_at = param(params, "time")
        .and_then(|raw| raw.parse::<i64>().ok())
        .filter(|value| *value > 0);
    const MAX_SCROBBLE_BATCH: usize = 50;
    let ids: Vec<&str> = raw_ids
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .collect();
    if ids.len() > MAX_SCROBBLE_BATCH {
        return Err(SubsonicError::invalid("too many scrobble ids (max 50)"));
    }
    for raw_id in ids {
        let track_id = parse_id(raw_id, "track")?;
        let (track, _library) = require_track_access(&state.db, auth, track_id)
            .await
            .map_err(map_app_error)?;
        if submission {
            record_scrobble(&state.db, auth.account.id, &track, played_at)
                .await
                .map_err(map_app_error)?;
        }
    }
    Ok(Map::new())
}

async fn resolve_cover_album(
    state: &AppState,
    auth: &AuthContext,
    raw_id: &str,
) -> Result<i64, SubsonicError> {
    let trimmed = raw_id.trim();
    if let Some(rest) = trimmed.strip_prefix("ar-") {
        let artist_id = parse_id(rest, "artist")?;
        let (artist, _library) = require_artist_access(&state.db, auth, artist_id)
            .await
            .map_err(map_app_error)?;
        let album_ids = artist_album_ids(state, artist.id)
            .await
            .map_err(map_app_error)?;
        let cards = cards::album_cards(state, &album_ids)
            .await
            .map_err(map_app_error)?;
        return cards
            .iter()
            .find(|album| album.cover_url.is_some())
            .map(|album| album.id)
            .ok_or_else(|| SubsonicError::not_found("Cover art"));
    }
    let album_id = match trimmed.strip_prefix("al-") {
        Some(rest) => parse_id(rest, "album")?,
        None => parse_id(trimmed, "album")?,
    };
    require_album_access(&state.db, auth, album_id)
        .await
        .map_err(map_app_error)?;
    Ok(album_id)
}

/// Shared binary handler for `stream`, `download`, and `getCoverArt` (HTTP + IPC).
#[expect(
    clippy::too_many_arguments,
    reason = "shares HTTP and IPC streaming parameters without allocating a wrapper struct"
)]
pub(crate) async fn handle_subsonic_stream(
    state: &Arc<AppState>,
    auth: &AuthContext,
    endpoint: &str,
    raw_id: &str,
    method: Method,
    headers: &HeaderMap,
    format_param: Option<&str>,
    max_bit_rate: Option<u32>,
) -> Result<Response, SubsonicError> {
    require_scope(auth, ApiKeyScope::ReadListen)?;
    if endpoint == "getCoverArt" {
        let album_id = resolve_cover_album(state, auth, raw_id).await?;
        return match cover_response(state, album_id, headers, true)
            .await
            .map_err(map_app_error)?
        {
            Some(response) => Ok(response),
            None => Err(SubsonicError::not_found("Cover art")),
        };
    }

    let track_id = parse_id(raw_id, "track")?;
    let (track, _library) = require_track_access(&state.db, auth, track_id)
        .await
        .map_err(map_app_error)?;
    let audio = primary_audio_file(&state.db, track.id)
        .await
        .map_err(map_app_error)?
        .ok_or_else(|| SubsonicError::not_found("Audio file"))?;
    let content_type = direct_audio_content_type(&audio.container);
    if method == Method::GET
        && endpoint == "stream"
        && super::transcode::needs_audio_transcode(&audio.container)
    {
        let target = format_param
            .and_then(super::transcode::AudioTargetFormat::parse)
            .unwrap_or(super::transcode::AudioTargetFormat::Flac);
        return super::transcode::stream_transcoded_audio(
            std::path::Path::new(&audio.fs_path),
            target,
            max_bit_rate,
        )
        .await
        .map_err(map_app_error);
    }
    let disposition = if endpoint == "download" {
        download_disposition(&audio.fs_path)
    } else {
        HeaderValue::from_static("inline")
    };
    serve_media_file(
        std::path::Path::new(&audio.fs_path),
        content_type,
        disposition,
        method,
        headers,
    )
    .await
    .map_err(map_app_error)
}
