//! Listen catalog routes: keyset-paginated album/track listings and
//! album/artist/track detail payloads.
//!
//! Every handler resolves the library, track, album or artist through
//! `listen::access` so `read:listen` scope + library ACL are enforced before
//! any catalog row is read. Listings use the shared opaque keyset cursor
//! (`watch::catalog_queries::{encode_cursor, decode_cursor}`) and the
//! `items` + `PageInfo` + `next_cursor` page shape used by Watch/Read.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use sqlx::Row;
use vundabar_types::listen::{LISTEN_DEFAULT_LIMIT, LISTEN_MAX_LIMIT};
use vundabar_types::{
    ListenAlbumDetailDto, ListenAlbumsPage, ListenArtistDetailDto, ListenTrackDetailDto,
    ListenTracksPage, MediaSpace,
};

use crate::auth::acl::entry_counts;
use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiQuery;
use crate::state::AppState;
use crate::watch::catalog_queries::{decode_cursor, encode_cursor};

use super::access::{
    album_palette, album_palettes, audio_stream_url, page_info, primary_audio_file,
    require_album_access, require_artist_access, require_listen_library_access,
    require_track_access,
};
use super::cards;
use super::progress::load_progress;
use super::query::{Bind, FilterBuilder, contains_binds, contains_clause};

/// Catalog routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/listen/libraries/{id}/albums", get(list_albums))
        .route("/api/v1/listen/libraries/{id}/tracks", get(list_tracks))
        .route("/api/v1/listen/albums/{id}", get(get_album))
        .route("/api/v1/listen/artists/{id}", get(get_artist))
        .route("/api/v1/listen/tracks/{id}", get(get_track))
}

// ---------------------------------------------------------------------------
// Query parameters
// ---------------------------------------------------------------------------

/// Query parameters for `GET /api/v1/listen/libraries/{id}/albums`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ListenAlbumsQuery {
    /// `title` (default) | `artist` | `year` | `added`.
    #[serde(default)]
    pub sort: Option<String>,
    /// `asc` | `desc` (defaults: title/artist asc, year/added desc).
    #[serde(default)]
    pub order: Option<String>,
    /// Case-insensitive substring filter on album title / artist name.
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub artist_id: Option<i64>,
    /// Only albums containing a track in this genre (case-insensitive).
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Query parameters for `GET /api/v1/listen/libraries/{id}/tracks`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ListenTracksQuery {
    /// `title` (default) | `artist` | `album` | `added` | `duration`.
    #[serde(default)]
    pub sort: Option<String>,
    /// `asc` | `desc` (defaults: title/artist/album/duration asc, added desc).
    #[serde(default)]
    pub order: Option<String>,
    /// Case-insensitive substring filter on title / artist / album.
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub album_id: Option<i64>,
    #[serde(default)]
    pub artist_id: Option<i64>,
    /// Only tracks carrying this genre (case-insensitive).
    #[serde(default)]
    pub genre: Option<String>,
    /// Only tracks released in this year (matches track or owning album year).
    #[serde(default)]
    pub year: Option<i32>,
    /// `true` → only liked tracks; `false` → only unliked tracks.
    #[serde(default)]
    pub liked: Option<bool>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AlbumSort {
    Title,
    Artist,
    Year,
    Added,
}

impl AlbumSort {
    fn parse(raw: Option<&str>) -> AppResult<Self> {
        match raw
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("") | Some("title") => Ok(Self::Title),
            Some("artist") => Ok(Self::Artist),
            Some("year") => Ok(Self::Year),
            Some("added") | Some("recent") => Ok(Self::Added),
            Some(other) => Err(AppError::validation(format!(
                "invalid sort '{other}' (expected title|artist|year|added)"
            ))),
        }
    }

    fn default_desc(self) -> bool {
        matches!(self, Self::Year | Self::Added)
    }

    fn numeric(self) -> bool {
        matches!(self, Self::Year | Self::Added)
    }

    fn expr(self) -> &'static str {
        match self {
            Self::Title => "a.sort_title",
            // Composite key: artist, then album title (so keyset paging keeps
            // albums of one artist alphabetically together).
            Self::Artist => "COALESCE(ar.sort_name, '') || char(31) || a.sort_title",
            Self::Year => "COALESCE(a.year, 0)",
            Self::Added => "a.added_at",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrackSort {
    Title,
    Artist,
    Album,
    Added,
    Duration,
}

impl TrackSort {
    fn parse(raw: Option<&str>) -> AppResult<Self> {
        match raw
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("") | Some("title") => Ok(Self::Title),
            Some("artist") => Ok(Self::Artist),
            Some("album") => Ok(Self::Album),
            Some("added") | Some("recent") => Ok(Self::Added),
            Some("duration") => Ok(Self::Duration),
            Some(other) => Err(AppError::validation(format!(
                "invalid sort '{other}' (expected title|artist|album|added|duration)"
            ))),
        }
    }

    fn default_desc(self) -> bool {
        matches!(self, Self::Added)
    }

    fn numeric(self) -> bool {
        matches!(self, Self::Added | Self::Duration)
    }

    fn expr(self) -> &'static str {
        match self {
            Self::Title => "t.sort_title",
            // Composite keys keep related tracks grouped (artist → title,
            // album → disc → track → title) while staying a single text cursor key.
            Self::Artist => "lower(COALESCE(t.artist_name, '')) || char(31) || t.sort_title",
            Self::Album => {
                "lower(COALESCE(t.album_title, a.title, '')) || char(31) || printf('%03d', t.disc_no) || char(31) || printf('%04d', COALESCE(t.track_no, 0)) || char(31) || t.sort_title"
            }
            Self::Added => "t.added_at",
            Self::Duration => "t.duration_ms",
        }
    }
}

