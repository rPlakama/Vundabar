//! Shared user collections API (`/api/v1/collections`) for both Watch and Read
//! spaces. Collections are per-account; entries are resolved with ACL checks
//! so a collection can never leak an ungranted library's metadata.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sqlx::Row;
use vundabar_types::{
    ApiKeyScope, CollectionDetailDto, CollectionDto, CollectionEntryDto, CollectionItemsRequest,
    CollectionRef, CreateCollectionRequest, ErrorCode, MediaSpace, OkResponse,
};

use crate::auth::acl::AuthContext;
use crate::auth::extractors::AuthUser;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiJson;
use crate::state::AppState;

/// Query for `GET /api/v1/collections`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CollectionQuery {
    #[serde(default)]
    pub space: Option<String>,
}

/// `GET /api/v1/collections?space=watch|read`
pub async fn list_collections(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    crate::http::extract::ApiQuery(query): crate::http::extract::ApiQuery<CollectionQuery>,
) -> AppResult<Json<Vec<CollectionDto>>> {
    let space = match query.space {
        Some(raw) => Some(
            MediaSpace::parse(&raw)
                .ok_or_else(|| AppError::validation("space must be 'watch' or 'read'"))?,
        ),
        None => None,
    };
    let rows = match space {
        Some(space) => {
            sqlx::query(
                "SELECT c.id, c.name, c.space, c.created_at, c.updated_at,
                        (SELECT count(*) FROM collection_items ci WHERE ci.collection_id = c.id) AS entry_count
                 FROM collections c WHERE c.account_id = ?1 AND c.space = ?2
                 ORDER BY c.name COLLATE NOCASE",
            )
            .bind(auth.account.id)
            .bind(space.as_str())
            .fetch_all(state.db.library())
            .await?
        }
        None => {
            sqlx::query(
                "SELECT c.id, c.name, c.space, c.created_at, c.updated_at,
                        (SELECT count(*) FROM collection_items ci WHERE ci.collection_id = c.id) AS entry_count
                 FROM collections c WHERE c.account_id = ?1
                 ORDER BY c.space, c.name COLLATE NOCASE",
            )
            .bind(auth.account.id)
            .fetch_all(state.db.library())
            .await?
        }
    };
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(collection_from_row(&row)?);
    }
    Ok(Json(out))
}

fn collection_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<CollectionDto> {
    let space_raw: String = row.try_get("space")?;
    let space = MediaSpace::parse(&space_raw)
        .ok_or_else(|| AppError::internal("corrupt collection space"))?;
    Ok(CollectionDto {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        space,
        entry_count: row.try_get("entry_count")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// `POST /api/v1/collections`
pub async fn create_collection(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CreateCollectionRequest>,
) -> AppResult<Json<CollectionDto>> {
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(AppError::validation(
            "collection name must be 1–64 characters",
        ));
    }
    let now = now_ms();
    let result = sqlx::query(
        "INSERT INTO collections (account_id, space, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)",
    )
    .bind(auth.account.id)
    .bind(req.space.as_str())
    .bind(name)
    .bind(now)
    .execute(state.db.library())
    .await;
    let id = match result {
        Ok(done) => done.last_insert_rowid(),
        Err(sqlx::Error::Database(db_err))
            if db_err.message().contains("UNIQUE constraint failed") =>
        {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "a collection with that name already exists in this space",
            ));
        }
        Err(other) => return Err(AppError::from(other)),
    };
    state.db.bump_write_epoch();
    Ok(Json(CollectionDto {
        id,
        name: name.to_owned(),
        space: req.space,
        entry_count: 0,
        created_at: now,
        updated_at: now,
    }))
}

/// Fetch a collection owned by the account (404 otherwise, never leaking other
/// users' collections).
async fn own_collection(
    db: &Db,
    auth: &AuthContext,
    collection_id: i64,
) -> AppResult<CollectionDto> {
    let row = sqlx::query(
        "SELECT c.id, c.name, c.space, c.created_at, c.updated_at,
                (SELECT count(*) FROM collection_items ci WHERE ci.collection_id = c.id) AS entry_count
         FROM collections c WHERE c.id = ?1 AND c.account_id = ?2",
    )
    .bind(collection_id)
    .bind(auth.account.id)
    .fetch_optional(db.library())
    .await?;
    match row {
        Some(row) => collection_from_row(&row),
        None => Err(AppError::not_found("collection not found")),
    }
}

