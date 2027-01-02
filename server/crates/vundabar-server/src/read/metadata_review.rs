//! Admin metadata review helpers, field locks and the opt-in auto-match
//! worker (Luthesca metadata parity subset).
//!
//! Routes (all `AdminUser`; mutations also require CSRF):
//! * `GET  /api/v1/admin/metadata/review` — pending review items (same shape
//!   as `GET /admin/metadata/queue?status=pending`).
//! * `GET  /api/v1/admin/metadata/review/{work_id}` — pending items for one
//!   work (candidate detail).
//! * `POST /api/v1/admin/metadata/review/{work_id}/dismiss` — reject all
//!   pending items for that work.
//! * `GET  /api/v1/admin/metadata/locks` → `MetadataLocksResponse { work_ids }`.
//! * `PATCH /api/v1/admin/metadata/locks` (`MetadataLocksUpdate`) — set/clear
//!   the `do_not_match` lock in `read_works.metadata_json`.
//! * `POST /api/v1/admin/metadata/match` (`MetadataMatchRequest`) — start a
//!   background auto-match sweep over eligible works; returns
//!   `MetadataMatchAccepted { job_id, works }` and publishes SSE
//!   `job_progress` (`kind = "metadata_match"`, `job_id = "metadata-match-…"`).
//! * `GET  /api/v1/admin/metadata/match/{job_id}` → `JobProgressDto`.
//!
//! Auto-match policy (series-aware, conservative):
//! * target query = the work's series title when it has one, else the cleaned
//!   title (+ work author/year hints for scoring only); providers are filtered
//!   by `supported_kinds`;
//! * locked (`do_not_match`) works and works already carrying applied external
//!   metadata (`metadata_source`) are skipped;
//! * a confident, unambiguous match (`AutoAccept`: score at least 0.90 with
//!   an ambiguity margin of at least 0.08; provider consensus on the same
//!   normalized title also counts as unambiguous) is applied **without
//!   overwriting the work title** — only missing overview/year/author and the
//!   matched cover (strict SSRF-safe fetch) are filled in, then
//!   `metadata_source`/`provider_id`/`identified_at`/`auto_matched*` are
//!   recorded so rescans preserve it;
//! * everything else is left untouched (manual Identify remains available);
//!   the job reports `matched`/`skipped`/`failed` counts and progress.
//!
//! The auto-match is opt-in and admin-triggered; nothing fetches external
//! metadata during a library scan.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use sqlx::Row;
use vundabar_metadata::matcher::{self, MatchDecision, MatchThresholds, evaluate_scored};
use vundabar_types::{
    ApplyIdentifyRequest, JobProgressDto, JobStatus, MetadataLocksResponse, MetadataLocksUpdate,
    MetadataMatchAccepted, MetadataMatchRequest, MetadataQueueResponse, OkResponse,
};

use crate::activity::log_activity;
use crate::auth::extractors::AdminUser;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::jobs::new_job;
use crate::read::access::{ReadWorkRow, load_work};
use crate::read::catalog_queries::work_from_row;
use crate::read::formats::series_resolve::metadata_map;
use crate::read::identify_store::{apply_review_item, enqueue_candidate, list_queue};
use crate::read::metadata_api::{
    QueueQuery, plan_query, provider_configs_for, run_identify, series_title_for_work,
};
use crate::settings::load_settings;
use crate::state::AppState;

const WORK_COLUMNS: &str = "id, library_id, series_id, kind, format, title, sort_title, author, year, overview, language, page_count, chapter_count, word_count, palette_seed, cover_rel, fs_path, fs_size, fs_mtime_ns, source, external_id, metadata_json, added_at, updated_at";

