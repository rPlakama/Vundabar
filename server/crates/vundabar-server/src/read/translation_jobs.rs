//! Translation runtime: effective account preferences (with write-only API-key
//! decryption), the background job worker, `translation_cache` hit/miss and
//! `translation_audit` rows.
//!
//! Job identity: the DTO `id` is `JobRegistry::new_job_id("translation")`
//! (`translation-<uuid>`), which is also the SSE `JobProgress` `job_id` and the
//! `JobRegistry` cancellation key — no extra prefix is applied. Workers poll
//! `state.jobs.is_cancelled(&job_id)` before/after each provider call and
//! between chapters; `cancel` sets the DB status to `cancelled` and calls
//! `JobRegistry::cancel_job`, `retry` clears the cancellation flag via
//! `JobRegistry::clear_job_cancel`, resets the row to `queued` and spawns a new
//! worker under the same id.
//!
//! Cache semantics: `translation_cache` is keyed by
//! `(work_id, chapter_idx, target_language)` and stores `content_hash` = SHA-256
//! of the *source* chapter HTML, so a cache row only counts as a hit when the
//! source content still matches; otherwise the chapter is re-translated and the
//! row is replaced. Audit rows are written for both hits (`cached = 1`) and
//! provider calls (`cached = 0`), with `status = 'ok' | 'error'`.

use std::sync::Arc;

use sqlx::Row;
use vundabar_ao3::translate::effective_model;
use vundabar_ao3::{TranslateError, TranslationEngine};
use vundabar_types::{
    JobProgressDto, JobStatus, TranslationAuditDto, TranslationJobDto, TranslationJobStatus,
    TranslationProvider,
};

use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::read::catalog_queries::sha256_hex;
use crate::read::translation_resolver::{resolve_job_runtime, validate_endpoint};
use crate::settings::load_settings;
use crate::state::AppState;

/// Job status string ↔ DTO enum.
pub fn status_from_str(raw: &str) -> TranslationJobStatus {
    match raw {
        "running" => TranslationJobStatus::Running,
        "completed" => TranslationJobStatus::Completed,
        "failed" => TranslationJobStatus::Failed,
        "cancelled" => TranslationJobStatus::Cancelled,
        _ => TranslationJobStatus::Queued,
    }
}

/// DTO enum → job status string.
#[must_use]
pub fn status_str(status: TranslationJobStatus) -> &'static str {
    match status {
        TranslationJobStatus::Queued => "queued",
        TranslationJobStatus::Running => "running",
        TranslationJobStatus::Completed => "completed",
        TranslationJobStatus::Failed => "failed",
        TranslationJobStatus::Cancelled => "cancelled",
    }
}

fn provider_from_str(raw: &str) -> TranslationProvider {
    TranslationProvider::parse(raw).unwrap_or(TranslationProvider::LibreTranslate)
}

