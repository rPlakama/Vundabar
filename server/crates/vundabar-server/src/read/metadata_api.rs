//! Read external-metadata routes: manual Identify search/apply, the admin
//! metadata review queue (approve/reject + review aliases/locks) and the
//! opt-in auto-match trigger.
//!
//! Ownership note: the `/api/v1/admin/metadata/*` routes live in the Read
//! metadata modules (not in the admin CRUD module) by contract. Provider
//! configuration comes from `server_settings.metadata_providers`
//! (`settings::load_settings`); each provider is built with the strict safe
//! HTTP client except when `security.allow_private_provider_endpoints` is
//! enabled, in which case only that provider's configured `host:port` is
//! allowlisted (mock servers in tests/audit). Candidate cover URLs are never
//! fetched during search; approval fetches them through the strict client.
//!
//! Query planning (`plan_query`):
//! * explicit `q` → magic input (provider URL / `provider:id` / ISBN / bracket
//!   tag) parsed; providers receive the title without `- author`/`by author`/
//!   `(year)` hints (hints feed the matcher only);
//! * omitted `q` → series-aware default: the work's series title when it has
//!   one, else the cleaned work title; authors/year enrich scoring only.
//!   This mirrors Luthesca auto-match targeting the series rather than noisy
//!   per-volume fallback titles (`Vol. 81 [Caps. …]`, `1.epub`).
//!
//! `supported_kinds` filters providers for the work's kind unless the user
//! named a provider explicitly. The response reports `failed_providers` and
//! per-provider `provider_status` (safe error categories only).

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use vundabar_types::{
    ApiKeyScope, ApplyIdentifyRequest, ApplyIdentifyResponse, IdentifyProviderStatus,
    IdentifySearchResponse, MetadataProviderId, MetadataQueueResponse, OkResponse, ReadWorkKind,
    ServerSettingsDto,
};

use crate::activity::log_activity;
use crate::auth::extractors::{AdminUser, AuthUser};
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::read::access::{ReadWorkRow, require_series_access, require_work_access};
use crate::read::catalog_queries::build_card;
use crate::read::formats::fallback::clean_title_from_stem;
use crate::read::identify_store::{
    apply_review_item, apply_series_candidate, enqueue_candidate, list_queue, reject_review_item,
};
use crate::settings::load_settings;
use crate::state::AppState;
use vundabar_metadata::matcher::{self, parse_magic_input};
use vundabar_metadata::read_providers::{
    ProviderConfig, ProviderSearchRequest, search_enabled_providers,
};

/// Environment variable holding the optional Hardcover personal API token
/// (`VUNDABAR_HARDCOVER_API_KEY`). Never persisted in the DB, never logged or
/// returned in responses.
pub const HARDCOVER_API_KEY_ENV: &str = "VUNDABAR_HARDCOVER_API_KEY";

/// Routes for Identify + the admin metadata review queue/locks/auto-match.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/read/works/{id}/identify", get(identify_search))
        .route(
            "/api/v1/read/works/{id}/identify/apply",
            post(identify_apply),
        )
        .route(
            "/api/v1/read/series/{id}/identify",
            get(identify_series_search),
        )
        .route(
            "/api/v1/read/series/{id}/identify/apply",
            post(identify_series_apply),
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
        .merge(super::metadata_review::router())
}

#[derive(Debug, Default, Deserialize)]
struct IdentifyQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct QueueQuery {
    #[serde(default)]
    pub(crate) status: Option<String>,
    #[serde(default)]
    pub(crate) limit: Option<u32>,
}

/// Parsed Identify query plan.
#[derive(Debug, Clone)]
pub(crate) struct IdentifyPlan {
    /// Human-readable query echoed in the response.
    pub display_query: String,
    /// Title-only text sent to providers (empty for pure by-id/ISBN lookups).
    pub provider_query: String,
    /// Query used by the matcher (keeps author/year hints).
    pub scoring_query: String,
    pub magic: matcher::MagicInput,
}