/// Routes merged into the Read metadata router.
pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/admin/metadata/review", get(review_list))
        .route(
            "/api/v1/admin/metadata/review/{work_id}",
            get(review_detail),
        )
        .route(
            "/api/v1/admin/metadata/review/{work_id}/dismiss",
            post(review_dismiss),
        )
        .route(
            "/api/v1/admin/metadata/locks",
            get(locks_get).patch(locks_update),
        )
        .route("/api/v1/admin/metadata/match", post(match_start))
        .route("/api/v1/admin/metadata/match/{job_id}", get(match_status))
}

fn is_locked(work: &ReadWorkRow) -> bool {
    metadata_map(work.metadata_json.as_deref())
        .get("do_not_match")
        .and_then(Value::as_bool)
        == Some(true)
}

fn has_external_metadata(work: &ReadWorkRow) -> bool {
    metadata_map(work.metadata_json.as_deref())
        .get("metadata_source")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
}

async fn review_list(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    ApiQuery(query): ApiQuery<QueueQuery>,
) -> AppResult<Json<MetadataQueueResponse>> {
    auth.require_admin()?;
    let limit = query.limit.unwrap_or(100).clamp(1, 200);
    let response = list_queue(&state.db, Some("pending"), limit).await?;
    Ok(Json(response))
}

async fn review_detail(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    Path(work_id): Path<i64>,
    ApiQuery(query): ApiQuery<QueueQuery>,
) -> AppResult<Json<MetadataQueueResponse>> {
    auth.require_admin()?;
    let _work = load_work(&state.db, work_id).await?;
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let all = list_queue(&state.db, Some("pending"), 200).await?;
    let items: Vec<_> = all
        .items
        .into_iter()
        .filter(|item| item.work_id == work_id)
        .take(limit as usize)
        .collect();
    let pending = i64::try_from(items.len()).unwrap_or(i64::MAX);
    Ok(Json(MetadataQueueResponse { items, pending }))
}

async fn review_dismiss(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    Path(work_id): Path<i64>,
) -> AppResult<Json<OkResponse>> {
    auth.require_admin()?;
    auth.require_csrf(&headers)?;
    let work = load_work(&state.db, work_id).await?;
    let now = now_ms();
    let result = sqlx::query(
        "UPDATE metadata_review_queue SET status = 'rejected', reviewed_at = ?1 WHERE work_id = ?2 AND status = 'pending'",
    )
    .bind(now)
    .bind(work_id)
    .execute(state.db.library())
    .await?;
    state.db.bump_write_epoch();
    if let Err(err) = log_activity(
        &state.db,
        "metadata.review.dismiss",
        "info",
        &format!(
            "dismissed {} pending candidate(s) for work #{}",
            result.rows_affected(),
            work_id
        ),
        Some(auth.account.id),
        work.library_id,
    )
    .await
    {
        tracing::warn!(error = %err, "activity log write failed");
    }
    Ok(Json(OkResponse::ok()))
}

async fn locks_get(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
) -> AppResult<Json<MetadataLocksResponse>> {
    auth.require_admin()?;
    let rows =
        sqlx::query("SELECT id, metadata_json FROM read_works WHERE metadata_json IS NOT NULL")
            .fetch_all(state.db.library())
            .await?;
    let mut work_ids: Vec<i64> = Vec::new();
    for row in rows {
        let id: i64 = row.try_get("id")?;
        let raw: Option<String> = row.try_get("metadata_json")?;
        let map = metadata_map(raw.as_deref());
        if map.get("do_not_match").and_then(Value::as_bool) == Some(true) {
            work_ids.push(id);
        }
    }
    work_ids.sort_unstable();
    Ok(Json(MetadataLocksResponse { work_ids }))
}

