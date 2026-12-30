//! Watch home shelves + accessible library list.
//!
//! * `GET /api/v1/watch/libraries` → `Vec<LibraryDto>` (ACL-filtered Watch
//!   libraries with `entry_count`).
//! * `GET /api/v1/watch/home` → `WatchHomeDto`:
//!   * `libraries` — accessible Watch libraries;
//!   * `continue_watching` — in-progress items (`position_ms > 0`, not watched)
//!     ordered by progress recency, limit 12;
//!   * `next_up` — per series with any watched/in-progress episode, the first
//!     unwatched episode after the last engaged `(season, episode)` (fallback:
//!     first unwatched), ordered by progress recency, limit 12;
//!   * `recently_added` — items ordered `added_at DESC, id DESC`, limit 12.
//!
//! All shelf queries batch progress/artwork lookups through `watch::cards`;
//! ACL filtering happens in SQL (no N+1, no ungranted library leakage).

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use sqlx::Row;
use vundabar_types::watch::{WatchHomeDto, WatchItemCard, WatchLibraryShelf};
use vundabar_types::{ApiKeyScope, LibraryDto, MediaSpace};

use crate::auth::acl::accessible_libraries;
use crate::auth::extractors::AuthUser;
use crate::error::AppResult;
use crate::state::AppState;
use crate::watch::cards::{self, CARD_COLUMNS, CardSource, card_source_from_row};

/// Shelf size for continue watching / next up / recently added.
const HOME_SHELF_LIMIT: i64 = 12;
/// Maximum series considered for the Next Up shelf.
const NEXT_UP_SERIES_LIMIT: i64 = 24;

/// ACL predicate shared by the shelf queries: `i.library_id` must be granted
/// to account `?1`, unless `?2 = 1` (admin).
const ACL_PREDICATE: &str = "(?2 = 1 OR EXISTS (SELECT 1 FROM account_library_access a WHERE a.account_id = ?1 AND a.library_id = i.library_id))";

/// Home + libraries routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/watch/home", get(home))
        .route("/api/v1/watch/libraries", get(list_libraries))
}

/// `GET /api/v1/watch/libraries`
pub async fn list_libraries(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<Vec<LibraryDto>>> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let libraries = accessible_libraries(&state.db, &auth, MediaSpace::Watch).await?;
    Ok(Json(libraries))
}

/// `GET /api/v1/watch/home`
pub async fn home(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<WatchHomeDto>> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let account_id = auth.account.id;
    let admin = i64::from(auth.bypasses_library_acl());
    let libraries = accessible_libraries(&state.db, &auth, MediaSpace::Watch).await?;
    let continue_watching = load_continue_watching(&state, account_id, admin).await?;
    let next_up = load_next_up(&state, account_id, admin).await?;
    let recently_added = load_recently_added(&state, account_id, admin).await?;
    let library_shelves = load_library_shelves(&state, account_id, &libraries).await?;
    Ok(Json(WatchHomeDto {
        libraries,
        continue_watching,
        next_up,
        recently_added,
        library_shelves,
    }))
}