/// `GET /api/v1/collections/{id}` — detail with ACL-resolved entries.
pub async fn get_collection(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(collection_id): Path<i64>,
) -> AppResult<Json<CollectionDetailDto>> {
    let collection = own_collection(&state.db, &auth, collection_id).await?;
    let item_rows = sqlx::query(
        "SELECT entry_id, added_at FROM collection_items WHERE collection_id = ?1 ORDER BY added_at ASC, entry_id ASC",
    )
    .bind(collection_id)
    .fetch_all(state.db.library())
    .await?;

    let mut entries = Vec::with_capacity(item_rows.len());
    for row in item_rows {
        let entry_id: i64 = row.try_get("entry_id")?;
        let added_at: i64 = row.try_get("added_at")?;
        if let Some(entry) =
            resolve_entry(&state.db, &auth, collection.space, entry_id, added_at).await?
        {
            entries.push(entry);
        }
    }
    Ok(Json(CollectionDetailDto {
        collection,
        entries,
    }))
}

/// Resolve one entry to a display row when it exists and is accessible.
async fn resolve_entry(
    db: &Db,
    auth: &AuthContext,
    space: MediaSpace,
    entry_id: i64,
    added_at: i64,
) -> AppResult<Option<CollectionEntryDto>> {
    match space {
        MediaSpace::Watch => {
            let row = sqlx::query(
                "SELECT i.id, i.library_id, i.kind, i.title, i.year, i.palette_seed, i.series_id,
                        s.title AS series_title
                 FROM watch_items i LEFT JOIN watch_series s ON s.id = i.series_id
                 WHERE i.id = ?1",
            )
            .bind(entry_id)
            .fetch_optional(db.library())
            .await?;
            let Some(row) = row else { return Ok(None) };
            let library_id: i64 = row.try_get("library_id")?;
            if !library_accessible(db, auth, library_id).await? {
                return Ok(None);
            }
            let kind: String = row.try_get("kind")?;
            let series_id: Option<i64> = row.try_get("series_id")?;
            let route = match kind.as_str() {
                "episode" => format!(
                    "/watch/series/{}",
                    series_id
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| entry_id.to_string())
                ),
                _ => format!("/watch/item/{entry_id}"),
            };
            Ok(Some(CollectionEntryDto {
                entry_id,
                space,
                title: row.try_get("title")?,
                subtitle: row.try_get("series_title")?,
                year: row.try_get("year")?,
                palette_seed: row
                    .try_get::<Option<i64>, _>("palette_seed")?
                    .map(|v| v as u32),
                route,
                added_at,
            }))
        }
        MediaSpace::Read => {
            let row = sqlx::query(
                "SELECT id, library_id, title, author, year, palette_seed, kind, series_id FROM read_works WHERE id = ?1",
            )
            .bind(entry_id)
            .fetch_optional(db.library())
            .await?;
            let Some(row) = row else { return Ok(None) };
            let library_id: Option<i64> = row.try_get("library_id")?;
            let allowed = match library_id {
                Some(library_id) => library_accessible(db, auth, library_id).await?,
                None => true,
            };
            if !allowed {
                return Ok(None);
            }
            Ok(Some(CollectionEntryDto {
                entry_id,
                space,
                title: row.try_get("title")?,
                subtitle: row.try_get("author")?,
                year: row.try_get("year")?,
                palette_seed: row
                    .try_get::<Option<i64>, _>("palette_seed")?
                    .map(|v| v as u32),
                route: format!("/read/work/{entry_id}"),
                added_at,
            }))
        }
    }
}

async fn library_accessible(db: &Db, auth: &AuthContext, library_id: i64) -> AppResult<bool> {
    if auth.bypasses_library_acl() {
        return Ok(true);
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_library_access WHERE account_id = ?1 AND library_id = ?2",
    )
    .bind(auth.account.id)
    .bind(library_id)
    .fetch_one(db.library())
    .await?;
    Ok(count > 0)
}