/// One `translation_jobs` row joined with its work title.
#[derive(Debug, Clone)]
pub struct JobRow {
    pub id: String,
    pub account_id: i64,
    pub work_id: i64,
    pub work_title: String,
    pub chapter_idx: Option<i64>,
    pub source_language: String,
    pub target_language: String,
    pub provider: String,
    pub model: String,
    pub endpoint: String,
    pub config_fingerprint: String,
    pub route_source: String,
    pub status: String,
    pub progress: i64,
    pub total: i64,
    pub error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl JobRow {
    /// Public DTO for API responses (never includes account id or secrets).
    #[must_use]
    pub fn dto(&self) -> TranslationJobDto {
        TranslationJobDto {
            id: self.id.clone(),
            work_id: self.work_id,
            work_title: self.work_title.clone(),
            chapter_idx: self.chapter_idx,
            source_language: self.source_language.clone(),
            target_language: self.target_language.clone(),
            provider: provider_from_str(&self.provider),
            status: status_from_str(&self.status),
            progress: self.progress,
            total: self.total,
            error: self.error.clone(),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }

    /// Human label for SSE progress (`work title + chapter`).
    #[must_use]
    pub fn label(&self) -> String {
        match self.chapter_idx {
            Some(chapter_idx) => format!(
                "{} — chapter {}",
                self.work_title,
                chapter_idx.saturating_add(1)
            ),
            None => format!("{} — all chapters", self.work_title),
        }
    }

    /// Job-progress snapshot for the SSE bus / `JobRegistry`.
    #[must_use]
    pub fn progress_dto(&self) -> JobProgressDto {
        let status = status_from_str(&self.status);
        let done = matches!(
            status,
            TranslationJobStatus::Completed
                | TranslationJobStatus::Failed
                | TranslationJobStatus::Cancelled
        );
        let pct = if self.total > 0 {
            u32::try_from((self.progress.max(0).saturating_mul(100)) / self.total)
                .unwrap_or(100)
                .min(100)
        } else {
            0
        };
        JobProgressDto {
            job_id: self.id.clone(),
            kind: "translation".to_owned(),
            label: self.label(),
            status: match status {
                TranslationJobStatus::Queued => JobStatus::Queued,
                TranslationJobStatus::Running => JobStatus::Running,
                TranslationJobStatus::Completed => JobStatus::Completed,
                TranslationJobStatus::Failed => JobStatus::Failed,
                TranslationJobStatus::Cancelled => JobStatus::Cancelled,
            },
            pct: Some(pct),
            message: self.error.clone(),
            done,
            started_at: self.created_at,
            finished_at: done.then_some(self.updated_at),
        }
    }
}

const JOB_SELECT: &str = "SELECT j.id, j.account_id, j.work_id, COALESCE(w.title, '') AS work_title, j.chapter_idx, j.source_language, j.target_language, j.provider, j.model, j.endpoint, j.config_fingerprint, j.route_source, j.status, j.progress, j.total, j.error, j.created_at, j.updated_at FROM translation_jobs j LEFT JOIN read_works w ON w.id = j.work_id";

fn job_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<JobRow> {
    Ok(JobRow {
        id: row.try_get("id")?,
        account_id: row.try_get("account_id")?,
        work_id: row.try_get("work_id")?,
        work_title: row.try_get("work_title")?,
        chapter_idx: row.try_get("chapter_idx")?,
        source_language: row.try_get("source_language")?,
        target_language: row.try_get("target_language")?,
        provider: row.try_get("provider")?,
        model: row.try_get("model")?,
        endpoint: row.try_get("endpoint")?,
        config_fingerprint: row.try_get("config_fingerprint")?,
        route_source: row.try_get("route_source")?,
        status: row.try_get("status")?,
        progress: row.try_get("progress")?,
        total: row.try_get("total")?,
        error: row.try_get("error")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Load one job by id (worker path; no account check).
pub async fn load_job(db: &Db, job_id: &str) -> AppResult<JobRow> {
    let sql = format!("{JOB_SELECT} WHERE j.id = ?1");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(job_id)
        .fetch_optional(db.library())
        .await?
        .ok_or_else(|| AppError::not_found("translation job not found"))?;
    job_from_row(&row)
}

/// Load one job only when it belongs to `account_id` (another account's job is
/// reported as `404`, never disclosed).
pub async fn load_job_for_account(db: &Db, account_id: i64, job_id: &str) -> AppResult<JobRow> {
    let sql = format!("{JOB_SELECT} WHERE j.id = ?1 AND j.account_id = ?2");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(job_id)
        .bind(account_id)
        .fetch_optional(db.library())
        .await?
        .ok_or_else(|| AppError::not_found("translation job not found"))?;
    job_from_row(&row)
}

/// All jobs of one account, newest first.
pub async fn list_jobs(db: &Db, account_id: i64) -> AppResult<Vec<TranslationJobDto>> {
    let sql = format!("{JOB_SELECT} WHERE j.account_id = ?1 ORDER BY j.created_at DESC, j.id DESC");
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(account_id)
        .fetch_all(db.library())
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(job_from_row(&row)?.dto());
    }
    Ok(out)
}

/// Audit rows of one account, newest first.
pub async fn list_audit(
    db: &Db,
    account_id: i64,
    limit: u32,
) -> AppResult<Vec<TranslationAuditDto>> {
    let rows = sqlx::query(
        "SELECT id, work_id, chapter_idx, provider, target_language, chars, cached, status, created_at FROM translation_audit WHERE account_id = ?1 ORDER BY created_at DESC, id DESC LIMIT ?2",
    )
    .bind(account_id)
    .bind(i64::from(limit))
    .fetch_all(db.library())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(TranslationAuditDto {
            id: row.try_get("id")?,
            work_id: row.try_get("work_id")?,
            chapter_idx: row.try_get("chapter_idx")?,
            provider: row.try_get("provider")?,
            target_language: row.try_get("target_language")?,
            chars: row.try_get("chars")?,
            cached: row.try_get::<i64, _>("cached")? != 0,
            status: row.try_get("status")?,
            created_at: row.try_get("created_at")?,
        });
    }
    Ok(out)
}

/// Parameters for inserting a queued `translation_jobs` row with route snapshot.
pub struct CreateJobParams<'a> {
    pub id: &'a str,
    pub account_id: i64,
    pub work_id: i64,
    pub chapter_idx: Option<i64>,
    pub source_language: &'a str,
    pub target_language: &'a str,
    pub provider: TranslationProvider,
    pub model: &'a str,
    pub endpoint: &'a str,
    pub config_fingerprint: &'a str,
    pub route_source: &'a str,
    pub total: i64,
}

/// Create a queued job row with its resolved route snapshot and return it.
pub async fn create_job_with_route(db: &Db, params: &CreateJobParams<'_>) -> AppResult<JobRow> {
    let now = now_ms();
    sqlx::query(
        "INSERT INTO translation_jobs (id, account_id, work_id, chapter_idx, source_language, target_language, provider, model, endpoint, config_fingerprint, route_source, status, progress, total, error, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'queued', 0, ?12, NULL, ?13, ?13)",
    )
    .bind(params.id)
    .bind(params.account_id)
    .bind(params.work_id)
    .bind(params.chapter_idx)
    .bind(params.source_language)
    .bind(params.target_language)
    .bind(params.provider.as_str())
    .bind(params.model)
    .bind(params.endpoint)
    .bind(params.config_fingerprint)
    .bind(params.route_source)
    .bind(params.total)
    .bind(now)
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    load_job(db, params.id).await
}

/// Create a queued job row and return it (legacy wrapper without route snapshot).
#[allow(
    clippy::too_many_arguments,
    reason = "job row fields map 1:1 to the translation_jobs table"
)]
pub async fn create_job(
    db: &Db,
    id: &str,
    account_id: i64,
    work_id: i64,
    chapter_idx: Option<i64>,
    source_language: &str,
    target_language: &str,
    provider: TranslationProvider,
    model: &str,
    total: i64,
) -> AppResult<JobRow> {
    create_job_with_route(
        db,
        &CreateJobParams {
            id,
            account_id,
            work_id,
            chapter_idx,
            source_language,
            target_language,
            provider,
            model,
            endpoint: "",
            config_fingerprint: "",
            route_source: "default",
            total,
        },
    )
    .await
}

