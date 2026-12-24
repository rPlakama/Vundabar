//! Read home shelves (`GET /api/v1/read/home`): ACL-filtered library tiles,
//! "Continue reading" (progress > 0 and below the finished threshold, most
//! recently updated first) and "Recently added" (accessible libraries, newest
//! `added_at` first).

use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use vundabar_types::{ApiKeyScope, MediaSpace, ReadHomeDto};

use crate::auth::acl::accessible_libraries;
use crate::auth::extractors::AuthUser;
use crate::error::AppResult;
use crate::read::access::ReadWorkRow;
use crate::read::catalog_queries::{
    CONTINUE_MAX_PCT, HOME_CONTINUE_LIMIT, HOME_RECENT_LIMIT, build_cards, placeholders,
    work_from_row,
};
use crate::state::AppState;

/// Routes for the home module.
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/api/v1/read/home", get(get_home))
}

async fn get_home(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<ReadHomeDto>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let db = &state.db;
    let libraries = accessible_libraries(db, &auth, MediaSpace::Read).await?;
    let library_ids: Vec<i64> = libraries.iter().map(|library| library.id).collect();

    let continue_rows = load_continue_reading(db, auth.account.id, &library_ids).await?;
    let recent_rows = load_recently_added(db, &library_ids).await?;

    // One batched context load covers both shelves (no per-row queries).
    let mut all_rows: Vec<ReadWorkRow> =
        Vec::with_capacity(continue_rows.len() + recent_rows.len());
    all_rows.extend(continue_rows.iter().cloned());
    all_rows.extend(recent_rows.iter().cloned());
    let cards = build_cards(db, auth.account.id, &all_rows).await?;
    let mut cards_iter = cards.into_iter();
    let continue_reading: Vec<_> = cards_iter.by_ref().take(continue_rows.len()).collect();
    let recently_added: Vec<_> = cards_iter.take(recent_rows.len()).collect();

    Ok(Json(ReadHomeDto {
        libraries,
        continue_reading,
        recently_added,
    }))
}

/// Works with in-progress reading (AO3 works are always visible to read:read
/// accounts; library works require ACL access).
async fn load_continue_reading(
    db: &crate::db::Db,
    account_id: i64,
    library_ids: &[i64],
) -> AppResult<Vec<ReadWorkRow>> {
    let mut sql = String::from(
        "SELECT w.* FROM read_progress p JOIN read_works w ON w.id = p.work_id WHERE p.account_id = ?1 AND p.pct > 0.0 AND p.pct < ?2",
    );
    if library_ids.is_empty() {
        sql.push_str(" AND w.library_id IS NULL");
    } else {
        sql.push_str(&format!(
            " AND (w.library_id IS NULL OR w.library_id IN ({}))",
            placeholders(3, library_ids.len())
        ));
    }
    let limit_index = if library_ids.is_empty() {
        3
    } else {
        3 + library_ids.len()
    };
    sql.push_str(&format!(
        " ORDER BY p.updated_at DESC, w.id DESC LIMIT ?{limit_index}"
    ));
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(account_id)
        .bind(CONTINUE_MAX_PCT);
    for library_id in library_ids {
        query = query.bind(*library_id);
    }
    query = query.bind(i64::try_from(HOME_CONTINUE_LIMIT).unwrap_or(12));
    let rows = query.fetch_all(db.library()).await?;
    rows.iter().map(work_from_row).collect()
}

/// Newest accessible-library works by `added_at` (AO3 library-less works are
/// not "recently added" to a library).
async fn load_recently_added(
    db: &crate::db::Db,
    library_ids: &[i64],
) -> AppResult<Vec<ReadWorkRow>> {
    if library_ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT w.* FROM read_works w WHERE w.library_id IN ({}) ORDER BY w.added_at DESC, w.id DESC LIMIT ?{}",
        placeholders(1, library_ids.len()),
        library_ids.len() + 1
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for library_id in library_ids {
        query = query.bind(*library_id);
    }
    query = query.bind(i64::try_from(HOME_RECENT_LIMIT).unwrap_or(24));
    let rows = query.fetch_all(db.library()).await?;
    rows.iter().map(work_from_row).collect()
}