pub(crate) fn parse_desc(raw: Option<&str>, default_desc: bool, field: &str) -> AppResult<bool> {
    match raw
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        None | Some("") => Ok(default_desc),
        Some("asc") | Some("ascending") => Ok(false),
        Some("desc") | Some("descending") => Ok(true),
        Some(other) => Err(AppError::validation(format!(
            "invalid order '{other}' for {field} (expected asc|desc)"
        ))),
    }
}

pub(crate) fn normalize_text(raw: &Option<String>) -> Option<String> {
    raw.as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub(crate) fn push_cursor(
    filters: &mut FilterBuilder,
    expr: &str,
    id_column: &str,
    desc: bool,
    numeric: bool,
    cursor: &str,
) -> AppResult<()> {
    let Some(cursor) = decode_cursor(cursor) else {
        return Err(AppError::validation("invalid cursor"));
    };
    let (op, bind) = if numeric {
        let key = cursor
            .key
            .parse::<i64>()
            .map_err(|_| AppError::validation("invalid cursor"))?;
        (if desc { "<" } else { ">" }, Bind::Int(key))
    } else {
        (if desc { "<" } else { ">" }, Bind::Text(cursor.key))
    };
    filters.clause(
        &format!("({expr} {op} ? OR ({expr} = ? AND {id_column} {op} ?))"),
        [bind.clone(), bind, Bind::Int(cursor.id)],
    );
    Ok(())
}

pub(crate) async fn library_page_dto(
    state: &AppState,
    library: crate::auth::acl::LibraryRow,
) -> AppResult<vundabar_types::LibraryDto> {
    let counts = entry_counts(&state.db, MediaSpace::Listen).await?;
    let entry_count = counts.get(&library.id).copied();
    Ok(library.into_dto(entry_count, None))
}

// ---------------------------------------------------------------------------
// Listings
// ---------------------------------------------------------------------------

/// `GET /api/v1/listen/libraries/{id}/albums`
///
/// Query: `sort=title|artist|year|added`, `order=asc|desc`, `q`, `year`,
/// `artist_id`, `genre`, `limit` (default 48, max 200), `cursor`.
pub async fn list_albums(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(library_id): Path<i64>,
    ApiQuery(query): ApiQuery<ListenAlbumsQuery>,
) -> AppResult<Json<ListenAlbumsPage>> {
    let library = require_listen_library_access(&state.db, &auth, library_id).await?;
    let sort = AlbumSort::parse(query.sort.as_deref())?;
    let desc = parse_desc(query.order.as_deref(), sort.default_desc(), "albums")?;
    let limit =
        crate::http::pagination::clamp_limit(query.limit, LISTEN_DEFAULT_LIMIT, LISTEN_MAX_LIMIT);

    let from = "FROM listen_albums a LEFT JOIN listen_artists ar ON ar.id = a.album_artist_id";
    let mut filters = FilterBuilder::new();
    filters.clause("a.library_id = ?", [Bind::Int(library_id)]);
    if let Some(term) = normalize_text(&query.q) {
        let columns = ["a.title", "ar.name"];
        filters.clause(&contains_clause(&columns), contains_binds(&columns, &term));
    }
    if let Some(year) = query.year {
        filters.clause("a.year = ?", [Bind::Int(i64::from(year))]);
    }
    if let Some(artist_id) = query.artist_id {
        filters.clause("a.album_artist_id = ?", [Bind::Int(artist_id)]);
    }
    if let Some(genre) = normalize_text(&query.genre) {
        filters.clause(
            "EXISTS (SELECT 1 FROM listen_tracks gt JOIN listen_track_genres gtg ON gtg.track_id = gt.id JOIN listen_genres gg ON gg.id = gtg.genre_id WHERE gt.album_id = a.id AND gg.name = ? COLLATE NOCASE)",
            [Bind::Text(genre)],
        );
    }
    if let Some(raw_cursor) = query
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        push_cursor(
            &mut filters,
            sort.expr(),
            "a.id",
            desc,
            sort.numeric(),
            raw_cursor,
        )?;
    }

    let where_sql = filters.where_sql();
    let count_sql = format!("SELECT count(*) AS total {from} WHERE {where_sql}");
    let total: i64 = filters
        .build_query(count_sql, &[], &[])
        .fetch_one(state.db.library_ro())
        .await?
        .try_get("total")?;

    let dir = if desc { "DESC" } else { "ASC" };
    let page_sql = format!(
        "SELECT a.id, CAST({} AS TEXT) AS cursor_key {from} WHERE {where_sql} ORDER BY {} {dir}, a.id {dir} LIMIT ?",
        sort.expr(),
        sort.expr()
    );
    let rows = filters
        .build_query(page_sql, &[], &[Bind::Int(i64::from(limit) + 1)])
        .fetch_all(state.db.library_ro())
        .await?;
    let has_more = rows.len() > limit as usize;
    let mut ids: Vec<i64> = Vec::with_capacity(rows.len().min(limit as usize));
    let mut next_cursor = None;
    for row in rows.iter().take(limit as usize) {
        let id: i64 = row.try_get("id")?;
        ids.push(id);
        let key: String = row.try_get("cursor_key")?;
        next_cursor = Some(encode_cursor(&key, id));
    }
    if !has_more {
        next_cursor = None;
    }
    let items = cards::album_cards(&state, &ids).await?;
    let library_dto = library_page_dto(&state, library).await?;
    Ok(Json(ListenAlbumsPage {
        library: library_dto,
        items,
        page: page_info(limit, next_cursor.clone(), Some(total)),
        next_cursor,
    }))
}

