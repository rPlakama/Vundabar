//! Watch catalog routes: library listing (filtered / sorted / keyset
//! paginated), facets, item detail and series detail.
//!
//! Every handler resolves the library through `watch::access` so `read:watch`
//! scope + library ACL are enforced before any catalog row is read.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use sqlx::Row;
use vundabar_types::MediaSpace;
use vundabar_types::PageInfo;
use vundabar_types::watch::{
    WatchFacetsDto, WatchItemsPage, WatchItemsQuery, WatchSeriesListItem, WatchSeriesPage,
    WatchSeriesSummary,
};

use crate::auth::acl::entry_counts;
use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiQuery;
use crate::state::AppState;
use crate::watch::access::{require_library_row, require_watch_library_access};
use crate::watch::catalog_queries::{self, SortKey};
use crate::watch::{cards, detail};

/// Catalog routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/watch/libraries/{id}/items", get(list_items))
        .route("/api/v1/watch/libraries/{id}/series", get(list_series))
        .route("/api/v1/watch/libraries/{id}/facets", get(library_facets))
        .route("/api/v1/watch/items/{id}", get(detail::get_item))
        .route("/api/v1/watch/series/{id}", get(detail::get_series))
}

/// `GET /api/v1/watch/libraries/{id}/items`
///
/// Query: `sort=title|year|added|duration|rating`, `order=asc|desc`,
/// `unwatched=true`, `genre`, `year`, `studio`, `person`, `tag`, `q`,
/// `limit` (default 48, max 200), `cursor` (opaque from `next_cursor`).
pub async fn list_items(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(library_id): Path<i64>,
    ApiQuery(query): ApiQuery<WatchItemsQuery>,
) -> AppResult<Json<WatchItemsPage>> {
    let library = require_library_row(&state.db, &auth, library_id).await?;
    let params = catalog_queries::ListParams::from_query(auth.account.id, &query)?;
    let page = catalog_queries::fetch_items(&state, library_id, &params).await?;
    let items = cards::cards_for_sources(&state, auth.account.id, &page.sources).await?;

    let counts = entry_counts(&state.db, MediaSpace::Watch).await?;
    let entry_count = counts.get(&library_id).copied();
    let library_dto = library.into_dto(entry_count, None);
    let next_cursor = page.next_cursor.clone();
    Ok(Json(WatchItemsPage {
        library: library_dto,
        items,
        page: PageInfo {
            limit: params.limit,
            next_cursor: next_cursor.clone(),
            total: Some(page.total),
        },
        next_cursor,
    }))
}

/// `GET /api/v1/watch/libraries/{id}/series`
///
/// Keyset-paginated series list with batched season counts, episode progress
/// aggregation and versioned series artwork URLs (no N+1 SQL).
///
/// Query: `sort=title|year|added|rating`, `order=asc|desc`, `unwatched=true`,
/// `genre`, `year`, `studio`, `person`, `tag`, `q`, `limit` (default 48,
/// max 200), `cursor` (opaque from `next_cursor`).
pub async fn list_series(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(library_id): Path<i64>,
    ApiQuery(query): ApiQuery<WatchItemsQuery>,
) -> AppResult<Json<WatchSeriesPage>> {
    let library = require_watch_library_access(&state.db, &auth, library_id).await?;
    let params = catalog_queries::ListParams::from_query(auth.account.id, &query)?;
    let sort_expr = series_sort_expr(params.sort)?;
    let (items, total, next_cursor) =
        fetch_series_page(&state, library_id, &params, sort_expr).await?;

    let counts = entry_counts(&state.db, MediaSpace::Watch).await?;
    let entry_count = counts.get(&library_id).copied();
    let library_dto = library.into_dto(entry_count, None);
    Ok(Json(WatchSeriesPage {
        library: library_dto,
        items,
        page: PageInfo {
            limit: params.limit,
            next_cursor: next_cursor.clone(),
            total: Some(total),
        },
        next_cursor,
    }))
}

#[derive(Debug, Clone)]
enum SeriesBind {
    Int(i64),
    Text(String),
}

fn series_sort_expr(sort: SortKey) -> AppResult<&'static str> {
    match sort {
        SortKey::Title => Ok("s.sort_title"),
        SortKey::Year => Ok("COALESCE(s.year, 0)"),
        SortKey::Added => Ok("s.added_at"),
        SortKey::Rating => Ok("CAST(ROUND(COALESCE(s.rating, 0.0) * 1000) AS INTEGER)"),
        SortKey::Duration => Err(AppError::validation(
            "invalid sort 'duration' for series (expected title|year|added|rating)",
        )),
    }
}