async fn locks_update(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    ApiJson(body): ApiJson<MetadataLocksUpdate>,
) -> AppResult<Json<OkResponse>> {
    auth.require_admin()?;
    auth.require_csrf(&headers)?;
    let mut seen: Vec<i64> = Vec::new();
    for id in &body.work_ids {
        if *id <= 0 {
            return Err(AppError::validation("work_ids must be positive"));
        }
        if !seen.contains(id) {
            seen.push(*id);
        }
    }
    if seen.is_empty() || seen.len() > 200 {
        return Err(AppError::validation("work_ids must contain 1–200 ids"));
    }
    let now = now_ms();
    let mut updated = 0u32;
    for work_id in &seen {
        let existing: Option<Option<String>> =
            sqlx::query_scalar("SELECT metadata_json FROM read_works WHERE id = ?1")
                .bind(work_id)
                .fetch_optional(state.db.library())
                .await?;
        let Some(raw) = existing else {
            return Err(AppError::not_found(format!("work #{work_id} not found")));
        };
        let mut map = metadata_map(raw.as_deref());
        if body.locked {
            map.insert("do_not_match".to_owned(), Value::Bool(true));
        } else {
            map.remove("do_not_match");
        }
        let metadata_json = serde_json::to_string(&Value::Object(map))
            .map_err(|_| AppError::internal("failed to serialize work metadata"))?;
        sqlx::query("UPDATE read_works SET metadata_json = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(&metadata_json)
            .bind(now)
            .bind(work_id)
            .execute(state.db.library())
            .await?;
        updated += 1;
    }
    state.db.bump_write_epoch();
    if let Err(err) = log_activity(
        &state.db,
        if body.locked {
            "metadata.lock"
        } else {
            "metadata.unlock"
        },
        "info",
        &format!(
            "{} {updated} work(s) for auto-match",
            if body.locked { "locked" } else { "unlocked" }
        ),
        Some(auth.account.id),
        None,
    )
    .await
    {
        tracing::warn!(error = %err, "activity log write failed");
    }
    Ok(Json(OkResponse::ok()))
}

async fn match_status(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    Path(job_id): Path<String>,
) -> AppResult<Json<JobProgressDto>> {
    auth.require_admin()?;
    state
        .jobs
        .job(&job_id)
        .map(Json)
        .ok_or_else(|| AppError::not_found("metadata match job not found"))
}

async fn match_start(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    ApiJson(body): ApiJson<MetadataMatchRequest>,
) -> AppResult<Json<MetadataMatchAccepted>> {
    auth.require_admin()?;
    auth.require_csrf(&headers)?;
    let settings = load_settings(&state.db, &state.config).await?;
    if !settings
        .metadata_providers
        .iter()
        .any(|provider| provider.enabled)
    {
        return Err(AppError::conflict("no metadata providers are enabled"));
    }
    let limit = body.limit.unwrap_or(20).clamp(1, 100);
    if body.work_id.is_none()
        && let Some(library_id) = body.library_id
        && let Ok(lib) = crate::auth::acl::get_library(&state.db, library_id).await
    {
        if lib.space == vundabar_types::MediaSpace::Watch {
            let accepted = crate::watch::metadata_api::batch_match_watch_library(
                Arc::clone(&state),
                library_id,
                lib.kind.as_str(),
                body.rematch,
                limit,
                Some(auth.account.id),
            )
            .await?;
            return Ok(Json(accepted));
        }
        if lib.space == vundabar_types::MediaSpace::Listen {
            let accepted = crate::listen::metadata_api::batch_match_listen_library(
                Arc::clone(&state),
                library_id,
                body.rematch,
                limit,
                Some(auth.account.id),
            )
            .await?;
            return Ok(Json(accepted));
        }
    }
    let fetch_limit = i64::from(limit.saturating_mul(3).min(300));
    let rows = if let Some(work_id) = body.work_id {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {WORK_COLUMNS} FROM read_works WHERE id = ?1"
        )))
        .bind(work_id)
        .fetch_all(state.db.library())
        .await?
    } else if let Some(library_id) = body.library_id {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {WORK_COLUMNS} FROM read_works WHERE library_id = ?1 ORDER BY id ASC LIMIT ?2"
        )))
        .bind(library_id)
        .bind(fetch_limit)
        .fetch_all(state.db.library())
        .await?
    } else {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {WORK_COLUMNS} FROM read_works WHERE library_id IS NOT NULL ORDER BY id ASC LIMIT ?1"
        )))
        .bind(fetch_limit)
        .fetch_all(state.db.library())
        .await?
    };
    let mut works: Vec<ReadWorkRow> = Vec::new();
    for row in &rows {
        let work = work_from_row(row)?;
        if work.library_id.is_none()
            || is_locked(&work)
            || (!body.rematch && has_external_metadata(&work))
        {
            continue;
        }
        let configs = provider_configs_for(&settings, work.work_kind(), None);
        if !configs.iter().any(|config| config.enabled) {
            continue;
        }
        works.push(work);
        if works.len() >= limit as usize {
            break;
        }
    }
    if works.is_empty() {
        return Err(AppError::conflict("no eligible works to auto-match"));
    }
    let job_id = format!("metadata-match-{}", uuid::Uuid::now_v7());
    let mut job = new_job(&job_id, "metadata_match", "Metadata auto-match");
    job.pct = Some(0);
    job.message = Some(format!("matching {} work(s)", works.len()));
    state.jobs.upsert_job(&state.events, job);
    let selected = works.len();
    let state_clone = Arc::clone(&state);
    let job_id_clone = job_id.clone();
    let actor = auth.account.id;
    tokio::spawn(async move {
        run_match_job(state_clone, job_id_clone, actor, works).await;
    });
    if let Err(err) = log_activity(
        &state.db,
        "metadata.auto_match",
        "info",
        &format!("started metadata auto-match for {selected} work(s) (job {job_id})"),
        Some(auth.account.id),
        body.library_id,
    )
    .await
    {
        tracing::warn!(error = %err, "activity log write failed");
    }
    Ok(Json(MetadataMatchAccepted {
        job_id,
        works: u32::try_from(selected).unwrap_or(u32::MAX),
    }))
}

