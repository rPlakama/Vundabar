//! Translation routes: per-account provider preferences (write-only API key),
//! background translation jobs over SSE, cancel/retry and the audit listing.
//!
//! Preferences: admin defaults come from `server_settings.translation`; the
//! account's `translation_prefs` row overrides them. The API key is encrypted
//! with AES-256-GCM (same data-dir key as AO3 sessions), stored as
//! ciphertext+nonce, and is **never** returned (`api_key_configured` only).
//!
//! Jobs: created `queued`, executed by a background worker in
//! [`super::translation_jobs`] that reads original chapter HTML from
//! `media.db:chapter_cache`, serves cache hits from
//! `library.db:translation_cache`, calls the configured provider on misses,
//! writes `translation_audit` rows and publishes `JobProgress` SSE events with
//! `job_id == dto.id` (`translation-<uuid>`). Jobs are account-scoped: another
//! account's job id is a `404`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sqlx::Row;
use vundabar_ao3::{SessionKey, TranslationSettings, decrypt_text, encrypt_text};
use vundabar_types::{
    ApiKeyScope, CreateTranslationJobRequest, TranslationAuditDto, TranslationJobDto,
    TranslationPrefsDto, TranslationPrefsUpdate, TranslationProvider, TranslationRouteDto,
    normalize_language_tag,
};

use crate::auth::extractors::AuthUser;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::jobs::JobRegistry;
use crate::read::access::require_work_access;
use crate::read::translation_jobs::{
    CreateJobParams, chapter_indices, create_job_with_route, list_audit, list_jobs,
    load_job_for_account, publish_job, reset_job_for_retry, spawn_translation_job,
    update_job_status,
};
use crate::read::translation_resolver::{
    ServerDefaults, display_source_language, load_account_default, load_route_dtos,
    load_server_and_account_routes, replace_routes_tx, resolve_translation_route, same_authority,
    validate_api_key, validate_endpoint, validate_model,
};
use crate::settings::load_settings;
use crate::state::AppState;

/// Routes for the translation module.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/read/translations/prefs",
            get(get_prefs).put(put_prefs),
        )
        .route(
            "/api/v1/read/translations/jobs",
            get(list_jobs_route).post(create_job_route),
        )
        .route("/api/v1/read/translations/jobs/{id}", get(get_job_route))
        .route(
            "/api/v1/read/translations/jobs/{id}/cancel",
            post(cancel_job_route),
        )
        .route(
            "/api/v1/read/translations/jobs/{id}/retry",
            post(retry_job_route),
        )
        .route("/api/v1/read/translations/audit", get(audit_route))
}

#[derive(Debug, Default, Deserialize)]
struct AuditQuery {
    #[serde(default)]
    limit: Option<u32>,
}

fn prefs_dto(prefs: &EffectivePrefs) -> TranslationPrefsDto {
    TranslationPrefsDto {
        provider: prefs.settings.provider,
        source_language: prefs.settings.source_language.clone(),
        target_language: prefs.settings.target_language.clone(),
        model: prefs.settings.model.clone(),
        endpoint: prefs.settings.endpoint.clone(),
        api_key_configured: prefs.api_key_configured,
        language_routes: prefs.language_routes.clone(),
    }
}

fn validate_source_language(raw: &str, field: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "*" || trimmed.eq_ignore_ascii_case("auto") {
        return Ok("auto".to_owned());
    }
    normalize_language_tag(trimmed, true)
        .map(|tag| if tag == "*" { "auto".to_owned() } else { tag })
        .ok_or_else(|| {
            AppError::validation(format!(
                "{field} must be a valid BCP-47 language tag or auto"
            ))
        })
}

fn validate_target_language(raw: &str, field: &str) -> AppResult<String> {
    normalize_language_tag(raw, false)
        .ok_or_else(|| AppError::validation(format!("{field} must be a valid BCP-47 language tag")))
}

/// Effective translation preferences for one account (defaults + row + key).
pub struct EffectivePrefs {
    pub settings: TranslationSettings,
    pub api_key_configured: bool,
    pub language_routes: Vec<TranslationRouteDto>,
}

/// Load the data-dir encryption key (blocking file I/O on the blocking pool).
pub async fn load_key(state: &AppState) -> AppResult<SessionKey> {
    let data_dir = state.config.data_dir.clone();
    let joined = tokio::task::spawn_blocking(move || SessionKey::load_or_create(&data_dir)).await;
    match joined {
        Ok(Ok(key)) => Ok(key),
        Ok(Err(err)) => {
            tracing::error!(error = %err, "translation key material unavailable");
            Err(AppError::internal("secret storage unavailable"))
        }
        Err(err) => {
            tracing::error!(error = %err, "translation key loader task failed");
            Err(AppError::internal("secret storage unavailable"))
        }
    }
}

