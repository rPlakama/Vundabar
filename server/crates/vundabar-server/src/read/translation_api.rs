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
use vundabar_metadata::read_providers::authority_of;
use vundabar_types::{
    ApiKeyScope, CreateTranslationJobRequest, TranslationAuditDto, TranslationJobDto,
    TranslationPrefsDto, TranslationPrefsUpdate, TranslationProvider,
};

use crate::auth::extractors::AuthUser;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::jobs::JobRegistry;
use crate::read::access::require_work_access;
use crate::read::translation_jobs::{
    chapter_indices, create_job, list_audit, list_jobs, load_job_for_account, publish_job,
    reset_job_for_retry, spawn_translation_job, update_job_status,
};
use crate::settings::load_settings;
use crate::state::AppState;

const MAX_LANGUAGE_CHARS: usize = 16;
const MAX_MODEL_CHARS: usize = 128;
const MAX_API_KEY_CHARS: usize = 4096;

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
    }
}

fn validate_language(raw: &str, field: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_LANGUAGE_CHARS
        || !trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return Err(AppError::validation(format!(
            "{field} must be a 1–{MAX_LANGUAGE_CHARS} character language code"
        )));
    }
    Ok(trimmed.to_owned())
}

/// Effective translation preferences for one account (defaults + row + key).
pub struct EffectivePrefs {
    pub settings: TranslationSettings,
    pub api_key_configured: bool,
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
    Ok(EffectivePrefs {
        settings: TranslationSettings {
            provider,
            endpoint,
            model,
            source_language,
            target_language,
            api_key,
            chunk_chars: vundabar_ao3::translate::DEFAULT_CHUNK_CHARS,
        },
        api_key_configured,
    })
}

/// Read the raw encrypted API-key pair (for merge-preserving updates).
async fn existing_key_pair(
    db: &Db,
    account_id: i64,
) -> AppResult<(Option<Vec<u8>>, Option<Vec<u8>>)> {
    let row = sqlx::query(
        "SELECT api_key_ciphertext, api_key_nonce FROM translation_prefs WHERE account_id = ?1",
    )
    .bind(account_id)
    .fetch_optional(db.library())
    .await?;
    match row {
        Some(row) => Ok((
            row.try_get("api_key_ciphertext")?,
            row.try_get("api_key_nonce")?,
        )),
        None => Ok((None, None)),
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
        let trimmed = raw.trim();
        source_language = if trimmed.is_empty() {
            "auto".to_owned()
        } else {
            validate_language(trimmed, "source_language")?
        };
    }
    if let Some(raw) = body.target_language.as_deref() {
        target_language = validate_language(raw, "target_language")?;
    }
    if let Some(raw) = body.model.as_deref() {
        let trimmed = raw.trim();
        if trimmed.chars().count() > MAX_MODEL_CHARS || trimmed.chars().any(char::is_control) {
            return Err(AppError::validation(format!(
                "model must be at most {MAX_MODEL_CHARS} printable characters"
            )));
        }
        model = trimmed.to_owned();
    }
    if let Some(raw) = body.endpoint.as_deref() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            endpoint = String::new();
        } else {
            if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
                return Err(AppError::validation("endpoint must be an http(s) URL"));
            }
            if authority_of(trimmed).is_none() {
                return Err(AppError::validation("endpoint must be a valid http(s) URL"));
            }
            endpoint = trimmed.trim_end_matches('/').to_owned();
        }
    }

    let (mut ciphertext, mut nonce) = existing_key_pair(&state.db, auth.account.id).await?;
    if body.clear_api_key == Some(true) {
        ciphertext = None;
        nonce = None;
    } else if let Some(raw) = body.api_key.as_deref() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            if trimmed.chars().count() > MAX_API_KEY_CHARS || trimmed.chars().any(char::is_control)
            {
                return Err(AppError::validation("api_key is invalid"));
            }
            let key = load_key(&state).await?;
            let encrypted = encrypt_text(&key, trimmed).map_err(|err| {
                tracing::error!(error = %err, "translation API key encryption failed");
                AppError::internal("secret storage unavailable")
            })?;
            ciphertext = Some(encrypted.ciphertext);
            nonce = Some(encrypted.nonce);
        }
    }

    let now = now_ms();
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
    .execute(state.db.library())
    .await?;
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
    let prefs = load_effective_prefs(&state, auth.account.id).await?;
    if prefs.settings.endpoint.trim().is_empty() {
        return Err(AppError::validation(
            "translation endpoint is not configured",
        ));
    }
    let provider = body.provider.unwrap_or(prefs.settings.provider);
    let source_language = match body
        .source_language
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => validate_language(raw, "source_language")?,
        None => {
            let current = prefs.settings.source_language.trim();
            if current.is_empty() {
                "auto".to_owned()
            } else {
                current.to_owned()
            }
        }
    };
    let target_language = match body
        .target_language
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => validate_language(raw, "target_language")?,
        None => {
            let current = prefs.settings.target_language.trim();
            if current.is_empty() {
                "en".to_owned()
            } else {
                current.to_owned()
            }
        }
    };
    let indices = chapter_indices(&state.db, work.id, body.chapter_idx).await?;
    let total = i64::try_from(indices.len()).unwrap_or(i64::MAX);
    let job_id = JobRegistry::new_job_id("translation");
    let job = create_job(
        &state.db,
        &job_id,
        auth.account.id,
        work.id,
        body.chapter_idx,
        &source_language,
        &target_language,
        provider,
        prefs.settings.model.trim(),
        total,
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