/// Trigger a post-scan Read metadata auto-match sweep for newly added works in
/// `library_id`. Returns `Ok(None)` when no eligible unmatched works exist or
/// no metadata providers are enabled for their kind.
pub async fn trigger_read_library_auto_match(
    state: Arc<AppState>,
    library_id: i64,
    limit: u32,
    actor: Option<i64>,
) -> AppResult<Option<MetadataMatchAccepted>> {
    let settings = load_settings(&state.db, &state.config).await?;
    if !settings
        .metadata_providers
        .iter()
        .any(|provider| provider.enabled)
    {
        return Ok(None);
    }
    let capped = limit.clamp(1, 100);
    let fetch_limit = i64::from(capped.saturating_mul(3).min(300));
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {WORK_COLUMNS} FROM read_works WHERE library_id = ?1 ORDER BY id DESC LIMIT ?2"
    )))
    .bind(library_id)
    .bind(fetch_limit)
    .fetch_all(state.db.library())
    .await?;
    let mut works: Vec<ReadWorkRow> = Vec::new();
    for row in &rows {
        let work = work_from_row(row)?;
        if work.library_id.is_none() || is_locked(&work) || has_external_metadata(&work) {
            continue;
        }
        let configs = provider_configs_for(&settings, work.work_kind(), None);
        if !configs.iter().any(|config| config.enabled) {
            continue;
        }
        works.push(work);
        if works.len() >= capped as usize {
            break;
        }
    }
    if works.is_empty() {
        return Ok(None);
    }
    let job_id = format!("metadata-match-{}", uuid::Uuid::now_v7());
    let selected = works.len();
    let mut job = new_job(&job_id, "metadata_match", "Metadata auto-match");
    job.pct = Some(0);
    job.message = Some(format!("matching {selected} new work(s)"));
    state.jobs.upsert_job(&state.events, job);
    let state_clone = Arc::clone(&state);
    let job_id_clone = job_id.clone();
    let actor_id = actor.unwrap_or(0);
    tokio::spawn(async move {
        run_match_job(state_clone, job_id_clone, actor_id, works).await;
    });
    if let Err(err) = log_activity(
        &state.db,
        "metadata.auto_match",
        "info",
        &format!("started post-scan metadata auto-match for {selected} work(s) (job {job_id})"),
        actor,
        Some(library_id),
    )
    .await
    {
        tracing::warn!(error = %err, "activity log write failed");
    }
    Ok(Some(MetadataMatchAccepted {
        job_id,
        works: u32::try_from(selected).unwrap_or(u32::MAX),
    }))
}