/// `GET /api/v1/listen/libraries/{id}/tracks`
///
/// Query: `sort=title|artist|album|added|duration`, `order=asc|desc`, `q`,
/// `album_id`, `artist_id`, `genre`, `liked`, `limit` (default 48, max 200),
/// `cursor`.
pub async fn list_tracks(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(library_id): Path<i64>,
    ApiQuery(query): ApiQuery<ListenTracksQuery>,
) -> AppResult<Json<ListenTracksPage>> {
    let library = require_listen_library_access(&state.db, &auth, library_id).await?;
    let account_id = auth.account.id;
    let sort = TrackSort::parse(query.sort.as_deref())?;
    let desc = parse_desc(query.order.as_deref(), sort.default_desc(), "tracks")?;
    let limit =
        crate::http::pagination::clamp_limit(query.limit, LISTEN_DEFAULT_LIMIT, LISTEN_MAX_LIMIT);

    let from = "FROM listen_tracks t LEFT JOIN listen_albums a ON a.id = t.album_id";
    let mut filters = FilterBuilder::new();
    filters.clause("t.library_id = ?", [Bind::Int(library_id)]);
    if let Some(term) = normalize_text(&query.q) {
        let columns = ["t.title", "t.artist_name", "t.album_title"];
        filters.clause(&contains_clause(&columns), contains_binds(&columns, &term));
    }
    if let Some(album_id) = query.album_id {
        filters.clause("t.album_id = ?", [Bind::Int(album_id)]);
    }
    if let Some(artist_id) = query.artist_id {
        filters.clause("t.artist_id = ?", [Bind::Int(artist_id)]);
    }
    if let Some(genre) = normalize_text(&query.genre) {
        filters.clause(
            "EXISTS (SELECT 1 FROM listen_track_genres gtg JOIN listen_genres gg ON gg.id = gtg.genre_id WHERE gtg.track_id = t.id AND gg.name = ? COLLATE NOCASE)",
            [Bind::Text(genre)],
        );
    }
    if let Some(year) = query.year {
        filters.clause("COALESCE(t.year, a.year) = ?", [Bind::Int(i64::from(year))]);
    }
    match query.liked {
        Some(true) => filters.clause(
            "EXISTS (SELECT 1 FROM likes lk WHERE lk.account_id = ? AND lk.space = 'listen' AND lk.entry_id = t.id)",
            [Bind::Int(account_id)],
        ),
        Some(false) => filters.clause(
            "NOT EXISTS (SELECT 1 FROM likes lk WHERE lk.account_id = ? AND lk.space = 'listen' AND lk.entry_id = t.id)",
            [Bind::Int(account_id)],
        ),
        None => {}
    }
    if let Some(raw_cursor) = query
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        push_cursor(
            &mut filters,
            sort.expr(),
            "t.id",
            desc,
            sort.numeric(),
            raw_cursor,
        )?;
    }

    let where_sql = filters.where_sql();
    let count_sql = format!("SELECT count(*) AS total {from} WHERE {where_sql}");
    let total: i64 = filters
        .build_query(count_sql, &[], &[])
        .fetch_one(state.db.library_ro())
        .await?
        .try_get("total")?;

    let dir = if desc { "DESC" } else { "ASC" };
    let page_sql = format!(
        "SELECT t.id, CAST({} AS TEXT) AS cursor_key {from} WHERE {where_sql} ORDER BY {} {dir}, t.id {dir} LIMIT ?",
        sort.expr(),
        sort.expr()
    );
    let rows = filters
        .build_query(page_sql, &[], &[Bind::Int(i64::from(limit) + 1)])
        .fetch_all(state.db.library_ro())
        .await?;
    let has_more = rows.len() > limit as usize;
    let mut ids: Vec<i64> = Vec::with_capacity(rows.len().min(limit as usize));
    let mut next_cursor = None;
    for row in rows.iter().take(limit as usize) {
        let id: i64 = row.try_get("id")?;
        ids.push(id);
        let key: String = row.try_get("cursor_key")?;
        next_cursor = Some(encode_cursor(&key, id));
    }
    if !has_more {
        next_cursor = None;
    }
    let items = cards::track_cards(&state, account_id, &ids).await?;
    let library_dto = library_page_dto(&state, library).await?;
    Ok(Json(ListenTracksPage {
        library: library_dto,
        items,
        page: page_info(limit, next_cursor.clone(), Some(total)),
        next_cursor,
    }))
}

