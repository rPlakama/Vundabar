//! Watch catalog routes: library listing (filtered / sorted / keyset
//! paginated), facets, item detail and series detail.
//!
//! Every handler resolves the library through `watch::access` so `read:watch`
//! scope + library ACL are enforced before any catalog row is read.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use vundabar_types::MediaSpace;
use vundabar_types::PageInfo;
use vundabar_types::watch::{WatchFacetsDto, WatchItemsPage, WatchItemsQuery};

use crate::auth::acl::entry_counts;
use crate::auth::extractors::AuthUser;
use crate::error::AppResult;
use crate::http::extract::ApiQuery;
use crate::state::AppState;
use crate::watch::access::require_library_row;
use crate::watch::{cards, catalog_queries, detail};

/// Catalog routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/watch/libraries/{id}/items", get(list_items))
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

/// `GET /api/v1/watch/libraries/{id}/facets`
pub async fn library_facets(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(library_id): Path<i64>,
) -> AppResult<Json<WatchFacetsDto>> {
    let _library = require_library_row(&state.db, &auth, library_id).await?;
    Ok(Json(catalog_queries::facets(&state, library_id).await?))
}