fn series_cursor_key(sort: SortKey, summary: &WatchSeriesSummary) -> AppResult<String> {
    match sort {
        SortKey::Title => Ok(summary.sort_title.clone()),
        SortKey::Year => Ok(i64::from(summary.year.unwrap_or(0)).to_string()),
        SortKey::Added => Ok(summary.added_at.to_string()),
        SortKey::Rating => {
            let milli = (f64::from(summary.rating.unwrap_or(0.0)) * 1000.0).round() as i64;
            Ok(milli.to_string())
        }
        SortKey::Duration => Err(AppError::validation(
            "invalid sort 'duration' for series (expected title|year|added|rating)",
        )),
    }
}

fn build_series_filters(
    library_id: i64,
    params: &catalog_queries::ListParams,
    sort_expr: &str,
    include_cursor: bool,
) -> (String, Vec<SeriesBind>) {
    let mut clauses: Vec<String> = vec!["s.library_id = ?".to_owned()];
    let mut binds: Vec<SeriesBind> = vec![SeriesBind::Int(library_id)];
    if params.unwatched {
        clauses.push(
            "EXISTS (SELECT 1 FROM watch_items i WHERE i.series_id = s.id AND i.kind = 'episode' AND NOT EXISTS (SELECT 1 FROM watch_progress wp2 WHERE wp2.account_id = ? AND wp2.item_id = i.id AND wp2.watched = 1))"
                .to_owned(),
        );
        binds.push(SeriesBind::Int(params.account_id));
    }
    if let Some(genre) = &params.genre {
        clauses.push(
            "EXISTS (SELECT 1 FROM watch_items i JOIN watch_item_genres ig ON ig.item_id = i.id JOIN watch_genres g ON g.id = ig.genre_id WHERE i.series_id = s.id AND g.name = ?)"
                .to_owned(),
        );
        binds.push(SeriesBind::Text(genre.clone()));
    }
    if let Some(year) = params.year {
        clauses.push("s.year = ?".to_owned());
        binds.push(SeriesBind::Int(i64::from(year)));
    }
    if let Some(studio) = &params.studio {
        clauses.push(
            "EXISTS (SELECT 1 FROM watch_items i JOIN watch_item_studios ist ON ist.item_id = i.id JOIN watch_studios st ON st.id = ist.studio_id WHERE i.series_id = s.id AND st.name = ?)"
                .to_owned(),
        );
        binds.push(SeriesBind::Text(studio.clone()));
    }
    if let Some(person) = &params.person {
        clauses.push(
            "EXISTS (SELECT 1 FROM watch_items i JOIN watch_item_people ip ON ip.item_id = i.id JOIN watch_people p ON p.id = ip.person_id WHERE i.series_id = s.id AND p.name = ?)"
                .to_owned(),
        );
        binds.push(SeriesBind::Text(person.clone()));
    }
    if let Some(tag) = &params.tag {
        clauses.push(
            "EXISTS (SELECT 1 FROM watch_items i JOIN watch_item_tags it ON it.item_id = i.id JOIN watch_tags t ON t.id = it.tag_id WHERE i.series_id = s.id AND t.name = ?)"
                .to_owned(),
        );
        binds.push(SeriesBind::Text(tag.clone()));
    }
    if let Some(q) = &params.q {
        clauses.push(
            "(instr(lower(s.title), lower(?)) > 0 OR instr(lower(COALESCE(s.overview, '')), lower(?)) > 0)"
                .to_owned(),
        );
        binds.push(SeriesBind::Text(q.clone()));
        binds.push(SeriesBind::Text(q.clone()));
    }
    if include_cursor && let Some(cursor) = &params.cursor {
        let op = params.order.op();
        let value = match params.sort {
            SortKey::Title => SeriesBind::Text(cursor.key.clone()),
            SortKey::Year | SortKey::Added | SortKey::Rating | SortKey::Duration => {
                SeriesBind::Int(cursor.key.parse::<i64>().unwrap_or(0))
            }
        };
        clauses.push(format!(
            "({sort_expr} {op} ? OR ({sort_expr} = ? AND s.id {op} ?))"
        ));
        binds.push(value.clone());
        binds.push(value);
        binds.push(SeriesBind::Int(cursor.id));
    }
    (clauses.join(" AND "), binds)
}