/// Series title of a work (when it belongs to a series).
pub(crate) async fn series_title_for_work(
    state: &Arc<AppState>,
    work: &ReadWorkRow,
) -> AppResult<Option<String>> {
    let Some(series_id) = work.series_id else {
        return Ok(None);
    };
    let title: Option<String> = sqlx::query_scalar("SELECT title FROM read_series WHERE id = ?1")
        .bind(series_id)
        .fetch_optional(state.db.library())
        .await?;
    Ok(title
        .map(|title| title.trim().to_owned())
        .filter(|title| !title.is_empty()))
}

/// Build the Identify plan for a work, given an explicit `q` (if any).
pub(crate) fn plan_query(
    raw_q: Option<&str>,
    work: &ReadWorkRow,
    series_title: Option<&str>,
) -> IdentifyPlan {
    if let Some(explicit) = raw_q.map(str::trim).filter(|value| !value.is_empty()) {
        let magic = parse_magic_input(explicit);
        let scoring_query = if !magic.query.trim().is_empty() {
            magic.query.trim().to_owned()
        } else if magic.provider_id.is_some() || magic.isbn.is_some() {
            String::new()
        } else {
            explicit.to_owned()
        };
        let provider_query = matcher::provider_query(&magic.query);
        return IdentifyPlan {
            display_query: explicit.to_owned(),
            provider_query,
            scoring_query,
            magic,
        };
    }
    // Omitted q: series-aware default (series title, else cleaned title).
    let base = series_title
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| clean_title_from_stem(&work.title));
    let base = if base.trim().is_empty() {
        work.title.trim().to_owned()
    } else {
        base
    };
    let mut scoring_query = base.clone();
    if let Some(author) = work
        .author
        .as_deref()
        .and_then(|raw| raw.split(',').next())
        .map(str::trim)
        .filter(|author| {
            !author.is_empty() && !crate::read::formats::work_meta::is_placeholder_author(author)
        })
    {
        scoring_query.push_str(" by ");
        scoring_query.push_str(author);
    }
    if let Some(year) = work.year
        && (1000..=2999).contains(&year)
    {
        scoring_query.push_str(&format!(" ({year})"));
    }
    let provider_query = matcher::provider_query(&scoring_query);
    IdentifyPlan {
        display_query: base,
        provider_query,
        scoring_query,
        magic: matcher::MagicInput::default(),
    }
}

/// Select providers for a work kind (+ optional explicit magic provider) and
/// attach the optional Hardcover token from the environment.
pub(crate) fn provider_configs_for(
    settings: &ServerSettingsDto,
    kind: ReadWorkKind,
    hint: Option<MetadataProviderId>,
) -> Vec<ProviderConfig> {
    let hardcover_key = std::env::var(HARDCOVER_API_KEY_ENV)
        .ok()
        .map(|token| token.trim().to_owned())
        .filter(|token| !token.is_empty());
    let kind_str = kind.as_str();
    settings
        .metadata_providers
        .iter()
        .filter(|provider| provider.enabled)
        .filter(|provider| match hint {
            Some(hint) => provider.id == hint,
            None => provider
                .supported_kinds
                .iter()
                .any(|supported| supported.eq_ignore_ascii_case(kind_str)),
        })
        .map(|provider| {
            let config =
                ProviderConfig::new(provider.id, provider.enabled, provider.base_url.clone());
            if provider.id == MetadataProviderId::Hardcover {
                config.with_api_key(hardcover_key.clone())
            } else {
                config
            }
        })
        .collect()
}

/// Outcome of running an Identify search (shared by the HTTP handler and the
/// auto-match worker).
pub(crate) struct IdentifyRun {
    pub candidates: Vec<vundabar_types::IdentifyCandidate>,
    pub failed_providers: Vec<MetadataProviderId>,
    pub provider_status: Vec<IdentifyProviderStatus>,
    pub providers_enabled: bool,
}

