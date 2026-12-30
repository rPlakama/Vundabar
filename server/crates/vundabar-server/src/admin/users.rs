//! Admin user management: list/create/update/delete accounts, roles, password
//! resets, per-library ACL grants, the access matrix, and session / API-key
//! inspection and revocation.
//!
//! Guards:
//! * the last active admin can never be disabled, demoted or deleted;
//! * an admin can never delete, disable or demote themselves (or reset their
//!   own password through the admin API — use `POST /api/v1/auth/password`);
//! * usernames/passwords are validated with the shared auth policy and hashed
//!   with Argon2id inside `spawn_blocking`; passwords never appear in logs,
//!   activity entries or errors.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path as PathParam, State};
use axum::http::HeaderMap;
use axum::routing::{get, patch};
use axum::{Json, Router};
use serde_json::json;
use vundabar_types::admin::{
    AccessMatrixDto, AdminApiKeyDto, AdminSessionsResponse, AdminUserDto, CreateUserRequest,
    UpdateUserRequest,
};
use vundabar_types::{AccountRole, OkResponse, SessionDto};

use crate::activity::log_admin;
use crate::auth::accounts::{account_by_id, active_admin_count, insert_account, update_password};
use crate::auth::acl::{library_dtos, list_library_rows};
use crate::auth::api_keys::{
    delete_any_api_key, list_all_api_keys, revoke_all_api_keys, revoke_external_api_keys,
};
use crate::auth::extractors::AdminUser;
use crate::auth::password::{hash_password, validate_password, validate_username};
use crate::auth::secret::SecretString;
use crate::auth::session::{delete_session, delete_sessions_for_account, list_all_sessions};
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiJson;
use crate::state::AppState;

use super::OptionalApiJson;

/// List every account with grants, active sessions and API-key counts using a
/// fixed number of batched queries (never N+1).
async fn list_admin_users(db: &Db) -> AppResult<Vec<AdminUserDto>> {
    let accounts: Vec<(i64, String, String, i64, i64)> =
        sqlx::query_as("SELECT id, username, role, disabled, created_at FROM accounts ORDER BY id")
            .fetch_all(db.library())
            .await?;
    let grants: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT account_id, library_id FROM account_library_access ORDER BY account_id, library_id",
    )
    .fetch_all(db.library())
    .await?;
    let sessions: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT account_id, count(*) FROM sessions WHERE expires_at > ?1 GROUP BY account_id",
    )
    .bind(now_ms())
    .fetch_all(db.library())
    .await?;
    let keys: Vec<(i64, i64)> =
        sqlx::query_as("SELECT account_id, count(*) FROM api_keys GROUP BY account_id")
            .fetch_all(db.library())
            .await?;

    let mut grant_map: HashMap<i64, Vec<i64>> = HashMap::new();
    for (account_id, library_id) in grants {
        grant_map.entry(account_id).or_default().push(library_id);
    }
    let session_map: HashMap<i64, i64> = sessions.into_iter().collect();
    let key_map: HashMap<i64, i64> = keys.into_iter().collect();

    let mut out = Vec::with_capacity(accounts.len());
    for (id, username, role_raw, disabled, created_at) in accounts {
        let role = AccountRole::parse(&role_raw)
            .ok_or_else(|| AppError::internal("corrupt account role"))?;
        out.push(AdminUserDto {
            id,
            username,
            role,
            disabled: disabled != 0,
            created_at,
            library_ids: grant_map.get(&id).cloned().unwrap_or_default(),
            active_sessions: session_map.get(&id).copied().unwrap_or(0),
            api_keys: key_map.get(&id).copied().unwrap_or(0),
        });
    }
    Ok(out)
}

async fn admin_user_by_id(db: &Db, id: i64) -> AppResult<AdminUserDto> {
    list_admin_users(db)
        .await?
        .into_iter()
        .find(|user| user.id == id)
        .ok_or_else(|| AppError::not_found("user not found"))
}

/// Deduplicate + sort and validate that every referenced library exists.
async fn validate_library_ids(db: &Db, ids: Vec<i64>) -> AppResult<Vec<i64>> {
    let mut sorted = ids;
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.is_empty() {
        return Ok(sorted);
    }
    let existing: Vec<i64> = sqlx::query_scalar("SELECT id FROM libraries")
        .fetch_all(db.library())
        .await?;
    let missing: Vec<i64> = sorted
        .iter()
        .copied()
        .filter(|id| !existing.contains(id))
        .collect();
    if !missing.is_empty() {
        return Err(AppError::validation("one or more library_ids do not exist")
            .with_details(json!({ "field": "library_ids", "missing_library_ids": missing })));
    }
    Ok(sorted)
}