/// Resolve effective translation preferences for an account: admin defaults
/// from `server_settings.translation`, overlaid with the account's
/// `translation_prefs` row, plus the decrypted write-only API key.
pub async fn load_effective_prefs(state: &AppState, account_id: i64) -> AppResult<EffectivePrefs> {
    let settings = load_settings(&state.db, &state.config).await?;
    let defaults = &settings.translation;
    let row = sqlx::query(
        "SELECT provider, source_language, target_language, model, endpoint, api_key_ciphertext, api_key_nonce FROM translation_prefs WHERE account_id = ?1",
    )
    .bind(account_id)
    .fetch_optional(state.db.library())
    .await?;

    let default_provider = TranslationProvider::parse(&defaults.default_provider)
        .unwrap_or(TranslationProvider::LibreTranslate);
    let default_source = if defaults.default_source_language.trim().is_empty() {
        "auto".to_owned()
    } else {
        defaults.default_source_language.trim().to_owned()
    };
    let default_target = if defaults.default_target_language.trim().is_empty() {
        "en".to_owned()
    } else {
        defaults.default_target_language.trim().to_owned()
    };

    let mut provider = default_provider;
    let mut source_language = default_source;
    let mut target_language = default_target;
    let mut model = defaults.default_model.trim().to_owned();
    let mut endpoint = defaults.default_endpoint.trim().to_owned();
    let mut api_key: Option<vundabar_ao3::SecretString> = None;

    if let Some(row) = row {
        let raw_provider: String = row.try_get("provider")?;
        if let Some(parsed) = TranslationProvider::parse(&raw_provider) {
            provider = parsed;
        }
        let raw_source: String = row.try_get("source_language")?;
        if !raw_source.trim().is_empty() {
            source_language = raw_source.trim().to_owned();
        }
        let raw_target: String = row.try_get("target_language")?;
        if !raw_target.trim().is_empty() {
            target_language = raw_target.trim().to_owned();
        }
        let raw_model: String = row.try_get("model")?;
        model = raw_model.trim().to_owned();
        let raw_endpoint: String = row.try_get("endpoint")?;
        if !raw_endpoint.trim().is_empty() {
            endpoint = raw_endpoint.trim().to_owned();
        }
        let ciphertext: Option<Vec<u8>> = row.try_get("api_key_ciphertext")?;
        let nonce: Option<Vec<u8>> = row.try_get("api_key_nonce")?;
        if let (Some(ciphertext), Some(nonce)) = (ciphertext, nonce)
            && !ciphertext.is_empty()
            && !nonce.is_empty()
        {
            match load_key(state).await {
                Ok(key) => match decrypt_text(&key, &ciphertext, &nonce) {
                    Ok(plain) => api_key = Some(plain),
                    Err(err) => {
                        tracing::warn!(account_id, error = %err, "stored translation API key could not be decrypted");
                    }
                },
                Err(err) => {
                    tracing::warn!(account_id, error = %err, "translation key unavailable for API-key decryption");
                }
            }
        }
    }

    let api_key_configured = api_key.is_some();
    let language_routes = load_route_dtos(&state.db, Some(account_id)).await?;
    Ok(EffectivePrefs {
        settings: TranslationSettings {
            provider,
            endpoint,
            model,
            source_language: display_source_language(&source_language),
            target_language,
            api_key,
            chunk_chars: vundabar_ao3::translate::DEFAULT_CHUNK_CHARS,
        },
        api_key_configured,
        language_routes,
    })
}

struct ExistingPrefsKeyState {
    provider: Option<TranslationProvider>,
    endpoint: String,
    ciphertext: Option<Vec<u8>>,
    nonce: Option<Vec<u8>>,
}

/// Read the raw encrypted API-key pair plus its owning provider/endpoint.
async fn existing_key_state(db: &Db, account_id: i64) -> AppResult<ExistingPrefsKeyState> {
    let row = sqlx::query(
        "SELECT provider, endpoint, api_key_ciphertext, api_key_nonce FROM translation_prefs WHERE account_id = ?1",
    )
    .bind(account_id)
    .fetch_optional(db.library())
    .await?;
    match row {
        Some(row) => {
            let raw_provider: String = row.try_get("provider")?;
            Ok(ExistingPrefsKeyState {
                provider: TranslationProvider::parse(&raw_provider),
                endpoint: row.try_get("endpoint")?,
                ciphertext: row.try_get("api_key_ciphertext")?,
                nonce: row.try_get("api_key_nonce")?,
            })
        }
        None => Ok(ExistingPrefsKeyState {
            provider: None,
            endpoint: String::new(),
            ciphertext: None,
            nonce: None,
        }),
    }
}

