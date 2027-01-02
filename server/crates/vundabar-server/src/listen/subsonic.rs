//! Subsonic-compatible API subset for the Listen space, served under `/rest/*`
//! (plus legacy `.view` aliases) with JSON envelopes:
//! `{ "subsonic-response": { "status": "ok"|"failed", "version": "1.16.1", ... } }`.
//!
//! Implemented endpoints:
//! * `ping`
//! * `getMusicFolders` — accessible Listen libraries
//! * `getAlbumList2` — `newest|recent|frequent|random|alphabeticalByName|alphabeticalByArtist|starred|byYear|byGenre`
//! * `getAlbum` — album + ordered songs
//! * `getArtist` — artist + albums
//! * `stream` — the original audio file with Range/HEAD/ETag/416 semantics
//! * `scrobble` — `submission=true` records a completed play; `submission=false`
//!   is an authenticated no-op ("now playing")
//! * `getCoverArt` — cached album covers (`al-{id}`, `ar-{artist_id}` or bare
//!   album id); no placeholder/fake bytes, missing art is error `70`
//!
//! Authentication is API-key based only (see `subsonic_auth` for the exact
//! transport options and why standard md5 token auth is intentionally not
//! implemented). Every catalog call requires `read:listen`; `scrobble`
//! requires `write:progress`. ACL filtering happens in SQL, so a key without a
//! library grant never sees that library's folders/albums/songs.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::response::{IntoResponse as _, Response};
use axum::routing::get;
use serde_json::{Map, json};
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
use super::progress::record_scrobble;
use super::query::{Bind, FilterBuilder};
use super::subsonic_auth::{
    SubsonicError, SubsonicParams, map_app_error, ok_envelope, param, require_scope,
    resolve_subsonic_auth,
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

async fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
    params: &SubsonicParams,
    scope: Option<ApiKeyScope>,
) -> Result<AuthContext, SubsonicError> {
    let auth = resolve_subsonic_auth(state, headers, params).await?;
    if let Some(scope) = scope {
        require_scope(&auth, scope)?;
    }
    Ok(auth)
}

/// Subsonic bridge routes (mounted at the application root, outside `/api/v1`).
/// Every endpoint is also registered under its legacy `*.view` alias.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/rest/ping", get(ping))
        .route("/rest/ping.view", get(ping))
        .route("/rest/getMusicFolders", get(get_music_folders))
        .route("/rest/getMusicFolders.view", get(get_music_folders))
        .route("/rest/getAlbumList2", get(get_album_list2))
        .route("/rest/getAlbumList2.view", get(get_album_list2))
        .route("/rest/getAlbum", get(get_album))
        .route("/rest/getAlbum.view", get(get_album))
        .route("/rest/getArtist", get(get_artist))
        .route("/rest/getArtist.view", get(get_artist))
        .route("/rest/stream", get(stream))
        .route("/rest/stream.view", get(stream))
        .route("/rest/scrobble", get(scrobble))
        .route("/rest/scrobble.view", get(scrobble))
        .route("/rest/getCoverArt", get(get_cover_art))
        .route("/rest/getCoverArt.view", get(get_cover_art))
}

// ---------------------------------------------------------------------------
// Endpoints
// ---------------------------------------------------------------------------

/// `GET /rest/ping` — validates the API key and returns an empty `ok` envelope.
async fn ping(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(params): Query<SubsonicParams>,
) -> Result<Response, SubsonicError> {
    let _auth = authenticate(&state, &headers, &params, None).await?;
    Ok(ok_envelope(&state, Map::new()).into_response())
}

/// `GET /rest/getMusicFolders` — accessible Listen libraries.
async fn get_music_folders(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(params): Query<SubsonicParams>,
) -> Result<Response, SubsonicError> {
    let auth = authenticate(&state, &headers, &params, Some(ApiKeyScope::ReadListen)).await?;
    let libraries = accessible_libraries(&state.db, &auth, MediaSpace::Listen)
        .await
        .map_err(map_app_error)?;
    let mut fields = Map::new();
    fields.insert(
        "musicFolders".to_owned(),
        json!({ "musicFolder": music_folders_json(&libraries) }),
    );
    Ok(ok_envelope(&state, fields).into_response())
}