/// Update job status/progress/error and bump the write epoch.
pub async fn update_job_status(
    db: &Db,
    job_id: &str,
    status: &str,
    progress: i64,
    error: Option<&str>,
) -> AppResult<()> {
    let now = now_ms();
    sqlx::query(
        "UPDATE translation_jobs SET status = ?1, progress = ?2, error = ?3, updated_at = ?4 WHERE id = ?5",
    )
    .bind(status)
    .bind(progress)
    .bind(error)
    .bind(now)
    .bind(job_id)
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(())
}

/// Mark a queued job running with its chapter total.
pub async fn mark_job_running(db: &Db, job_id: &str, total: i64) -> AppResult<()> {
    let now = now_ms();
    sqlx::query(
        "UPDATE translation_jobs SET status = 'running', progress = 0, total = ?1, error = NULL, updated_at = ?2 WHERE id = ?3 AND status = 'queued'",
    )
    .bind(total)
    .bind(now)
    .bind(job_id)
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(())
}

/// Reset a failed/cancelled job to queued for a retry (same id).
pub async fn reset_job_for_retry(db: &Db, job_id: &str) -> AppResult<()> {
    let now = now_ms();
    // Retry is a fresh attempt against the account's current preferences:
    // clear the job's endpoint/model/fingerprint snapshot so
    // `resolve_job_runtime` re-resolves them instead of reusing a stale
    // (possibly failing) endpoint captured when the job was first created.
    sqlx::query(
        "UPDATE translation_jobs
         SET status = 'queued', progress = 0, error = NULL,
             endpoint = '', model = '', config_fingerprint = '', route_source = 'default',
             updated_at = ?1
         WHERE id = ?2",
    )
    .bind(now)
    .bind(job_id)
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(())
}