/// `GET /api/v1/read/translations/prefs`
async fn get_prefs(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<TranslationPrefsDto>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let prefs = load_effective_prefs(&state, auth.account.id).await?;
    Ok(Json(prefs_dto(&prefs)))
}

/// `PUT /api/v1/read/translations/prefs` — omitted fields keep their current
/// value; `api_key` is write-only (`clear_api_key: true` removes it).
async fn put_prefs(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    ApiJson(body): ApiJson<TranslationPrefsUpdate>,
) -> AppResult<Json<TranslationPrefsDto>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let current = load_effective_prefs(&state, auth.account.id).await?;
    let provider: TranslationProvider = body.provider.unwrap_or(current.settings.provider);
    let mut source_language = current.settings.source_language.clone();
    let mut target_language = current.settings.target_language.clone();
    let mut model = current.settings.model.clone();
    let mut endpoint = current.settings.endpoint.clone();

    if let Some(raw) = body.source_language.as_deref() {
        source_language = validate_source_language(raw, "source_language")?;
    }
    if let Some(raw) = body.target_language.as_deref() {
        target_language = validate_target_language(raw, "target_language")?;
    }
    if let Some(raw) = body.model.as_deref() {
        model = validate_model(raw, "model")?;
    }
    if let Some(raw) = body.endpoint.as_deref() {
        endpoint = validate_endpoint(raw, "endpoint", true)?;
    }

    let prev = existing_key_state(&state.db, auth.account.id).await?;
    let has_prev_key = prev.ciphertext.as_deref().is_some_and(|b| !b.is_empty())
        && prev.nonce.as_deref().is_some_and(|b| !b.is_empty());
    let new_api_key = if body.clear_api_key == Some(true) {
        None
    } else {
        match body
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            Some(raw) => Some(validate_api_key(raw, "api_key")?),
            None => None,
        }
    };
    let (ciphertext, nonce) = if body.clear_api_key == Some(true) {
        (None, None)
    } else if let Some(valid_key) = new_api_key {
        if endpoint.is_empty() {
            return Err(AppError::validation(
                "endpoint is required when setting an API key",
            ));
        }
        let key = load_key(&state).await?;
        let encrypted = encrypt_text(&key, &valid_key).map_err(|err| {
            tracing::error!(error = %err, "translation API key encryption failed");
            AppError::internal("secret storage unavailable")
        })?;
        (Some(encrypted.ciphertext), Some(encrypted.nonce))
    } else if has_prev_key && prev.provider == Some(provider) {
        if prev.endpoint.trim().is_empty() {
            return Err(AppError::validation(
                "endpoint is required to retain an existing API key; re-enter api_key with an endpoint or set clear_api_key: true",
            ));
        }
        if same_authority(&prev.endpoint, &endpoint) {
            (prev.ciphertext, prev.nonce)
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let now = now_ms();
    let mut tx = state.db.library().begin().await?;
    if let Some(routes) = body.language_routes.as_deref() {
        replace_routes_tx(
            &mut tx,
            &state.config.data_dir,
            Some(auth.account.id),
            routes,
        )
        .await?;
    }
    sqlx::query(
        "INSERT INTO translation_prefs (account_id, provider, source_language, target_language, model, endpoint, api_key_ciphertext, api_key_nonce, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(account_id) DO UPDATE SET
            provider = excluded.provider,
            source_language = excluded.source_language,
            target_language = excluded.target_language,
            model = excluded.model,
            endpoint = excluded.endpoint,
            api_key_ciphertext = excluded.api_key_ciphertext,
            api_key_nonce = excluded.api_key_nonce,
            updated_at = excluded.updated_at",
    )
    .bind(auth.account.id)
    .bind(provider.as_str())
    .bind(&source_language)
    .bind(&target_language)
    .bind(&model)
    .bind(&endpoint)
    .bind(&ciphertext)
    .bind(&nonce)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    state.db.bump_write_epoch();

    let refreshed = load_effective_prefs(&state, auth.account.id).await?;
    Ok(Json(prefs_dto(&refreshed)))
}

/// `POST /api/v1/read/translations/jobs` — queue one chapter or all chapters.
async fn create_job_route(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    ApiJson(body): ApiJson<CreateTranslationJobRequest>,
) -> AppResult<Json<TranslationJobDto>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let (work, _library) = require_work_access(&state.db, &auth, body.work_id).await?;
    let req_source = match body
        .source_language
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => Some(validate_source_language(raw, "source_language")?),
        None => None,
    };
    let req_target = match body
        .target_language
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => Some(validate_target_language(raw, "target_language")?),
        None => None,
    };
    let server_settings = load_settings(&state.db, &state.config).await?;
    let server_defaults = ServerDefaults::from_dto(&server_settings.translation);
    let account_default =
        load_account_default(&state.db, auth.account.id, &server_defaults).await?;
    let (server_routes, account_routes) =
        load_server_and_account_routes(&state.db, auth.account.id).await?;
    let resolved = resolve_translation_route(
        &server_defaults,
        &account_default,
        &server_routes,
        &account_routes,
        req_source.as_deref(),
        req_target.as_deref(),
        body.provider,
    );
    if resolved.endpoint.trim().is_empty() {
        return Err(AppError::validation(
            "translation endpoint is not configured",
        ));
    }
    let endpoint = validate_endpoint(&resolved.endpoint, "endpoint", false)?;
    let indices = chapter_indices(&state.db, work.id, body.chapter_idx).await?;
    let total = i64::try_from(indices.len()).unwrap_or(i64::MAX);
    let job_id = JobRegistry::new_job_id("translation");
    let job = create_job_with_route(
        &state.db,
        &CreateJobParams {
            id: &job_id,
            account_id: auth.account.id,
            work_id: work.id,
            chapter_idx: body.chapter_idx,
            source_language: &resolved.source_language,
            target_language: &resolved.target_language,
            provider: resolved.provider,
            model: resolved.model.trim(),
            endpoint: &endpoint,
            config_fingerprint: &resolved.config_fingerprint,
            route_source: &resolved.route_source,
            total,
        },
    )
    .await?;
    let dto = job.dto();
    state.jobs.upsert_job(&state.events, job.progress_dto());
    spawn_translation_job(Arc::clone(&state), job_id);
    Ok(Json(dto))
}