/// `GET /rest/getAlbumList2` — album list by type with `size`/`offset` paging.
async fn get_album_list2(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(params): Query<SubsonicParams>,
) -> Result<Response, SubsonicError> {
    let auth = authenticate(&state, &headers, &params, Some(ApiKeyScope::ReadListen)).await?;
    let account_id = auth.account.id;
    let admin = i64::from(auth.bypasses_library_acl());
    let list_type = param(&params, "type").unwrap_or("newest");
    let size = parse_i64_param(&params, "size", 10).clamp(1, 500);
    let offset = parse_i64_param(&params, "offset", 0).max(0);

    let mut filters = FilterBuilder::new();
    filters.clause(
        "(? = 1 OR EXISTS (SELECT 1 FROM account_library_access al WHERE al.account_id = ? AND al.library_id = a.library_id))",
        [Bind::Int(admin), Bind::Int(account_id)],
    );
    if let Some(raw_folder) = param(&params, "musicFolderId")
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
            (
                "FROM listen_albums a LEFT JOIN listen_artists ar ON ar.id = a.album_artist_id
                 JOIN (SELECT t.album_id AS album_id, MAX(k.created_at) AS liked_at
                       FROM likes k JOIN listen_tracks t ON t.id = k.entry_id
                       WHERE k.account_id = ? AND k.space = 'listen' AND t.album_id IS NOT NULL
                       GROUP BY t.album_id) sp ON sp.album_id = a.id"
                    .to_owned(),
                "sp.liked_at DESC, a.id DESC",
            )
        }
        "byYear" => {
            let from_year = parse_i64_param(&params, "fromYear", 0);
            let to_year = parse_i64_param(&params, "toYear", 9999);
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
            let genre = param(&params, "genre").unwrap_or_default();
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
        // `newest` and any unrecognized type: newest additions first.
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
    let albums = albums_json(&state, &ids).await.map_err(map_app_error)?;
    let mut fields = Map::new();
    fields.insert("albumList2".to_owned(), json!({ "album": albums }));
    Ok(ok_envelope(&state, fields).into_response())
}

/// `GET /rest/getAlbum?id=...` — album + ordered songs.
async fn get_album(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(params): Query<SubsonicParams>,
) -> Result<Response, SubsonicError> {
    let auth = authenticate(&state, &headers, &params, Some(ApiKeyScope::ReadListen)).await?;
    let raw_id = param(&params, "id").ok_or_else(|| SubsonicError::invalid("missing id"))?;
    let album_id = parse_id(raw_id, "album")?;
    require_album_access(&state.db, &auth, album_id)
        .await
        .map_err(map_app_error)?;
    let album = album_detail_json(&state, album_id)
        .await
        .map_err(map_app_error)?
        .ok_or_else(|| SubsonicError::not_found("Album"))?;
    let mut fields = Map::new();
    fields.insert("album".to_owned(), album);
    Ok(ok_envelope(&state, fields).into_response())
}

/// `GET /rest/getArtist?id=...` — artist + albums.
async fn get_artist(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(params): Query<SubsonicParams>,
) -> Result<Response, SubsonicError> {
    let auth = authenticate(&state, &headers, &params, Some(ApiKeyScope::ReadListen)).await?;
    let raw_id = param(&params, "id").ok_or_else(|| SubsonicError::invalid("missing id"))?;
    let artist_id = parse_id(raw_id, "artist")?;
    let (artist, _library) = require_artist_access(&state.db, &auth, artist_id)
        .await
        .map_err(map_app_error)?;
    let artist = artist_detail_json(&state, &artist)
        .await
        .map_err(map_app_error)?;
    let mut fields = Map::new();
    fields.insert("artist".to_owned(), artist);
    Ok(ok_envelope(&state, fields).into_response())
}