/// Run the enabled providers for a plan and rank candidates.
pub(crate) async fn run_identify(
    state: &Arc<AppState>,
    settings: &ServerSettingsDto,
    work: &ReadWorkRow,
    plan: &IdentifyPlan,
    limit: u32,
) -> AppResult<IdentifyRun> {
    let kind = work.work_kind();
    let configs = provider_configs_for(settings, kind, plan.magic.provider);
    let providers_enabled = configs.iter().any(|config| config.enabled);
    if !providers_enabled {
        return Ok(IdentifyRun {
            candidates: Vec::new(),
            failed_providers: Vec::new(),
            provider_status: Vec::new(),
            providers_enabled: false,
        });
    }
    let request = ProviderSearchRequest {
        query: plan.provider_query.clone(),
        score_query: plan.scoring_query.clone(),
        kind: Some(kind),
        limit: limit as usize,
        provider_id: plan.magic.provider_id.clone(),
        isbn: plan.magic.isbn.clone(),
    };
    let outcome = search_enabled_providers(
        &state.config.user_agent,
        &configs,
        &request,
        state.config.allow_private_provider_endpoints,
    )
    .await;
    let mut candidates = outcome.candidates;
    candidates.truncate(limit as usize);
    let provider_status = outcome
        .runs
        .into_iter()
        .map(|run| IdentifyProviderStatus {
            provider: run.provider,
            candidates: u32::try_from(run.candidates).unwrap_or(u32::MAX),
            ok: run.ok,
            error: run.error,
        })
        .collect();
    Ok(IdentifyRun {
        candidates,
        failed_providers: outcome.failed,
        provider_status,
        providers_enabled,
    })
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
    if let Some(authors) = &req.authors {
        if authors.len() > 20 {
            return Err(AppError::validation("at most 20 authors may be applied"));
        }
        for author in authors {
            let trimmed = author.trim();
            if trimmed.is_empty() || trimmed.chars().count() > 200 {
                return Err(AppError::validation("each author must be 1–200 characters"));
            }
        }
    }
    Ok(())
}

/// `GET /api/v1/read/works/:id/identify?q=...` — search enabled providers and
/// rank candidates by match score. `q` defaults to the series-aware query;
/// provider URLs / `provider:id` prefixes / ISBNs / bracket tags are parsed.
async fn identify_search(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(work_id): Path<i64>,
    ApiQuery(query): ApiQuery<IdentifyQuery>,
) -> AppResult<Json<IdentifySearchResponse>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let (work, _library) = require_work_access(&state.db, &auth, work_id).await?;
    let series_title = series_title_for_work(&state, &work).await?;
    let plan = plan_query(query.q.as_deref(), &work, series_title.as_deref());
    let settings = load_settings(&state.db, &state.config).await?;
    let limit = query.limit.unwrap_or(10).clamp(1, 25);
    let run = run_identify(&state, &settings, &work, &plan, limit).await?;
    Ok(Json(IdentifySearchResponse {
        work_id: work.id,
        query: plan.display_query,
        candidates: run.candidates,
        providers_enabled: run.providers_enabled,
        failed_providers: run.failed_providers,
        provider_status: run.provider_status,
    }))
}

/// `POST /api/v1/read/works/:id/identify/apply` — enqueue a candidate for admin
/// review, or apply immediately when `apply_immediately: true` and the caller
/// is an admin.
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
    if request.apply_immediately && auth.is_admin() {
        let applied = apply_review_item(&state, auth.account.id, item_id).await?;
        return Ok(Json(applied));
    }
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

fn series_work_kind(library_kind: &str, sample_kind: Option<&str>) -> ReadWorkKind {
    if let Some(raw) = sample_kind
        && let Some(parsed) = ReadWorkKind::parse(raw)
    {
        return parsed;
    }
    match library_kind.trim().to_ascii_lowercase().as_str() {
        "manga" => ReadWorkKind::Manga,
        "comics" | "comic" => ReadWorkKind::Comic,
        "books" | "book" => ReadWorkKind::Book,
        _ => ReadWorkKind::Novel,
    }
}

