//! Read external-metadata routes: manual Identify search/apply and the admin
//! metadata review queue (approve/reject).
//!
//! Ownership note: the `/api/v1/admin/metadata/queue*` routes live here (not in
//! the admin module) by contract; the admin agent must not register them.
//! Provider configuration comes from `server_settings.metadata_providers`
//! (`settings::load_settings`); each provider is built with the strict safe
//! HTTP client except when `security.allow_private_provider_endpoints` is
//! enabled, in which case only that provider's configured `host:port` is
//! allowlisted (mock servers in tests/audit). Candidate cover URLs are never
//! fetched during search; approval fetches them through the strict client.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use vundabar_types::{
    ApiKeyScope, ApplyIdentifyRequest, ApplyIdentifyResponse, IdentifySearchResponse,
    MetadataQueueResponse, OkResponse,
};

use crate::activity::log_activity;
use crate::auth::extractors::{AdminUser, AuthUser};
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::read::access::require_work_access;
use crate::read::catalog_queries::build_card;
use crate::read::identify_store::{
    apply_review_item, enqueue_candidate, list_queue, reject_review_item,
};
use crate::settings::load_settings;
use crate::state::AppState;
use vundabar_metadata::matcher::parse_magic_input;
use vundabar_metadata::read_providers::{
    ProviderConfig, ProviderSearchRequest, search_enabled_providers,
};

/// Routes for Identify + the admin metadata review queue.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/read/works/{id}/identify", get(identify_search))
        .route(
            "/api/v1/read/works/{id}/identify/apply",
            post(identify_apply),
        )
        .route("/api/v1/admin/metadata/queue", get(admin_queue))
        .route(
            "/api/v1/admin/metadata/queue/{id}/approve",
            post(admin_approve),
        )
        .route(
            "/api/v1/admin/metadata/queue/{id}/reject",
            post(admin_reject),
        )
}

#[derive(Debug, Default, Deserialize)]
struct IdentifyQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
struct QueueQuery {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

fn validate_apply(req: &ApplyIdentifyRequest) -> AppResult<()> {
    let provider_id = req.provider_id.trim();
    if provider_id.is_empty() || provider_id.chars().count() > 128 {
        return Err(AppError::validation("provider_id must be 1–128 characters"));
    }
    if let Some(title) = &req.title {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Err(AppError::validation(
                "title must not be empty when provided",
            ));
        }
        if trimmed.chars().count() > 512 {
            return Err(AppError::validation("title must be at most 512 characters"));
        }
    }
    if let Some(overview) = &req.overview
        && overview.chars().count() > 8000
    {
        return Err(AppError::validation(
            "overview must be at most 8000 characters",
        ));
    }
    if let Some(year) = req.year
        && !(1000..=2999).contains(&year)
    {
        return Err(AppError::validation("year must be between 1000 and 2999"));
    }
    if let Some(url) = &req.cover_url {
        let trimmed = url.trim();
        if !trimmed.is_empty()
            && !trimmed.starts_with("http://")
            && !trimmed.starts_with("https://")
        {
            return Err(AppError::validation("cover_url must be an http(s) URL"));
        }
        if trimmed.chars().count() > 2048 {
            return Err(AppError::validation(
                "cover_url must be at most 2048 characters",
            ));
        }
    }
    if let Some(tags) = &req.tags {
        if tags.len() > 60 {
            return Err(AppError::validation("at most 60 tags may be applied"));
        }
        if tags.iter().any(|tag| tag.chars().count() > 100) {
            return Err(AppError::validation(
                "each tag must be at most 100 characters",
            ));
        }
    }
    Ok(())
}

