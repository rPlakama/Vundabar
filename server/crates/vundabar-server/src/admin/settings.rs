//! `GET/PUT /api/v1/admin/settings` — server branding, search budget, hardware
//! transcode, metadata providers, translation/AO3 defaults and backup retention.
//!
//! Validation lives in [`crate::settings::save_settings`]; this module only
//! exposes it over HTTP, requires CSRF for cookie sessions and records an
//! activity entry naming the sections that changed (never any secret value).

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, patch};
use axum::{Json, Router};
use serde_json::Value;
use vundabar_types::{LibraryDto, ServerSettingsDto, ServerSettingsUpdate};

use crate::activity::log_admin;
use crate::auth::acl::{get_library, library_dtos};
use crate::auth::extractors::AdminUser;
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiJson;
use crate::state::AppState;

/// GET /api/v1/admin/settings
pub async fn get_settings(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
) -> AppResult<Json<ServerSettingsDto>> {
    let settings = crate::settings::load_settings(&state.db, &state.config).await?;
    Ok(Json(settings))
}

/// Names of the sections present in a patch (never their values).
fn changed_sections(update: &ServerSettingsUpdate) -> Vec<&'static str> {
    let mut names = Vec::new();
    if update.branding.is_some() {
        names.push("branding");
    }
    if update.search_index_budget_mib.is_some() {
        names.push("search_index_budget_mib");
    }
    if update.hw_transcode.is_some() {
        names.push("hw_transcode");
    }
    if update.metadata_providers.is_some() {
        names.push("metadata_providers");
    }
    if update.translation.is_some() {
        names.push("translation");
    }
    if update.ao3.is_some() {
        names.push("ao3");
    }
    if update.backup_retention.is_some() {
        names.push("backup_retention");
    }
    names
}

/// PUT /api/v1/admin/settings
pub async fn put_settings(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    ApiJson(update): ApiJson<ServerSettingsUpdate>,
) -> AppResult<Json<ServerSettingsDto>> {
    auth.require_csrf(&headers)?;
    let sections = changed_sections(&update);
    let updated = crate::settings::save_settings(&state.db, &state.config, update).await?;
    let message = if sections.is_empty() {
        "server settings saved (no changes)".to_owned()
    } else {
        format!("server settings updated: {}", sections.join(", "))
    };
    log_admin(
        &state.db,
        "admin.settings_updated",
        &message,
        &auth.account,
        None,
    )
    .await?;
    Ok(Json(updated))
}

/// PATCH /api/v1/admin/libraries/{id}/options — merge runtime library options
/// (`auto_match_metadata`, `trickplay_enabled`); works on both admin-managed
/// and declarative (`env.yaml`) libraries.
pub async fn patch_library_options(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    Path(id): Path<i64>,
    ApiJson(patch): ApiJson<serde_json::Map<String, Value>>,
) -> AppResult<Json<LibraryDto>> {
    auth.require_csrf(&headers)?;
    let existing = get_library(&state.db, id).await?;
    let mut map = existing.options.as_object().cloned().unwrap_or_default();
    for (k, v) in patch {
        if matches!(
            k.as_str(),
            "auto_match_metadata" | "trickplay_enabled" | "auto_scan"
        ) {
            map.insert(k, v);
        }
    }
    let options_json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_owned());
    sqlx::query("UPDATE libraries SET options_json = ?1 WHERE id = ?2")
        .bind(&options_json)
        .bind(id)
        .execute(state.db.library())
        .await?;
    state.db.bump_meta_counter("library_rev").await?;
    let rows = vec![get_library(&state.db, id).await?];
    let dto = library_dtos(&state.db, rows)
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::internal("library disappeared after options update"))?;
    Ok(Json(dto))
}

/// Admin settings + runtime library options routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/admin/settings",
            get(get_settings).put(put_settings),
        )
        .route(
            "/api/v1/admin/libraries/{id}/options",
            patch(patch_library_options),
        )
}