/// Detect whether an entry exists in the given space (used before adding).
async fn entry_library_id(
    db: &Db,
    space: MediaSpace,
    entry_id: i64,
) -> AppResult<Option<Option<i64>>> {
    match space {
        MediaSpace::Watch => {
            let row = sqlx::query("SELECT library_id FROM watch_items WHERE id = ?1")
                .bind(entry_id)
                .fetch_optional(db.library())
                .await?;
            Ok(row.map(|r| r.try_get::<i64, _>("library_id").ok()))
        }
        MediaSpace::Read => {
            let row = sqlx::query("SELECT library_id FROM read_works WHERE id = ?1")
                .bind(entry_id)
                .fetch_optional(db.library())
                .await?;
            match row {
                Some(row) => Ok(Some(row.try_get::<Option<i64>, _>("library_id")?)),
                None => Ok(None),
            }
        }
    }
}

/// `DELETE /api/v1/collections/{id}`
pub async fn delete_collection(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(collection_id): Path<i64>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    let collection = own_collection(&state.db, &auth, collection_id).await?;
    sqlx::query("DELETE FROM collections WHERE id = ?1 AND account_id = ?2")
        .bind(collection.id)
        .bind(auth.account.id)
        .execute(state.db.library())
        .await?;
    state.db.bump_write_epoch();
    Ok(Json(OkResponse::ok()))
}

/// `POST /api/v1/collections/{id}/items`
pub async fn add_item(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(collection_id): Path<i64>,
    ApiJson(req): ApiJson<CollectionItemsRequest>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    let collection = own_collection(&state.db, &auth, collection_id).await?;
    if collection.space != req.space {
        return Err(AppError::validation(
            "entry space does not match the collection's space",
        ));
    }
    let Some(library_id) = entry_library_id(&state.db, req.space, req.entry_id).await? else {
        return Err(AppError::not_found("entry not found"));
    };
    if let Some(library_id) = library_id
        && !library_accessible(&state.db, &auth, library_id).await?
    {
        return Err(AppError::forbidden("you do not have access to this entry"));
    }
    let now = now_ms();
    sqlx::query("INSERT OR IGNORE INTO collection_items (collection_id, entry_id, added_at) VALUES (?1, ?2, ?3)")
        .bind(collection.id)
        .bind(req.entry_id)
        .bind(now)
        .execute(state.db.library())
        .await?;
    sqlx::query("UPDATE collections SET updated_at = ?1 WHERE id = ?2")
        .bind(now)
        .bind(collection.id)
        .execute(state.db.library())
        .await?;
    state.db.bump_write_epoch();
    Ok(Json(OkResponse::ok()))
}

/// `DELETE /api/v1/collections/{id}/items/{entry_id}`
pub async fn remove_item(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path((collection_id, entry_id)): Path<(i64, i64)>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    let collection = own_collection(&state.db, &auth, collection_id).await?;
    let result =
        sqlx::query("DELETE FROM collection_items WHERE collection_id = ?1 AND entry_id = ?2")
            .bind(collection.id)
            .bind(entry_id)
            .execute(state.db.library())
            .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("entry is not in this collection"));
    }
    sqlx::query("UPDATE collections SET updated_at = ?1 WHERE id = ?2")
        .bind(now_ms())
        .bind(collection.id)
        .execute(state.db.library())
        .await?;
    state.db.bump_write_epoch();
    Ok(Json(OkResponse::ok()))
}

/// Collection refs (`id`, `name`) for an entry, used by detail endpoints.
pub async fn collection_refs_for(
    db: &Db,
    account_id: i64,
    space: MediaSpace,
    entry_id: i64,
) -> AppResult<Vec<CollectionRef>> {
    let rows = sqlx::query(
        "SELECT c.id, c.name FROM collections c
         JOIN collection_items ci ON ci.collection_id = c.id
         WHERE c.account_id = ?1 AND c.space = ?2 AND ci.entry_id = ?3
         ORDER BY c.name COLLATE NOCASE",
    )
    .bind(account_id)
    .bind(space.as_str())
    .bind(entry_id)
    .fetch_all(db.library())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(CollectionRef {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
        });
    }
    Ok(out)
}

/// Collections routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/collections",
            get(list_collections).post(create_collection),
        )
        .route(
            "/api/v1/collections/{id}",
            get(get_collection).delete(delete_collection),
        )
        .route("/api/v1/collections/{id}/items", post(add_item))
        .route(
            "/api/v1/collections/{id}/items/{entry_id}",
            delete(remove_item),
        )
}
