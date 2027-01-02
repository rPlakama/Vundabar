//! Listen home shelves + accessible library list.
//!
//! * `GET /api/v1/listen/libraries` → `Vec<LibraryDto>` (ACL-filtered Listen
//!   libraries with `entry_count` = track count).
//! * `GET /api/v1/listen/home` → [`ListenHomeDto`]:
//!   * `libraries` — accessible Listen libraries;
//!   * `recent_tracks` — tracks ordered `added_at DESC, id DESC`, limit 12;
//!   * `recent_albums` — albums ordered `added_at DESC, id DESC`, limit 12;
//!   * `continue_tracks` — in-progress tracks (`position_ms > 0`, not
//!     completed) ordered by progress recency, limit 12.
//!
//! Every shelf filters by library ACL inside SQL and batch-enriches cards via
//! `listen::cards` (no N+1, no ungranted library leakage).

use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use sqlx::Row;
use vundabar_types::listen::LISTEN_HOME_SHELF_LIMIT;
use vundabar_types::{ApiKeyScope, LibraryDto, ListenHomeDto, MediaSpace};

use crate::auth::acl::accessible_libraries;
use crate::auth::extractors::AuthUser;
use crate::error::AppResult;
use crate::state::AppState;

use super::cards;

/// Home + libraries routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/listen/home", get(home))
        .route("/api/v1/listen/libraries", get(list_libraries))
}

/// `GET /api/v1/listen/libraries`
pub async fn list_libraries(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<Vec<LibraryDto>>> {
    auth.require_scope(ApiKeyScope::ReadListen)?;
    let libraries = accessible_libraries(&state.db, &auth, MediaSpace::Listen).await?;
    Ok(Json(libraries))
}

/// `GET /api/v1/listen/home`
pub async fn home(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<ListenHomeDto>> {
    auth.require_scope(ApiKeyScope::ReadListen)?;
    let account_id = auth.account.id;
    let admin = i64::from(auth.bypasses_library_acl());
    let libraries = accessible_libraries(&state.db, &auth, MediaSpace::Listen).await?;
    let limit = i64::from(LISTEN_HOME_SHELF_LIMIT);
    let recent_tracks = load_recent_tracks(&state, account_id, admin, limit).await?;
    let recent_albums = load_recent_albums(&state, account_id, admin, limit).await?;
    let continue_tracks = load_continue_tracks(&state, account_id, admin, limit).await?;
    Ok(Json(ListenHomeDto {
        libraries,
        recent_tracks,
        recent_albums,
        continue_tracks,
    }))
}

async fn load_recent_tracks(
    state: &AppState,
    account_id: i64,
    admin: i64,
    limit: i64,
) -> AppResult<Vec<vundabar_types::ListenTrackCard>> {
    let rows = sqlx::query(
        "SELECT t.id FROM listen_tracks t
         WHERE (?2 = 1 OR EXISTS (SELECT 1 FROM account_library_access a WHERE a.account_id = ?1 AND a.library_id = t.library_id))
         ORDER BY t.added_at DESC, t.id DESC LIMIT ?3",
    )
    .bind(account_id)
    .bind(admin)
    .bind(limit)
    .fetch_all(state.db.library_ro())
    .await?;
    let ids: Vec<i64> = rows
        .iter()
        .map(|row| row.try_get::<i64, _>("id"))
        .collect::<Result<_, _>>()?;
    cards::track_cards(state, account_id, &ids).await
}

async fn load_recent_albums(
    state: &AppState,
    account_id: i64,
    admin: i64,
    limit: i64,
) -> AppResult<Vec<vundabar_types::ListenAlbumCard>> {
    let rows = sqlx::query(
        "SELECT a.id FROM listen_albums a
         WHERE (?2 = 1 OR EXISTS (SELECT 1 FROM account_library_access al WHERE al.account_id = ?1 AND al.library_id = a.library_id))
         ORDER BY a.added_at DESC, a.id DESC LIMIT ?3",
    )
    .bind(account_id)
    .bind(admin)
    .bind(limit)
    .fetch_all(state.db.library_ro())
    .await?;
    let ids: Vec<i64> = rows
        .iter()
        .map(|row| row.try_get::<i64, _>("id"))
        .collect::<Result<_, _>>()?;
    cards::album_cards(state, &ids).await
}

async fn load_continue_tracks(
    state: &AppState,
    account_id: i64,
    admin: i64,
    limit: i64,
) -> AppResult<Vec<vundabar_types::ListenTrackCard>> {
    let rows = sqlx::query(
        "SELECT p.track_id AS id FROM listen_progress p
         JOIN listen_tracks t ON t.id = p.track_id
         WHERE p.account_id = ?1 AND p.position_ms > 0 AND p.completed = 0
           AND (?2 = 1 OR EXISTS (SELECT 1 FROM account_library_access a WHERE a.account_id = ?1 AND a.library_id = t.library_id))
         ORDER BY p.updated_at DESC, p.track_id DESC LIMIT ?3",
    )
    .bind(account_id)
    .bind(admin)
    .bind(limit)
    .fetch_all(state.db.library_ro())
    .await?;
    let ids: Vec<i64> = rows
        .iter()
        .map(|row| row.try_get::<i64, _>("id"))
        .collect::<Result<_, _>>()?;
    cards::track_cards(state, account_id, &ids).await
}