/// `GET /api/v1/read/translations/jobs` — own jobs, newest first.
async fn list_jobs_route(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<Vec<TranslationJobDto>>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let jobs = list_jobs(&state.db, auth.account.id).await?;
    Ok(Json(jobs))
}

/// `GET /api/v1/read/translations/jobs/{id}` — own job only (404 otherwise).
async fn get_job_route(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(job_id): Path<String>,
) -> AppResult<Json<TranslationJobDto>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let job = load_job_for_account(&state.db, auth.account.id, &job_id).await?;
    Ok(Json(job.dto()))
}

/// `POST /api/v1/read/translations/jobs/{id}/cancel` — cancel a queued/running
/// job. Completed/failed jobs are `409 conflict`; cancelling an already
/// cancelled job is idempotent.
async fn cancel_job_route(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(job_id): Path<String>,
) -> AppResult<Json<TranslationJobDto>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let job = load_job_for_account(&state.db, auth.account.id, &job_id).await?;
    match job.status.as_str() {
        "completed" | "failed" => {
            return Err(AppError::conflict("job has already finished"));
        }
        "cancelled" => return Ok(Json(job.dto())),
        _ => {}
    }
    update_job_status(&state.db, &job.id, "cancelled", job.progress, None).await?;
    state.jobs.cancel_job(&job.id);
    publish_job(&state, &job.id).await;
    let refreshed = load_job_for_account(&state.db, auth.account.id, &job_id).await?;
    Ok(Json(refreshed.dto()))
}

/// `POST /api/v1/read/translations/jobs/{id}/retry` — reset a failed/cancelled
/// job to `queued` (same id) and spawn a fresh worker; the stale cancellation
/// flag is cleared first so the worker does not abort immediately.
async fn retry_job_route(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(job_id): Path<String>,
) -> AppResult<Json<TranslationJobDto>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let job = load_job_for_account(&state.db, auth.account.id, &job_id).await?;
    if !matches!(job.status.as_str(), "failed" | "cancelled") {
        return Err(AppError::conflict(
            "only failed or cancelled jobs can be retried",
        ));
    }
    state.jobs.clear_job_cancel(&job.id);
    reset_job_for_retry(&state.db, &job.id).await?;
    let refreshed = load_job_for_account(&state.db, auth.account.id, &job_id).await?;
    state
        .jobs
        .upsert_job(&state.events, refreshed.progress_dto());
    spawn_translation_job(Arc::clone(&state), refreshed.id.clone());
    Ok(Json(refreshed.dto()))
}

/// `GET /api/v1/read/translations/audit` — own audit rows, newest first.
async fn audit_route(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<AuditQuery>,
) -> AppResult<Json<Vec<TranslationAuditDto>>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let rows = list_audit(&state.db, auth.account.id, limit).await?;
    Ok(Json(rows))
}