/// Publish the current job snapshot to `JobRegistry` + SSE bus.
pub async fn publish_job(state: &AppState, job_id: &str) {
    match load_job(&state.db, job_id).await {
        Ok(row) => state.jobs.upsert_job(&state.events, row.progress_dto()),
        Err(err) => {
            tracing::warn!(job_id = %job_id, error = %err, "failed to publish translation job progress")
        }
    }
}

/// Chapter indices to translate: all `read_chapters` rows (falling back to
/// `chapter_cache` when the listing index is absent), or just the requested
/// chapter when it exists.
pub async fn chapter_indices(db: &Db, work_id: i64, requested: Option<i64>) -> AppResult<Vec<i64>> {
    let mut indices: Vec<i64> = sqlx::query_scalar(
        "SELECT chapter_idx FROM read_chapters WHERE work_id = ?1 ORDER BY chapter_idx ASC",
    )
    .bind(work_id)
    .fetch_all(db.library())
    .await?;
    if indices.is_empty() {
        indices = sqlx::query_scalar(
            "SELECT chapter_idx FROM chapter_cache WHERE work_id = ?1 ORDER BY chapter_idx ASC",
        )
        .bind(work_id)
        .fetch_all(db.media())
        .await?;
    }
    match requested {
        Some(index) => {
            if indices.contains(&index) {
                Ok(vec![index])
            } else {
                Err(AppError::not_found("chapter not found"))
            }
        }
        None => {
            if indices.is_empty() {
                return Err(AppError::validation(
                    "work has no reflowable chapters to translate",
                ));
            }
            Ok(indices)
        }
    }
}

/// Safe job error text (never contains API keys, prompts or response bodies).
fn safe_translate_error(err: &TranslateError) -> String {
    match err {
        TranslateError::Cancelled => "translation cancelled".to_owned(),
        TranslateError::MissingEndpoint => "translation endpoint is not configured".to_owned(),
        TranslateError::Http { source } if source.is_ssrf() => {
            "translation endpoint is not allowed by server policy".to_owned()
        }
        TranslateError::Http { .. } => "translation provider is unreachable".to_owned(),
        TranslateError::Upstream { status } => {
            format!("translation provider returned HTTP {status}")
        }
        TranslateError::Parse | TranslateError::EmptyResponse => {
            "translation provider returned an unusable response".to_owned()
        }
    }
}

struct SourceChapter {
    content_html: String,
    content_hash: String,
}

async fn load_source_chapter(
    db: &Db,
    work_id: i64,
    chapter_idx: i64,
) -> AppResult<Option<SourceChapter>> {
    let row = sqlx::query(
        "SELECT content_html, content_hash FROM chapter_cache WHERE work_id = ?1 AND chapter_idx = ?2",
    )
    .bind(work_id)
    .bind(chapter_idx)
    .fetch_optional(db.media())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let content_html: String = row.try_get("content_html")?;
    let stored_hash: String = row.try_get("content_hash")?;
    let content_hash = if stored_hash.trim().is_empty() {
        sha256_hex(content_html.as_bytes())
    } else {
        stored_hash
    };
    Ok(Some(SourceChapter {
        content_html,
        content_hash,
    }))
}

struct CachedTranslation {
    content_hash: String,
    config_fingerprint: String,
}

async fn load_cached_translation(
    db: &Db,
    work_id: i64,
    chapter_idx: i64,
    target_language: &str,
) -> AppResult<Option<CachedTranslation>> {
    let row = sqlx::query(
        "SELECT content_hash, config_fingerprint FROM translation_cache WHERE work_id = ?1 AND chapter_idx = ?2 AND target_language = ?3 COLLATE NOCASE LIMIT 1",
    )
    .bind(work_id)
    .bind(chapter_idx)
    .bind(target_language)
    .fetch_optional(db.library())
    .await?;
    match row {
        Some(row) => Ok(Some(CachedTranslation {
            content_hash: row.try_get("content_hash")?,
            config_fingerprint: row.try_get("config_fingerprint")?,
        })),
        None => Ok(None),
    }
}