fn publish_match_job(
    state: &Arc<AppState>,
    job_id: &str,
    pct: u32,
    message: String,
    done: bool,
    status: JobStatus,
) {
    let mut job = state
        .jobs
        .job(job_id)
        .unwrap_or_else(|| new_job(job_id, "metadata_match", "Metadata auto-match"));
    job.status = status;
    job.pct = Some(pct.min(100));
    job.message = Some(message);
    job.done = done;
    if done {
        job.finished_at = Some(now_ms());
    }
    state.jobs.upsert_job(&state.events, job);
}

/// Provider consensus: when several providers return the exact same
/// normalized title with the same top score, the match is unambiguous (the
/// runner-up margin only matters for *different* titles).
fn decide(ranked: &[vundabar_types::IdentifyCandidate]) -> MatchDecision {
    let evaluation = evaluate_scored(ranked, MatchThresholds::default());
    if evaluation.decision != MatchDecision::Ambiguous {
        return evaluation.decision;
    }
    let Some(best_index) = evaluation.best_index else {
        return MatchDecision::Ambiguous;
    };
    let best = &ranked[best_index];
    if best.score < MatchThresholds::default().accept {
        return MatchDecision::Ambiguous;
    }
    let best_norm = matcher::normalize_title(&best.title);
    let best_provider = best.provider;
    let consensus = ranked.iter().enumerate().all(|(index, candidate)| {
        index == best_index
            || matcher::normalize_title(&candidate.title) == best_norm
            || candidate.score < best.score - MatchThresholds::default().ambiguity_margin
    });
    // A same-title candidate from the same provider is a duplicate; across
    // providers it is a consensus, but a different provider returning the same
    // title as e.g. a manga adaptation was already filtered by kind alignment
    // or scored lower by the kind penalty.
    if consensus
        && ranked
            .iter()
            .enumerate()
            .filter(|(index, candidate)| {
                *index == best_index
                    || (matcher::normalize_title(&candidate.title) == best_norm
                        && candidate.score >= best.score - 1e-6)
            })
            .all(|(index, candidate)| index == best_index || candidate.provider != best_provider)
    {
        MatchDecision::AutoAccept
    } else {
        MatchDecision::Ambiguous
    }
}

async fn run_match_job(state: Arc<AppState>, job_id: String, actor: i64, works: Vec<ReadWorkRow>) {
    let total = u32::try_from(works.len()).unwrap_or(u32::MAX).max(1);
    let mut matched = 0u32;
    let mut skipped = 0u32;
    let mut failed = 0u32;
    for (index, work) in works.iter().enumerate() {
        if state.jobs.is_cancelled(&job_id) {
            publish_match_job(
                &state,
                &job_id,
                100,
                format!("cancelled after {index} work(s)"),
                true,
                JobStatus::Cancelled,
            );
            return;
        }
        let pct = u32::try_from(index).unwrap_or(0) * 100 / total;
        publish_match_job(
            &state,
            &job_id,
            pct,
            format!("matching work #{} ({} matched)", work.id, matched),
            false,
            JobStatus::Running,
        );
        let outcome = auto_match_one(&state, actor, work).await;
        match outcome {
            Ok(AutoOutcome::Matched) => matched += 1,
            Ok(AutoOutcome::Skipped) => skipped += 1,
            Err(err) => {
                failed += 1;
                tracing::warn!(work_id = work.id, error = %err, "auto-match failed for work");
            }
        }
    }
    let message = format!("matched {matched}, skipped {skipped}, failed {failed}");
    publish_match_job(
        &state,
        &job_id,
        100,
        message.clone(),
        true,
        JobStatus::Completed,
    );
    if let Err(err) = log_activity(
        &state.db,
        "metadata.auto_match",
        "info",
        &format!("auto-match job {job_id} finished: {message}"),
        Some(actor),
        None,
    )
    .await
    {
        tracing::warn!(error = %err, "activity log write failed");
    }
}