/// Hash a password on the blocking pool (Argon2id is CPU-bound).
async fn hash_password_blocking(password: String) -> AppResult<String> {
    let secret = SecretString::new(password);
    match tokio::task::spawn_blocking(move || hash_password(secret.expose())).await {
        Ok(result) => result,
        Err(_) => Err(AppError::internal("password hashing task failed")),
    }
}

/// Replace all library grants of one account transactionally.
async fn replace_library_grants(db: &Db, account_id: i64, library_ids: &[i64]) -> AppResult<()> {
    let mut tx = db.library().begin().await?;
    sqlx::query("DELETE FROM account_library_access WHERE account_id = ?1")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    for library_id in library_ids {
        sqlx::query(
            "INSERT OR IGNORE INTO account_library_access (account_id, library_id) VALUES (?1, ?2)",
        )
        .bind(account_id)
        .bind(*library_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// GET /api/v1/admin/users
pub async fn list_users(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
) -> AppResult<Json<Vec<AdminUserDto>>> {
    Ok(Json(list_admin_users(&state.db).await?))
}

/// POST /api/v1/admin/users
pub async fn create_user(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CreateUserRequest>,
) -> AppResult<Json<AdminUserDto>> {
    auth.require_csrf(&headers)?;
    let username = validate_username(&req.username)?;
    validate_password(&req.password)?;
    let role = req.role.unwrap_or(AccountRole::Member);
    let library_ids = validate_library_ids(&state.db, req.library_ids).await?;
    let password_hash = hash_password_blocking(req.password).await?;
    let account = insert_account(&state.db, &username, &password_hash, role).await?;
    if !library_ids.is_empty() {
        replace_library_grants(&state.db, account.id, &library_ids).await?;
        state.db.bump_write_epoch();
    }
    let grants_note = if library_ids.is_empty() {
        String::new()
    } else {
        format!(" with {} library grant(s)", library_ids.len())
    };
    log_admin(
        &state.db,
        "admin.user_created",
        &format!(
            "user '{}' created ({}){grants_note}",
            account.username,
            role.as_str()
        ),
        &auth.account,
        None,
    )
    .await?;
    Ok(Json(admin_user_by_id(&state.db, account.id).await?))
}

/// PATCH /api/v1/admin/users/{id}
pub async fn update_user(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    PathParam(id): PathParam<i64>,
    OptionalApiJson(req): OptionalApiJson<UpdateUserRequest>,
) -> AppResult<Json<AdminUserDto>> {
    auth.require_csrf(&headers)?;
    let target = account_by_id(&state.db, id)
        .await?
        .ok_or_else(|| AppError::not_found("user not found"))?;
    let UpdateUserRequest {
        role,
        disabled,
        password,
        library_ids,
        revoke_credentials,
    } = req;

    // Self-protection: no self-delete (handled in DELETE), no self-disable,
    // no self-demotion and no self password reset through the admin API.
    if target.dto.id == auth.account.id {
        if disabled == Some(true) {
            return Err(AppError::forbidden("you cannot disable your own account")
                .with_details(json!({ "reason": "self_disable_forbidden" })));
        }
        if role == Some(AccountRole::Member) {
            return Err(AppError::forbidden("you cannot demote your own account")
                .with_details(json!({ "reason": "self_demote_forbidden" })));
        }
        if password.is_some() {
            return Err(AppError::forbidden(
                "change your own password via the account password endpoint",
            )
            .with_details(json!({ "reason": "self_password_forbidden" })));
        }
    }

    let new_role = role.unwrap_or(target.dto.role);
    let new_disabled = disabled.unwrap_or(target.dto.disabled);
    let currently_active_admin = target.dto.role == AccountRole::Admin && !target.dto.disabled;
    let stays_active_admin = new_role == AccountRole::Admin && !new_disabled;
    if currently_active_admin && !stays_active_admin {
        let active = active_admin_count(state.db.library()).await?;
        if active <= 1 {
            return Err(
                AppError::conflict("cannot disable or demote the last active admin")
                    .with_details(json!({ "reason": "last_active_admin" })),
            );
        }
    }

    // Validate + hash everything before the first write so a rejected request
    // leaves the account untouched.
    let validated_library_ids = match library_ids {
        Some(ids) => Some(validate_library_ids(&state.db, ids).await?),
        None => None,
    };
    let password_hash = match password {
        Some(new_password) => {
            validate_password(&new_password)?;
            Some(hash_password_blocking(new_password).await?)
        }
        None => None,
    };

    let role_changed = new_role != target.dto.role;
    let disabled_changed = new_disabled != target.dto.disabled;
    let mut account_change: Option<String> = None;
    if role_changed || disabled_changed {
        let result = sqlx::query("UPDATE accounts SET role = ?1, disabled = ?2 WHERE id = ?3")
            .bind(new_role.as_str())
            .bind(i64::from(new_disabled))
            .bind(id)
            .execute(state.db.library())
            .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::not_found("user not found"));
        }
        state.db.bump_acl_epoch();
        state.db.bump_write_epoch();
        let mut parts: Vec<String> = Vec::new();
        if role_changed {
            parts.push(format!("role -> {}", new_role.as_str()));
        }
        if disabled_changed {
            parts.push(if new_disabled {
                "disabled".to_owned()
            } else {
                "enabled".to_owned()
            });
        }
        account_change = Some(parts.join(", "));
    }
    if let Some(hash) = &password_hash {
        update_password(&state.db, id, hash).await?;
    }
    if let Some(ids) = &validated_library_ids {
        replace_library_grants(&state.db, id, ids).await?;
        state.db.bump_acl_epoch();
        state.db.bump_write_epoch();
    }
    let mut revoked: Option<(u64, u64)> = None;
    if revoke_credentials == Some(true) {
        let sessions = delete_sessions_for_account(&state.db, id, None).await?;
        let keys = revoke_all_api_keys(&state.db, id).await?;
        revoked = Some((sessions, keys));
    }

    let username = &target.dto.username;
    if let Some(change) = &account_change {
        log_admin(
            &state.db,
            "admin.user_updated",
            &format!("user '{username}' updated: {change}"),
            &auth.account,
            None,
        )
        .await?;
    }
    if password_hash.is_some() {
        log_admin(
            &state.db,
            "admin.user_password_reset",
            &format!("password reset for user '{username}'"),
            &auth.account,
            None,
        )
        .await?;
    }
    if let Some(ids) = &validated_library_ids {
        let list = if ids.is_empty() {
            "none".to_owned()
        } else {
            ids.iter()
                .map(|library_id| library_id.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        log_admin(
            &state.db,
            "admin.user_access_updated",
            &format!("library access for user '{username}' set to [{list}]"),
            &auth.account,
            None,
        )
        .await?;
    }
    if let Some((sessions, keys)) = revoked {
        log_admin(
            &state.db,
            "admin.credentials_revoked",
            &format!("revoked {sessions} session(s) and {keys} API key(s) for user '{username}'"),
            &auth.account,
            None,
        )
        .await?;
    }
    Ok(Json(admin_user_by_id(&state.db, id).await?))
}

/// DELETE /api/v1/admin/users/{id}
pub async fn delete_user(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    PathParam(id): PathParam<i64>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    let target = account_by_id(&state.db, id)
        .await?
        .ok_or_else(|| AppError::not_found("user not found"))?;
    if target.dto.id == auth.account.id {
        return Err(AppError::forbidden("you cannot delete your own account")
            .with_details(json!({ "reason": "self_delete_forbidden" })));
    }
    if target.dto.role == AccountRole::Admin && !target.dto.disabled {
        let active = active_admin_count(state.db.library()).await?;
        if active <= 1 {
            return Err(AppError::conflict("cannot delete the last active admin")
                .with_details(json!({ "reason": "last_active_admin" })));
        }
    }
    let result = sqlx::query("DELETE FROM accounts WHERE id = ?1")
        .bind(id)
        .execute(state.db.library())
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("user not found"));
    }
    // Sessions, API keys, ACL grants, collections and progress rows cascade.
    state.db.bump_acl_epoch();
    state.db.bump_write_epoch();
    log_admin(
        &state.db,
        "admin.user_deleted",
        &format!("user '{}' deleted", target.dto.username),
        &auth.account,
        None,
    )
    .await?;
    Ok(Json(OkResponse::ok()))
}

/// GET /api/v1/admin/access-matrix — libraries + non-admin members with grants.
pub async fn access_matrix(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
) -> AppResult<Json<AccessMatrixDto>> {
    let rows = list_library_rows(&state.db, None).await?;
    let libraries = library_dtos(&state.db, rows).await?;
    let members: Vec<AdminUserDto> = list_admin_users(&state.db)
        .await?
        .into_iter()
        .filter(|user| user.role == AccountRole::Member)
        .collect();
    Ok(Json(AccessMatrixDto { libraries, members }))
}

/// GET /api/v1/admin/sessions — every active session across all accounts.
pub async fn list_sessions_handler(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
) -> AppResult<Json<AdminSessionsResponse>> {
    let sessions: Vec<SessionDto> = list_all_sessions(&state.db).await?;
    Ok(Json(AdminSessionsResponse { sessions }))
}

/// DELETE /api/v1/admin/sessions/{id} — revoke any session.
pub async fn delete_session_handler(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    PathParam(id): PathParam<i64>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    let existing: Option<(i64, String)> = sqlx::query_as(
        "SELECT s.account_id, a.username FROM sessions s JOIN accounts a ON a.id = s.account_id WHERE s.id = ?1",
    )
    .bind(id)
    .fetch_optional(state.db.library())
    .await?;
    let Some((_account_id, username)) = existing else {
        return Err(AppError::not_found("session not found"));
    };
    delete_session(&state.db, id).await?;
    log_admin(
        &state.db,
        "admin.session_revoked",
        &format!("session #{id} for user '{username}' revoked"),
        &auth.account,
        None,
    )
    .await?;
    Ok(Json(OkResponse::ok()))
}

/// GET /api/v1/admin/api-keys — every API key (metadata only, never tokens).
pub async fn list_api_keys_handler(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
) -> AppResult<Json<Vec<AdminApiKeyDto>>> {
    Ok(Json(list_all_api_keys(&state.db).await?))
}

/// DELETE /api/v1/admin/api-keys/external — incident kill-switch revoking
/// every external-bridge API key across all accounts.
pub async fn delete_external_api_keys_handler(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
) -> AppResult<Json<vundabar_types::SignOutAllResponse>> {
    auth.require_csrf(&headers)?;
    let revoked = revoke_external_api_keys(&state.db).await?;
    log_admin(
        &state.db,
        "admin.external_api_keys_revoked",
        &format!("revoked {revoked} external API key(s)"),
        &auth.account,
        None,
    )
    .await?;
    Ok(Json(vundabar_types::SignOutAllResponse { revoked }))
}

/// DELETE /api/v1/admin/api-keys/{id} — revoke any API key.
pub async fn delete_api_key_handler(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    PathParam(id): PathParam<i64>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    let existing: Option<(String, String)> = sqlx::query_as(
        "SELECT a.username, k.name FROM api_keys k JOIN accounts a ON a.id = k.account_id WHERE k.id = ?1",
    )
    .bind(id)
    .fetch_optional(state.db.library())
    .await?;
    let Some((username, name)) = existing else {
        return Err(AppError::not_found("API key not found"));
    };
    if !delete_any_api_key(&state.db, id).await? {
        return Err(AppError::not_found("API key not found"));
    }
    log_admin(
        &state.db,
        "admin.api_key_revoked",
        &format!("API key '{name}' of user '{username}' revoked"),
        &auth.account,
        None,
    )
    .await?;
    Ok(Json(OkResponse::ok()))
}

/// Admin user / ACL / session / API-key routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/admin/users", get(list_users).post(create_user))
        .route(
            "/api/v1/admin/users/{id}",
            patch(update_user).delete(delete_user),
        )
        .route("/api/v1/admin/access-matrix", get(access_matrix))
        .route("/api/v1/admin/sessions", get(list_sessions_handler))
        .route(
            "/api/v1/admin/sessions/{id}",
            axum::routing::delete(delete_session_handler),
        )
        .route("/api/v1/admin/api-keys", get(list_api_keys_handler))
        .route(
            "/api/v1/admin/api-keys/external",
            axum::routing::delete(delete_external_api_keys_handler),
        )
        .route(
            "/api/v1/admin/api-keys/{id}",
            axum::routing::delete(delete_api_key_handler),
        )
}