// ---------------------------------------------------------------------------
// Details
// ---------------------------------------------------------------------------

/// `GET /api/v1/listen/albums/{id}` — album card + ordered tracks + palette.
pub async fn get_album(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(album_id): Path<i64>,
) -> AppResult<Json<ListenAlbumDetailDto>> {
    let (album, _library) = require_album_access(&state.db, &auth, album_id).await?;
    let rows = sqlx::query(
        "SELECT t.id FROM listen_tracks t WHERE t.album_id = ?1
         ORDER BY t.disc_no ASC, (t.track_no IS NULL) ASC, t.track_no ASC, t.sort_title ASC, t.id ASC",
    )
    .bind(album.id)
    .fetch_all(state.db.library_ro())
    .await?;
    let track_ids: Vec<i64> = rows
        .iter()
        .map(|row| row.try_get::<i64, _>("id"))
        .collect::<Result<_, _>>()?;
    let tracks = cards::track_cards(&state, auth.account.id, &track_ids).await?;
    let album_card = cards::album_cards(&state, &[album.id])
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::not_found("listen album not found"))?;
    let palette = album_palette(&state.db, album.id).await?;
    let genres: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT g.name
         FROM listen_tracks t
         JOIN listen_track_genres tg ON tg.track_id = t.id
         JOIN listen_genres g ON g.id = tg.genre_id
         WHERE t.album_id = ?1
         ORDER BY g.name COLLATE NOCASE",
    )
    .bind(album.id)
    .fetch_all(state.db.library_ro())
    .await?;
    let liked = super::progress::album_is_liked(&state.db, auth.account.id, album.id).await?;
    Ok(Json(ListenAlbumDetailDto {
        album: album_card,
        tracks,
        palette,
        overview: album.overview,
        release_date: album.release_date,
        release_type: album.release_type,
        label: album.label,
        catalog_number: album.catalog_number,
        mb_release_id: album.mb_release_id,
        genres,
        liked,
    }))
}

