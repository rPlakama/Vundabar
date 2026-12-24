//! `GET/PUT /api/v1/admin/settings` — server branding, search budget, hardware
//! transcode, metadata providers, translation/AO3 defaults and backup retention.
//!
//! Validation lives in [`crate::settings::save_settings`]; this module only
//! exposes it over HTTP, requires CSRF for cookie sessions and records an
//! activity entry naming the sections that changed (never any secret value).

use std::sync::Arc;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json, Router};
use vundabar_types::{ServerSettingsDto, ServerSettingsUpdate};

use crate::activity::log_admin;
use crate::auth::extractors::AdminUser;
use crate::error::AppResult;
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

/// Admin settings routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/v1/admin/settings",
        get(get_settings).put(put_settings),
    )
}