async fn load_continue_watching(
    state: &AppState,
    account_id: i64,
    admin: i64,
) -> AppResult<Vec<WatchItemCard>> {
    let sql = format!(
        "SELECT {CARD_COLUMNS} FROM watch_progress p
         JOIN watch_items i ON i.id = p.item_id
         LEFT JOIN watch_series s ON s.id = i.series_id
         WHERE p.account_id = ?1 AND p.position_ms > 0 AND p.watched = 0
           AND i.kind IN ('film', 'episode') AND {ACL_PREDICATE}
         ORDER BY p.updated_at DESC, i.id DESC LIMIT ?3"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(account_id)
        .bind(admin)
        .bind(HOME_SHELF_LIMIT)
        .fetch_all(state.db.library())
        .await?;
    let sources: Vec<CardSource> = rows
        .iter()
        .map(card_source_from_row)
        .collect::<AppResult<Vec<_>>>()?;
    cards::cards_for_sources(state, account_id, &sources).await
}

async fn load_recently_added(
    state: &AppState,
    account_id: i64,
    admin: i64,
) -> AppResult<Vec<WatchItemCard>> {
    let sql = format!(
        "SELECT {CARD_COLUMNS} FROM watch_items i
         LEFT JOIN watch_series s ON s.id = i.series_id
         WHERE i.kind IN ('film', 'episode') AND {ACL_PREDICATE}
         ORDER BY i.added_at DESC, i.id DESC LIMIT ?3"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(account_id)
        .bind(admin)
        .bind(HOME_SHELF_LIMIT)
        .fetch_all(state.db.library())
        .await?;
    let sources: Vec<CardSource> = rows
        .iter()
        .map(card_source_from_row)
        .collect::<AppResult<Vec<_>>>()?;
    cards::cards_for_sources(state, account_id, &sources).await
}

async fn load_next_up(
    state: &AppState,
    account_id: i64,
    admin: i64,
) -> AppResult<Vec<WatchItemCard>> {
    // Series touched by the account's progress (watched or in progress),
    // most recently engaged first.
    let series_sql = format!(
        "SELECT i.series_id AS series_id, MAX(p.updated_at) AS last_at
         FROM watch_progress p
         JOIN watch_items i ON i.id = p.item_id
         WHERE p.account_id = ?1 AND i.series_id IS NOT NULL
           AND (p.watched = 1 OR p.position_ms > 0) AND {ACL_PREDICATE}
         GROUP BY i.series_id
         ORDER BY last_at DESC, i.series_id DESC LIMIT ?3"
    );
    let series_rows = sqlx::query(sqlx::AssertSqlSafe(series_sql))
        .bind(account_id)
        .bind(admin)
        .bind(NEXT_UP_SERIES_LIMIT)
        .fetch_all(state.db.library())
        .await?;
    let mut series_order: Vec<i64> = Vec::with_capacity(series_rows.len());
    for row in &series_rows {
        series_order.push(row.try_get("series_id")?);
    }
    if series_order.is_empty() {
        return Ok(Vec::new());
    }

    // Batch-load all episodes of those series (season/episode ordered).
    let mut placeholders = String::new();
    for index in 0..series_order.len() {
        if index > 0 {
            placeholders.push(',');
        }
        placeholders.push('?');
    }
    let episode_sql = format!(
        "SELECT {CARD_COLUMNS} FROM watch_items i
         LEFT JOIN watch_series s ON s.id = i.series_id
         WHERE i.kind = 'episode' AND i.series_id IN ({placeholders})
         ORDER BY i.series_id, i.season_number, i.episode_number, i.id"
    );
    let mut episode_query = sqlx::query(sqlx::AssertSqlSafe(episode_sql));
    for series_id in &series_order {
        episode_query = episode_query.bind(*series_id);
    }
    let episode_rows = episode_query.fetch_all(state.db.library()).await?;
    let mut grouped: HashMap<i64, Vec<CardSource>> = HashMap::new();
    let mut all_ids: Vec<i64> = Vec::with_capacity(episode_rows.len());
    for row in &episode_rows {
        let source = card_source_from_row(row)?;
        all_ids.push(source.id);
        if let Some(series_id) = source.series_id {
            grouped.entry(series_id).or_default().push(source);
        }
    }
    let progress = cards::load_progress_dtos(state, account_id, &all_ids).await?;

    let mut chosen: Vec<CardSource> = Vec::new();
    for series_id in &series_order {
        let Some(episodes) = grouped.get(series_id) else {
            continue;
        };
        if let Some(index) = cards::pick_next_up(episodes, &progress) {
            chosen.push(episodes[index].clone());
        }
        if chosen.len() >= HOME_SHELF_LIMIT as usize {
            break;
        }
    }
    cards::cards_for_sources(state, account_id, &chosen).await
}

/// Per-library horizontal shelves (up to `HOME_SHELF_LIMIT` newest items per
/// library, deduplicated by `series_id` so Series libraries show distinct shows
/// rather than repeated episodes of one show). Single SQL query + one batched
/// card enrichment pass.
async fn load_library_shelves(
    state: &AppState,
    account_id: i64,
    libraries: &[LibraryDto],
) -> AppResult<Vec<WatchLibraryShelf>> {
    if libraries.is_empty() {
        return Ok(Vec::new());
    }
    let mut placeholders = String::new();
    for index in 0..libraries.len() {
        if index > 0 {
            placeholders.push(',');
        }
        placeholders.push('?');
    }
    let sql = format!(
        "WITH dedup AS (
            SELECT i.id, i.library_id, i.added_at,
                   ROW_NUMBER() OVER (
                       PARTITION BY i.library_id, COALESCE(i.series_id, -i.id)
                       ORDER BY i.added_at DESC, i.id DESC
                   ) AS series_rn
            FROM watch_items i
            WHERE i.kind IN ('film', 'episode') AND i.library_id IN ({placeholders})
         ),
         ranked AS (
            SELECT id, library_id, added_at,
                   ROW_NUMBER() OVER (
                       PARTITION BY library_id
                       ORDER BY added_at DESC, id DESC
                   ) AS lib_rn
            FROM dedup
            WHERE series_rn = 1
         )
         SELECT {CARD_COLUMNS}
         FROM ranked r
         JOIN watch_items i ON i.id = r.id
         LEFT JOIN watch_series s ON s.id = i.series_id
         WHERE r.lib_rn <= ?
         ORDER BY r.library_id ASC, r.lib_rn ASC"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for lib in libraries {
        query = query.bind(lib.id);
    }
    query = query.bind(HOME_SHELF_LIMIT);
    let rows = query.fetch_all(state.db.library()).await?;
    let sources: Vec<CardSource> = rows
        .iter()
        .map(card_source_from_row)
        .collect::<AppResult<Vec<_>>>()?;
    let cards = cards::cards_for_sources(state, account_id, &sources).await?;
    let mut by_library: HashMap<i64, Vec<WatchItemCard>> = HashMap::new();
    for card in cards {
        by_library.entry(card.library_id).or_default().push(card);
    }
    Ok(libraries
        .iter()
        .map(|lib| WatchLibraryShelf {
            library: lib.clone(),
            items: by_library.remove(&lib.id).unwrap_or_default(),
        })
        .collect())
}