/// `GET /api/v1/read/works/:id/identify?q=...` — search enabled providers and
/// rank candidates by match score. `q` defaults to the work title; provider
/// URLs / `provider:id` prefixes / ISBNs are parsed from the query.
async fn identify_search(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(work_id): Path<i64>,
    ApiQuery(query): ApiQuery<IdentifyQuery>,
) -> AppResult<Json<IdentifySearchResponse>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let (work, _library) = require_work_access(&state.db, &auth, work_id).await?;
    let raw_query = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| work.title.clone());
    let magic = parse_magic_input(&raw_query);
    let effective_query = if !magic.query.trim().is_empty() {
        magic.query.trim().to_owned()
    } else if let Some(isbn) = magic.isbn.clone() {
        isbn
    } else {
        raw_query.clone()
    };

    let settings = load_settings(&state.db, &state.config).await?;
    let mut configs: Vec<ProviderConfig> = settings
        .metadata_providers
        .iter()
        .map(|provider| {
            ProviderConfig::new(provider.id, provider.enabled, provider.base_url.clone())
        })
        .collect();
    if let Some(hint) = magic.provider {
        configs.retain(|config| config.id == hint);
    }
    let providers_enabled = configs.iter().any(|config| config.enabled);
    let limit = query.limit.unwrap_or(10).clamp(1, 25);

    let mut candidates = if providers_enabled {
        let request = ProviderSearchRequest {
            query: effective_query,
            kind: Some(work.work_kind()),
            limit: limit as usize,
        };
        let outcome = search_enabled_providers(
            &state.config.user_agent,
            &configs,
            &request,
            state.config.allow_private_provider_endpoints,
        )
        .await;
        outcome.candidates
    } else {
        Vec::new()
    };
    candidates.truncate(limit as usize);
    Ok(Json(IdentifySearchResponse {
        work_id: work.id,
        query: raw_query,
        candidates,
        providers_enabled,
    }))
}

/// `POST /api/v1/read/works/:id/identify/apply` — enqueue a candidate for admin
/// review; metadata is NOT applied until an admin approves it.
async fn identify_apply(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(work_id): Path<i64>,
    ApiJson(body): ApiJson<ApplyIdentifyRequest>,
) -> AppResult<Json<ApplyIdentifyResponse>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let (work, _library) = require_work_access(&state.db, &auth, work_id).await?;
    let mut request = body;
    request.provider_id = request.provider_id.trim().to_owned();
    validate_apply(&request)?;
    let item_id = enqueue_candidate(&state.db, work.id, &request).await?;
    if let Err(err) = log_activity(
        &state.db,
        "metadata.identify",
        "info",
        &format!(
            "queued {} candidate for work #{} (review item #{item_id})",
            request.provider.as_str(),
            work.id
        ),
        Some(auth.account.id),
        work.library_id,
    )
    .await
    {
        tracing::warn!(error = %err, "activity log write failed");
    }
    let card = build_card(&state.db, auth.account.id, &work).await?;
    Ok(Json(ApplyIdentifyResponse {
        work: card,
        applied: false,
        queued_for_review: true,
    }))
}

/// `GET /api/v1/admin/metadata/queue` (AdminUser) — pending items first.
async fn admin_queue(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    ApiQuery(query): ApiQuery<QueueQuery>,
) -> AppResult<Json<MetadataQueueResponse>> {
    auth.require_admin()?;
    let limit = query.limit.unwrap_or(100).clamp(1, 200);
    let response = list_queue(&state.db, query.status.as_deref(), limit).await?;
    Ok(Json(response))
}

/// `POST /api/v1/admin/metadata/queue/:id/approve` (AdminUser + CSRF) — apply
/// the candidate to the work (metadata + tags/authors), attempt strict cover
/// caching and mark the item approved.
async fn admin_approve(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    Path(item_id): Path<i64>,
) -> AppResult<Json<ApplyIdentifyResponse>> {
    auth.require_admin()?;
    auth.require_csrf(&headers)?;
    let response = apply_review_item(&state, auth.account.id, item_id).await?;
    Ok(Json(response))
}

/// `POST /api/v1/admin/metadata/queue/:id/reject` (AdminUser + CSRF).
async fn admin_reject(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    Path(item_id): Path<i64>,
) -> AppResult<Json<OkResponse>> {
    auth.require_admin()?;
    auth.require_csrf(&headers)?;
    reject_review_item(&state.db, auth.account.id, item_id).await?;
    Ok(Json(OkResponse::ok()))
}