/// `GET|HEAD /rest/stream?id=...` — direct byte-range audio streaming.
async fn stream(
    State(state): State<Arc<AppState>>,
    method: Method,
    headers: HeaderMap,
    Query(params): Query<SubsonicParams>,
) -> Result<Response, SubsonicError> {
    let auth = authenticate(&state, &headers, &params, Some(ApiKeyScope::ReadListen)).await?;
    let raw_id = param(&params, "id").ok_or_else(|| SubsonicError::invalid("missing id"))?;
    let track_id = parse_id(raw_id, "track")?;
    let (track, _library) = require_track_access(&state.db, &auth, track_id)
        .await
        .map_err(map_app_error)?;
    let audio = primary_audio_file(&state.db, track.id)
        .await
        .map_err(map_app_error)?
        .ok_or_else(|| SubsonicError::not_found("Audio file"))?;
    let content_type = direct_audio_content_type(&audio.container);
    if method == Method::GET && super::transcode::needs_audio_transcode(&audio.container) {
        let target = param(&params, "format")
            .and_then(super::transcode::AudioTargetFormat::parse)
            .unwrap_or(super::transcode::AudioTargetFormat::Flac);
        let max_br = param(&params, "maxBitRate")
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|&k| k > 0);
        return super::transcode::stream_transcoded_audio(
            std::path::Path::new(&audio.fs_path),
            target,
            max_br,
        )
        .await
        .map_err(map_app_error);
    }
    serve_media_file(
        std::path::Path::new(&audio.fs_path),
        content_type,
        HeaderValue::from_static("inline"),
        method,
        &headers,
    )
    .await
    .map_err(map_app_error)
}

fn is_false(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "false" | "0" | "no"
    )
}

/// `GET /rest/scrobble?id=...&time=...&submission=true|false`
///
/// `submission=true` (default) records a completed play (progress completed,
/// history row, `play_count` increment). `submission=false` is the Subsonic
/// "now playing" notification: authenticated + ACL-checked, no state change.
async fn scrobble(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(params): Query<SubsonicParams>,
) -> Result<Response, SubsonicError> {
    let auth = authenticate(&state, &headers, &params, Some(ApiKeyScope::WriteProgress)).await?;
    let raw_ids = param(&params, "id").ok_or_else(|| SubsonicError::invalid("missing id"))?;
    let submission = param(&params, "submission")
        .map(|raw| !is_false(raw))
        .unwrap_or(true);
    let played_at = param(&params, "time")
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
        let (track, _library) = require_track_access(&state.db, &auth, track_id)
            .await
            .map_err(map_app_error)?;
        if submission {
            record_scrobble(&state.db, auth.account.id, &track, played_at)
                .await
                .map_err(map_app_error)?;
        }
    }
    Ok(ok_envelope(&state, Map::new()).into_response())
}

/// Resolve a `getCoverArt` id to an authorized album id.
///
/// Accepts `al-{album_id}`, `ar-{artist_id}` (first album cover of the artist)
/// and the bare `{album_id}` form.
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

/// `GET /rest/getCoverArt?id=al-{album_id}|ar-{artist_id}|{album_id}` — cached
/// raster cover bytes; never fabricates placeholder artwork.
async fn get_cover_art(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(params): Query<SubsonicParams>,
) -> Result<Response, SubsonicError> {
    let auth = authenticate(&state, &headers, &params, Some(ApiKeyScope::ReadListen)).await?;
    let raw_id = param(&params, "id").ok_or_else(|| SubsonicError::invalid("missing id"))?;
    let album_id = resolve_cover_album(&state, &auth, raw_id).await?;
    match cover_response(&state, album_id, &headers, true)
        .await
        .map_err(map_app_error)?
    {
        Some(response) => Ok(response),
        None => Err(SubsonicError::not_found("Cover art")),
    }
}