enum AutoOutcome {
    Matched,
    Skipped,
}

async fn auto_match_one(
    state: &Arc<AppState>,
    actor: i64,
    work: &ReadWorkRow,
) -> AppResult<AutoOutcome> {
    let settings = load_settings(&state.db, &state.config).await?;
    let series_title = series_title_for_work(state, work).await?;
    let plan = plan_query(None, work, series_title.as_deref());
    let run = run_identify(state, &settings, work, &plan, 10).await?;
    if !run.providers_enabled || run.candidates.is_empty() {
        return Ok(AutoOutcome::Skipped);
    }
    let ranked = run.candidates;
    if decide(&ranked) != MatchDecision::AutoAccept {
        return Ok(AutoOutcome::Skipped);
    }
    let Some(best) = ranked.iter().max_by(|left, right| {
        left.score
            .partial_cmp(&right.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    }) else {
        return Ok(AutoOutcome::Skipped);
    };
    let work_has_author = work
        .author
        .as_deref()
        .map(str::trim)
        .is_some_and(|author| !author.is_empty());
    let request = ApplyIdentifyRequest {
        provider: best.provider,
        provider_id: best.provider_id.clone(),
        // Never overwrite the work title during an unattended sweep; the
        // matched candidate title is recorded in `auto_matched_title`.
        title: Some(work.title.clone()),
        overview: if work.overview.is_none() {
            best.overview.clone()
        } else {
            None
        },
        year: if work.year.is_none() { best.year } else { None },
        cover_url: best.cover_url.clone(),
        tags: None,
        authors: if work_has_author || best.authors.is_empty() {
            None
        } else {
            Some(best.authors.clone())
        },
        apply_immediately: false,
    };
    let item_id = enqueue_candidate(&state.db, work.id, &request).await?;
    apply_review_item(state, actor, item_id).await?;
    mark_auto_matched(&state.db, work.id, best, &plan.display_query).await?;
    Ok(AutoOutcome::Matched)
}

/// Record auto-match provenance in `metadata_json` (preserving every other
/// key including external metadata/locks written by approval).
async fn mark_auto_matched(
    db: &crate::db::Db,
    work_id: i64,
    candidate: &vundabar_types::IdentifyCandidate,
    query: &str,
) -> AppResult<()> {
    let raw: Option<String> =
        sqlx::query_scalar("SELECT metadata_json FROM read_works WHERE id = ?1")
            .bind(work_id)
            .fetch_optional(db.library())
            .await?;
    let mut map = metadata_map(raw.as_deref());
    map.insert("auto_matched".to_owned(), Value::Bool(true));
    map.insert(
        "auto_matched_provider".to_owned(),
        json!(candidate.provider.as_str()),
    );
    map.insert(
        "auto_matched_provider_id".to_owned(),
        json!(candidate.provider_id),
    );
    map.insert("auto_matched_score".to_owned(), json!(candidate.score));
    map.insert("auto_matched_title".to_owned(), json!(candidate.title));
    map.insert("auto_matched_query".to_owned(), json!(query));
    let metadata_json = serde_json::to_string(&Value::Object(map))
        .map_err(|_| AppError::internal("failed to serialize work metadata"))?;
    sqlx::query("UPDATE read_works SET metadata_json = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(&metadata_json)
        .bind(now_ms())
        .bind(work_id)
        .execute(db.library())
        .await?;
    db.bump_write_epoch();
    Ok(())
}