struct CacheWriteParams<'a> {
    work_id: i64,
    chapter_idx: i64,
    source_language: &'a str,
    target_language: &'a str,
    provider: &'a str,
    model: &'a str,
    config_fingerprint: &'a str,
    content_hash: &'a str,
    content_html: &'a str,
}

async fn store_cached_translation(db: &Db, params: &CacheWriteParams<'_>) -> AppResult<()> {
    let now = now_ms();
    sqlx::query(
        "INSERT INTO translation_cache (work_id, chapter_idx, target_language, provider, source_language, model, config_fingerprint, content_hash, content_html, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)
         ON CONFLICT(work_id, chapter_idx, target_language) DO UPDATE SET
            provider = excluded.provider,
            source_language = excluded.source_language,
            model = excluded.model,
            config_fingerprint = excluded.config_fingerprint,
            content_hash = excluded.content_hash,
            content_html = excluded.content_html,
            updated_at = excluded.updated_at",
    )
    .bind(params.work_id)
    .bind(params.chapter_idx)
    .bind(params.target_language)
    .bind(params.provider)
    .bind(params.source_language)
    .bind(params.model)
    .bind(params.config_fingerprint)
    .bind(params.content_hash)
    .bind(params.content_html)
    .bind(now)
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "audit row fields map 1:1 to the table"
)]
async fn record_audit(
    db: &Db,
    account_id: i64,
    work_id: i64,
    chapter_idx: i64,
    provider: &str,
    target_language: &str,
    chars: i64,
    cached: bool,
    status: &str,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO translation_audit (account_id, work_id, chapter_idx, provider, target_language, chars, cached, status, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )
    .bind(account_id)
    .bind(work_id)
    .bind(chapter_idx)
    .bind(provider)
    .bind(target_language)
    .bind(chars)
    .bind(i64::from(cached))
    .bind(status)
    .bind(now_ms())
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(())
}

fn translation_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SEM.get_or_init(|| tokio::sync::Semaphore::new(2))
}

/// Spawn the background worker for a job (used by create + retry).
pub fn spawn_translation_job(state: Arc<AppState>, job_id: String) {
    tokio::spawn(async move {
        let _permit = translation_semaphore().acquire().await;
        run_translation_job(state, job_id).await;
    });
}

/// Worker entry point; any unexpected error marks a still-active job failed.
pub async fn run_translation_job(state: Arc<AppState>, job_id: String) {
    if let Err(err) = Box::pin(execute_job(&state, &job_id)).await {
        tracing::warn!(job_id = %job_id, error = %err, "translation job failed with internal error");
        if let Ok(job) = load_job(&state.db, &job_id).await
            && matches!(job.status.as_str(), "queued" | "running")
        {
            if let Err(update_err) = update_job_status(
                &state.db,
                &job_id,
                "failed",
                job.progress,
                Some("translation job failed"),
            )
            .await
            {
                tracing::warn!(job_id = %job_id, error = %update_err, "failed to record translation job failure");
            }
            publish_job(&state, &job_id).await;
        }
    }
}