async fn fetch_series_page(
    state: &AppState,
    library_id: i64,
    params: &catalog_queries::ListParams,
    sort_expr: &str,
) -> AppResult<(Vec<WatchSeriesListItem>, i64, Option<String>)> {
    let (count_where, count_binds) = build_series_filters(library_id, params, sort_expr, false);
    let count_sql = format!("SELECT count(*) AS total FROM watch_series s WHERE {count_where}");
    let mut count_query = sqlx::query(sqlx::AssertSqlSafe(count_sql));
    for bind in count_binds {
        count_query = match bind {
            SeriesBind::Int(value) => count_query.bind(value),
            SeriesBind::Text(value) => count_query.bind(value),
        };
    }
    let total: i64 = count_query
        .fetch_one(state.db.library())
        .await?
        .try_get("total")?;

    let (where_sql, binds) = build_series_filters(library_id, params, sort_expr, true);
    let dir = params.order.sql();
    let sql = format!(
        "SELECT s.id, s.library_id, s.title, s.sort_title, s.year, s.overview,
                s.rating, s.palette_seed, s.added_at, s.updated_at,
                COUNT(ep.id) AS episode_count,
                COALESCE(SUM(CASE WHEN wp.watched = 1 THEN 1 ELSE 0 END), 0) AS watched_count,
                COALESCE(AVG(
                    CASE
                        WHEN wp.watched = 1 THEN 100.0
                        WHEN wp.duration_ms > 0 THEN MIN(100.0, MAX(0.0, CAST(wp.position_ms AS REAL) * 100.0 / CAST(wp.duration_ms AS REAL)))
                        ELSE 0.0
                    END
                ), 0.0) AS progress_pct
         FROM watch_series s
         LEFT JOIN watch_items ep ON ep.series_id = s.id AND ep.kind = 'episode'
         LEFT JOIN watch_progress wp ON wp.item_id = ep.id AND wp.account_id = ?
         WHERE {where_sql}
         GROUP BY s.id
         ORDER BY {sort_expr} {dir}, s.id {dir}
         LIMIT ?"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(params.account_id);
    for bind in binds {
        query = match bind {
            SeriesBind::Int(value) => query.bind(value),
            SeriesBind::Text(value) => query.bind(value),
        };
    }
    query = query.bind(i64::from(params.limit) + 1);

    let rows = query.fetch_all(state.db.library()).await?;
    let limit = params.limit as usize;
    let has_more = rows.len() > limit;
    let page_rows = &rows[..rows.len().min(limit)];
    if page_rows.is_empty() {
        return Ok((Vec::new(), total, None));
    }

    let mut series_ids: Vec<i64> = Vec::with_capacity(page_rows.len());
    for row in page_rows {
        series_ids.push(row.try_get("id")?);
    }

    let season_sql = format!(
        "SELECT series_id, COUNT(*) AS season_count FROM watch_seasons
         WHERE series_id IN ({}) GROUP BY series_id",
        crate::db::qmarks(series_ids.len())
    );
    let mut season_query = sqlx::query(sqlx::AssertSqlSafe(season_sql));
    for id in &series_ids {
        season_query = season_query.bind(*id);
    }
    let mut season_counts: HashMap<i64, i64> = HashMap::new();
    for row in season_query.fetch_all(state.db.library()).await? {
        season_counts.insert(row.try_get("series_id")?, row.try_get("season_count")?);
    }

    let artwork = cards::load_artwork_index(state, &[], &series_ids).await?;
    let mut items: Vec<WatchSeriesListItem> = Vec::with_capacity(page_rows.len());
    for row in page_rows {
        let id: i64 = row.try_get("id")?;
        let summary = WatchSeriesSummary {
            id,
            library_id: row.try_get("library_id")?,
            title: row.try_get("title")?,
            sort_title: row.try_get("sort_title")?,
            year: row.try_get("year")?,
            overview: row.try_get("overview")?,
            rating: row.try_get::<Option<f64>, _>("rating")?.map(|v| v as f32),
            poster_url: artwork.series_poster_url(id),
            backdrop_url: artwork.series_backdrop_url(id),
            palette_seed: row
                .try_get::<Option<i64>, _>("palette_seed")?
                .map(|v| v as u32),
            season_count: season_counts.get(&id).copied().unwrap_or(0),
            episode_count: row.try_get("episode_count")?,
            added_at: row.try_get("added_at")?,
            updated_at: row.try_get("updated_at")?,
        };
        items.push(WatchSeriesListItem {
            summary,
            watched_count: row.try_get("watched_count")?,
            progress_pct: row.try_get::<f64, _>("progress_pct")?.clamp(0.0, 100.0),
        });
    }

    let next_cursor = if has_more {
        match items.last() {
            Some(last) => Some(catalog_queries::encode_cursor(
                &series_cursor_key(params.sort, &last.summary)?,
                last.summary.id,
            )),
            None => None,
        }
    } else {
        None
    };
    Ok((items, total, next_cursor))
}

/// `GET /api/v1/watch/libraries/{id}/facets`
pub async fn library_facets(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(library_id): Path<i64>,
) -> AppResult<Json<WatchFacetsDto>> {
    let _library = require_library_row(&state.db, &auth, library_id).await?;
    Ok(Json(catalog_queries::facets(&state, library_id).await?))
}