/// `GET /api/v1/listen/artists/{id}` — artist card + albums + tracks.
pub async fn get_artist(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(artist_id): Path<i64>,
) -> AppResult<Json<ListenArtistDetailDto>> {
    let (artist, _library) = require_artist_access(&state.db, &auth, artist_id).await?;
    let artist_card = cards::artist_card(&state, &artist).await?;
    let album_rows = sqlx::query(
        "SELECT id FROM listen_albums WHERE album_artist_id = ?1
         ORDER BY (year IS NULL) ASC, year ASC, sort_title ASC, id ASC",
    )
    .bind(artist.id)
    .fetch_all(state.db.library_ro())
    .await?;
    let album_ids: Vec<i64> = album_rows
        .iter()
        .map(|row| row.try_get::<i64, _>("id"))
        .collect::<Result<_, _>>()?;
    let albums = cards::album_cards(&state, &album_ids).await?;
    let track_rows = sqlx::query(
        "SELECT t.id FROM listen_tracks t LEFT JOIN listen_albums a ON a.id = t.album_id
         WHERE t.artist_id = ?1
         ORDER BY (a.year IS NULL) ASC, a.year ASC, a.sort_title ASC, t.disc_no ASC,
                  (t.track_no IS NULL) ASC, t.track_no ASC, t.sort_title ASC, t.id ASC",
    )
    .bind(artist.id)
    .fetch_all(state.db.library_ro())
    .await?;
    let track_ids: Vec<i64> = track_rows
        .iter()
        .map(|row| row.try_get::<i64, _>("id"))
        .collect::<Result<_, _>>()?;
    let tracks = cards::track_cards(&state, auth.account.id, &track_ids).await?;
    let palettes = album_palettes(&state.db, &album_ids).await?;
    let palette = album_ids
        .iter()
        .find_map(|album_id| palettes.get(album_id).cloned());
    let genres: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT g.name
         FROM listen_tracks t
         JOIN listen_track_genres tg ON tg.track_id = t.id
         JOIN listen_genres g ON g.id = tg.genre_id
         WHERE t.artist_id = ?1
         ORDER BY g.name COLLATE NOCASE",
    )
    .bind(artist.id)
    .fetch_all(state.db.library_ro())
    .await?;
    Ok(Json(ListenArtistDetailDto {
        artist: artist_card,
        albums,
        tracks,
        palette,
        bio: artist.bio,
        disambiguation: artist.disambiguation,
        mb_artist_id: artist.mb_artist_id,
        genres,
    }))
}

/// `GET /api/v1/listen/tracks/{id}` — full track detail.
pub async fn get_track(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(track_id): Path<i64>,
) -> AppResult<Json<ListenTrackDetailDto>> {
    let (track, _library) = require_track_access(&state.db, &auth, track_id).await?;
    let card = cards::track_cards(&state, auth.account.id, &[track.id])
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::not_found("listen track not found"))?;
    let audio = primary_audio_file(&state.db, track.id).await?.map(|file| {
        vundabar_types::ListenAudioFileDto {
            id: file.id,
            track_id: file.track_id,
            library_id: file.library_id,
            container: file.container,
            codec: file.codec,
            sample_rate: file.sample_rate,
            channels: file.channels,
            bits_per_sample: file.bits_per_sample,
            bit_rate: file.bit_rate,
            duration_ms: file.duration_ms,
            is_lossless: file.is_lossless,
            fs_size: file.fs_size,
            has_embedded_cover: file.has_embedded_cover,
            stream_url: audio_stream_url(file.id),
        }
    });
    let genres: Vec<String> = sqlx::query_scalar(
        "SELECT g.name FROM listen_track_genres tg JOIN listen_genres g ON g.id = tg.genre_id
         WHERE tg.track_id = ?1 ORDER BY g.name COLLATE NOCASE",
    )
    .bind(track.id)
    .fetch_all(state.db.library_ro())
    .await?;
    let progress = load_progress(&state.db, auth.account.id, track.id).await?;
    let palette = match track.album_id {
        Some(album_id) => album_palette(&state.db, album_id).await?,
        None => None,
    };
    Ok(Json(ListenTrackDetailDto {
        track: card,
        audio,
        genres,
        progress,
        play_count: track.play_count,
        last_played_at: track.last_played_at,
        overview: track.overview.clone(),
        album_artist_name: track.album_artist_name.clone(),
        palette,
    }))
}