/// `GET /api/v1/read/series/:id/identify?q=...` — search enabled providers
/// using the series title (or explicit `q`), never a chapter/volume title.
async fn identify_series_search(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(series_id): Path<i64>,
    ApiQuery(query): ApiQuery<IdentifyQuery>,
) -> AppResult<Json<IdentifySearchResponse>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let (series, library) = require_series_access(&state.db, &auth, series_id).await?;
    let sample_kind: Option<String> = sqlx::query_scalar(
        "SELECT kind FROM read_works WHERE series_id = ?1 ORDER BY sort_title ASC, id ASC LIMIT 1",
    )
    .bind(series.id)
    .fetch_optional(state.db.library())
    .await?;
    let kind = series_work_kind(library.kind.as_str(), sample_kind.as_deref());
    let explicit = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let raw_query = explicit.unwrap_or(series.title.trim());
    let magic = parse_magic_input(raw_query);
    let scoring_query = if !magic.query.trim().is_empty() {
        magic.query.trim().to_owned()
    } else if magic.provider_id.is_some() || magic.isbn.is_some() {
        String::new()
    } else {
        raw_query.to_owned()
    };
    let provider_query = matcher::provider_query(&magic.query);
    let settings = load_settings(&state.db, &state.config).await?;
    let limit = query.limit.unwrap_or(10).clamp(1, 25);
    let configs = provider_configs_for(&settings, kind, magic.provider);
    let providers_enabled = configs.iter().any(|config| config.enabled);
    if !providers_enabled {
        return Ok(Json(IdentifySearchResponse {
            work_id: series.id,
            query: raw_query.to_owned(),
            candidates: Vec::new(),
            providers_enabled: false,
            failed_providers: Vec::new(),
            provider_status: Vec::new(),
        }));
    }
    let request = ProviderSearchRequest {
        query: provider_query,
        score_query: scoring_query,
        kind: Some(kind),
        limit: limit as usize,
        provider_id: magic.provider_id,
        isbn: magic.isbn,
    };
    let outcome = search_enabled_providers(
        &state.config.user_agent,
        &configs,
        &request,
        state.config.allow_private_provider_endpoints,
    )
    .await;
    let mut candidates = outcome.candidates;
    candidates.truncate(limit as usize);
    let provider_status = outcome
        .runs
        .into_iter()
        .map(|run| IdentifyProviderStatus {
            provider: run.provider,
            candidates: u32::try_from(run.candidates).unwrap_or(u32::MAX),
            ok: run.ok,
            error: run.error,
        })
        .collect();
    Ok(Json(IdentifySearchResponse {
        work_id: series.id,
        query: raw_query.to_owned(),
        candidates,
        providers_enabled: true,
        failed_providers: outcome.failed,
        provider_status,
    }))
}

/// `POST /api/v1/read/series/:id/identify/apply` — apply external metadata
/// directly to a Read series (admin) or enqueue on its first work (member).
async fn identify_series_apply(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(series_id): Path<i64>,
    ApiJson(body): ApiJson<ApplyIdentifyRequest>,
) -> AppResult<Json<serde_json::Value>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let (series, _library) = require_series_access(&state.db, &auth, series_id).await?;
    let mut request = body;
    request.provider_id = request.provider_id.trim().to_owned();
    validate_apply(&request)?;
    if auth.is_admin() && request.apply_immediately {
        apply_series_candidate(&state, auth.account.id, series.id, &request).await?;
        return Ok(Json(serde_json::json!({
            "series_id": series.id,
            "applied": true,
            "queued_for_review": false,
        })));
    }
    let first_work: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM read_works WHERE series_id = ?1 ORDER BY sort_title ASC, id ASC LIMIT 1",
    )
    .bind(series.id)
    .fetch_optional(state.db.library())
    .await?;
    if let Some(work_id) = first_work {
        let _ = enqueue_candidate(&state.db, work_id, &request).await?;
    }
    Ok(Json(serde_json::json!({
        "series_id": series.id,
        "applied": false,
        "queued_for_review": true,
    })))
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
/// the candidate to the work (metadata + authors/tags), attempt strict cover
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
