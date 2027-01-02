//! Listen library browse routes: keyset-paginated artists plus genre and year
//! facets used by the Library tabs (`Artists | Albums | Songs | Years | Genres`).
//!
//! Every handler enforces `read:listen` + library ACL through `listen::access`
//! and avoids N+1 queries by batching artist cards through `listen::cards`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use sqlx::Row;
use vundabar_types::listen::{LISTEN_DEFAULT_LIMIT, LISTEN_MAX_LIMIT};
use vundabar_types::{ListenArtistsPage, ListenFacetItem, ListenFacetsDto};

use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiQuery;
use crate::state::AppState;
use crate::watch::catalog_queries::encode_cursor;

use super::access::{page_info, require_listen_library_access};
use super::cards;
use super::catalog::{library_page_dto, normalize_text, parse_desc, push_cursor};
use super::query::{Bind, FilterBuilder, contains_binds, contains_clause};

/// Browse routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/listen/libraries/{id}/artists", get(list_artists))
        .route("/api/v1/listen/libraries/{id}/genres", get(list_genres))
        .route("/api/v1/listen/libraries/{id}/years", get(list_years))
}

/// Query parameters for `GET /api/v1/listen/libraries/{id}/artists`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ListenArtistsQuery {
    /// `name` (default) | `albums` | `tracks`.
    #[serde(default)]
    pub sort: Option<String>,
    /// `asc` | `desc` (defaults: name asc, albums/tracks desc).
    #[serde(default)]
    pub order: Option<String>,
    /// Case-insensitive substring filter on artist name.
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtistSort {
    Name,
    Albums,
    Tracks,
}

impl ArtistSort {
    fn parse(raw: Option<&str>) -> AppResult<Self> {
        match raw
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("") | Some("name") | Some("title") => Ok(Self::Name),
            Some("albums") => Ok(Self::Albums),
            Some("tracks") | Some("songs") => Ok(Self::Tracks),
            Some(other) => Err(AppError::validation(format!(
                "invalid sort '{other}' (expected name|albums|tracks)"
            ))),
        }
    }

    fn default_desc(self) -> bool {
        matches!(self, Self::Albums | Self::Tracks)
    }

    fn numeric(self) -> bool {
        matches!(self, Self::Albums | Self::Tracks)
    }

    fn expr(self) -> &'static str {
        match self {
            Self::Name => "ar.sort_name",
            Self::Albums => {
                "(SELECT count(*) FROM listen_albums a WHERE a.album_artist_id = ar.id)"
            }
            Self::Tracks => "(SELECT count(*) FROM listen_tracks t WHERE t.artist_id = ar.id)",
        }
    }
}

/// `GET /api/v1/listen/libraries/{id}/artists`
///
/// Query: `sort=name|albums|tracks`, `order=asc|desc`, `q`, `limit` (default 48,
/// max 200), `cursor`.
pub async fn list_artists(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(library_id): Path<i64>,
    ApiQuery(query): ApiQuery<ListenArtistsQuery>,
) -> AppResult<Json<ListenArtistsPage>> {
    let library = require_listen_library_access(&state.db, &auth, library_id).await?;
    let sort = ArtistSort::parse(query.sort.as_deref())?;
    let desc = parse_desc(query.order.as_deref(), sort.default_desc(), "artists")?;
    let limit =
        crate::http::pagination::clamp_limit(query.limit, LISTEN_DEFAULT_LIMIT, LISTEN_MAX_LIMIT);

    let from = "FROM listen_artists ar";
    let mut filters = FilterBuilder::new();
    filters.clause("ar.library_id = ?", [Bind::Int(library_id)]);
    if let Some(term) = normalize_text(&query.q) {
        let columns = ["ar.name"];
        filters.clause(&contains_clause(&columns), contains_binds(&columns, &term));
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
            "ar.id",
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
        "SELECT ar.id, CAST({} AS TEXT) AS cursor_key {from} WHERE {where_sql} ORDER BY {} {dir}, ar.id {dir} LIMIT ?",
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
    let items = cards::artist_cards(&state, &ids).await?;
    let library_dto = library_page_dto(&state, library).await?;
    Ok(Json(ListenArtistsPage {
        library: library_dto,
        items,
        page: page_info(limit, next_cursor.clone(), Some(total)),
        next_cursor,
    }))
}

/// `GET /api/v1/listen/libraries/{id}/genres`
pub async fn list_genres(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(library_id): Path<i64>,
) -> AppResult<Json<ListenFacetsDto>> {
    require_listen_library_access(&state.db, &auth, library_id).await?;
    let rows = sqlx::query(
        "SELECT g.name AS name,
                COUNT(DISTINCT t.album_id) AS album_count,
                COUNT(DISTINCT t.id) AS track_count
         FROM listen_genres g
         JOIN listen_track_genres tg ON tg.genre_id = g.id
         JOIN listen_tracks t ON t.id = tg.track_id
         WHERE t.library_id = ?1
         GROUP BY g.id, g.name
         ORDER BY g.name COLLATE NOCASE ASC",
    )
    .bind(library_id)
    .fetch_all(state.db.library_ro())
    .await?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let name: String = row.try_get("name")?;
        items.push(ListenFacetItem {
            label: name.clone(),
            value: name,
            album_count: row.try_get("album_count")?,
            track_count: row.try_get("track_count")?,
        });
    }
    Ok(Json(ListenFacetsDto { items }))
}

/// `GET /api/v1/listen/libraries/{id}/years` (newest year first).
pub async fn list_years(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(library_id): Path<i64>,
) -> AppResult<Json<ListenFacetsDto>> {
    require_listen_library_access(&state.db, &auth, library_id).await?;
    let rows = sqlx::query(
        "SELECT yr,
                COUNT(DISTINCT album_id) AS album_count,
                COUNT(DISTINCT track_id) AS track_count
         FROM (
             SELECT COALESCE(t.year, a.year) AS yr, t.album_id AS album_id, t.id AS track_id
             FROM listen_tracks t
             LEFT JOIN listen_albums a ON a.id = t.album_id
             WHERE t.library_id = ?1 AND COALESCE(t.year, a.year) IS NOT NULL
         )
         GROUP BY yr
         ORDER BY yr DESC",
    )
    .bind(library_id)
    .fetch_all(state.db.library_ro())
    .await?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let year: i64 = row.try_get("yr")?;
        let text = year.to_string();
        items.push(ListenFacetItem {
            label: text.clone(),
            value: text,
            album_count: row.try_get("album_count")?,
            track_count: row.try_get("track_count")?,
        });
    }
    Ok(Json(ListenFacetsDto { items }))
}