async fn execute_job(state: &Arc<AppState>, job_id: &str) -> AppResult<()> {
    let db = &state.db;
    let job = load_job(db, job_id).await?;
    if matches!(job.status.as_str(), "completed" | "failed" | "cancelled") {
        return Ok(());
    }
    if state.jobs.is_cancelled(&job.id) {
        update_job_status(db, &job.id, "cancelled", job.progress, None).await?;
        publish_job(state, &job.id).await;
        return Ok(());
    }
    let indices = chapter_indices(db, job.work_id, job.chapter_idx).await?;
    let total = i64::try_from(indices.len()).unwrap_or(i64::MAX);
    mark_job_running(db, &job.id, total).await?;
    publish_job(state, &job.id).await;

    let server_settings = load_settings(db, &state.config).await?;
    let job_provider = provider_from_str(&job.provider);
    let runtime = resolve_job_runtime(
        db,
        &state.config.data_dir,
        &server_settings.translation,
        job.account_id,
        job_provider,
        &job.source_language,
        &job.target_language,
        &job.endpoint,
        &job.model,
        &job.config_fingerprint,
    )
    .await?;
    let settings = runtime.settings;
    let config_fingerprint = runtime.config_fingerprint;
    let source_lang = settings.source_language.clone();
    let target_lang = settings.target_language.clone();
    if settings.endpoint.trim().is_empty()
        || validate_endpoint(&settings.endpoint, "endpoint", false).is_err()
    {
        let message = "translation endpoint is not configured";
        update_job_status(db, &job.id, "failed", 0, Some(message)).await?;
        publish_job(state, &job.id).await;
        return Ok(());
    }
    let effective_model_name = effective_model(&settings).to_owned();
    let engine = TranslationEngine::new(
        &state.config.user_agent,
        &settings.endpoint,
        state.config.allow_private_provider_endpoints,
    );
    let provider_label = settings.provider.as_str().to_owned();

    let mut completed: i64 = 0;
    for chapter_idx in &indices {
        if state.jobs.is_cancelled(&job.id) {
            update_job_status(db, &job.id, "cancelled", completed, None).await?;
            publish_job(state, &job.id).await;
            return Ok(());
        }
        let source = match load_source_chapter(db, job.work_id, *chapter_idx).await? {
            Some(source) => source,
            None => {
                let message = "chapter content is missing from the chapter cache";
                update_job_status(db, &job.id, "failed", completed, Some(message)).await?;
                publish_job(state, &job.id).await;
                return Ok(());
            }
        };
        let chars = i64::try_from(source.content_html.chars().count()).unwrap_or(i64::MAX);
        let cached = load_cached_translation(db, job.work_id, *chapter_idx, &target_lang).await?;
        let cache_hit = cached.as_ref().is_some_and(|entry| {
            entry.content_hash == source.content_hash
                && !config_fingerprint.is_empty()
                && entry.config_fingerprint == config_fingerprint
        });
        if cache_hit {
            record_audit(
                db,
                job.account_id,
                job.work_id,
                *chapter_idx,
                &provider_label,
                &target_lang,
                chars,
                true,
                "ok",
            )
            .await?;
        } else {
            let cancel_state = Arc::clone(state);
            let cancel_job_id = job.id.clone();
            let cancelled = move || cancel_state.jobs.is_cancelled(&cancel_job_id);
            match engine
                .translate_html(&settings, &source.content_html, &cancelled)
                .await
            {
                Ok(translated) => {
                    store_cached_translation(
                        db,
                        &CacheWriteParams {
                            work_id: job.work_id,
                            chapter_idx: *chapter_idx,
                            source_language: &source_lang,
                            target_language: &target_lang,
                            provider: &provider_label,
                            model: &effective_model_name,
                            config_fingerprint: &config_fingerprint,
                            content_hash: &source.content_hash,
                            content_html: &translated.text,
                        },
                    )
                    .await?;
                    record_audit(
                        db,
                        job.account_id,
                        job.work_id,
                        *chapter_idx,
                        &provider_label,
                        &target_lang,
                        chars,
                        false,
                        "ok",
                    )
                    .await?;
                }
                Err(TranslateError::Cancelled) => {
                    update_job_status(db, &job.id, "cancelled", completed, None).await?;
                    publish_job(state, &job.id).await;
                    return Ok(());
                }
                Err(err) => {
                    let message = safe_translate_error(&err);
                    if let Err(audit_err) = record_audit(
                        db,
                        job.account_id,
                        job.work_id,
                        *chapter_idx,
                        &provider_label,
                        &target_lang,
                        chars,
                        false,
                        "error",
                    )
                    .await
                    {
                        tracing::warn!(job_id = %job.id, error = %audit_err, "failed to record translation audit error row");
                    }
                    update_job_status(db, &job.id, "failed", completed, Some(&message)).await?;
                    publish_job(state, &job.id).await;
                    return Ok(());
                }
            }
        }
        completed = completed.saturating_add(1);
        update_job_status(db, &job.id, "running", completed, None).await?;
        publish_job(state, &job.id).await;
    }
    update_job_status(db, &job.id, "completed", completed, None).await?;
    publish_job(state, &job.id).await;
    Ok(())
}
