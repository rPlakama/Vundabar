//! Scheduled tasks: listing/patching definitions, manual trigger/cancel, run
//! history and the periodic scheduler.
//!
//! * `GET    /api/v1/admin/tasks`               → `Vec<ScheduledTaskDto>`
//! * `PATCH  /api/v1/admin/tasks/{id}`          → `ScheduledTaskDto`
//! * `POST   /api/v1/admin/tasks/{id}/run`      → `TaskTriggerResponse`
//! * `POST   /api/v1/admin/tasks/{id}/cancel`   → `OkResponse`
//! * `GET    /api/v1/admin/tasks/runs?task_id=&limit=` → `Vec<TaskRunDto>`
//!
//! [`trigger_task`] is shared by the HTTP route and [`spawn_scheduler`]; the
//! background execution lives in [`super::task_worker`]. Task jobs publish
//! `JobProgress` SSE events with `job_id = "task-<run_id>"` (kind = task kind,
//! label = task name), so the Admin UI can correlate `job:progress` with run
//! history.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path as PathParam, State};
use axum::http::HeaderMap;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use sqlx::{Row, SqlitePool};
use vundabar_types::admin::{ScheduledTaskDto, TaskRunDto, TaskTriggerResponse, UpdateTaskRequest};
use vundabar_types::events::JobStatus;
use vundabar_types::{ErrorCode, OkResponse};

use crate::activity::{log_activity, log_admin};
use crate::auth::accounts::account_by_username;
use crate::auth::extractors::AdminUser;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiQuery;
use crate::state::AppState;

use super::OptionalApiJson;
use super::schedule::{self, ScheduleMode, SystemLocalTz, TaskSchedule};

/// Scheduler tick period (~25s as per the implementation contract).
pub const SCHEDULER_TICK_SECS: u64 = 25;
/// Short settle delay before triggering tasks with `run_on_startup = true`.
const STARTUP_SETTLE_SECS: u64 = 5;
/// Minimum task interval (1 minute).
pub const MIN_INTERVAL_SECS: i64 = 60;
/// Maximum task interval (30 days).
pub const MAX_INTERVAL_SECS: i64 = 30 * 24 * 3600;
/// Default number of run-history rows returned.
const DEFAULT_RUNS_LIMIT: i64 = 20;
/// Maximum number of run-history rows returned.
const MAX_RUNS_LIMIT: i64 = 100;
/// Longest task name accepted.
const MAX_NAME_LEN: usize = 64;

const TASK_COLUMNS: &str = "id, name, kind, interval_secs, enabled, last_run_at, next_run_at, last_status, last_message, updated_at, schedule_mode, day_of_week, hour, minute, anchor_date, run_on_startup";
const TASK_RUN_COLUMNS: &str =
    "id, task_id, task_name, kind, status, message, started_at, finished_at, triggered_by";

/// Query parameters for `GET /api/v1/admin/tasks/runs`.
#[derive(Debug, Default, Deserialize)]
pub struct TaskRunsQuery {
    #[serde(default)]
    pub task_id: Option<i64>,
    #[serde(default)]
    pub limit: Option<i64>,
}

/// Build a [`TaskSchedule`] from a [`ScheduledTaskDto`].
pub(crate) fn task_schedule(task: &ScheduledTaskDto) -> TaskSchedule {
    TaskSchedule {
        enabled: task.enabled,
        mode: ScheduleMode::parse(&task.schedule_mode).unwrap_or(ScheduleMode::Interval),
        interval_secs: task.interval_secs,
        day_of_week: task.day_of_week,
        hour: task.hour,
        minute: task.minute,
        anchor_date: task.anchor_date.clone(),
    }
}

/// Decode one `scheduled_tasks` row.
pub(crate) fn task_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<ScheduledTaskDto> {
    let day_raw: i64 = row.try_get("day_of_week")?;
    let hour_raw: i64 = row.try_get("hour")?;
    let minute_raw: i64 = row.try_get("minute")?;
    Ok(ScheduledTaskDto {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        kind: row.try_get("kind")?,
        interval_secs: row.try_get("interval_secs")?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        last_run_at: row.try_get("last_run_at")?,
        next_run_at: row.try_get("next_run_at")?,
        last_status: row.try_get("last_status")?,
        last_message: row.try_get("last_message")?,
        updated_at: row.try_get("updated_at")?,
        schedule_mode: row.try_get("schedule_mode")?,
        day_of_week: u8::try_from(day_raw.clamp(1, 7)).unwrap_or(7),
        hour: u8::try_from(hour_raw.clamp(0, 23)).unwrap_or(3),
        minute: u8::try_from(minute_raw.clamp(0, 59)).unwrap_or(0),
        anchor_date: row.try_get("anchor_date")?,
        run_on_startup: row.try_get::<i64, _>("run_on_startup")? != 0,
        server_timezone: schedule::server_timezone_label(now_ms().div_euclid(1000)),
    })
}

fn task_run_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<TaskRunDto> {
    Ok(TaskRunDto {
        id: row.try_get("id")?,
        task_id: row.try_get("task_id")?,
        task_name: row.try_get("task_name")?,
        kind: row.try_get("kind")?,
        status: row.try_get("status")?,
        message: row.try_get("message")?,
        started_at: row.try_get("started_at")?,
        finished_at: row.try_get("finished_at")?,
        triggered_by: row.try_get("triggered_by")?,
    })
}

/// Load one task definition; 404 when missing.
async fn load_task(pool: &SqlitePool, id: i64) -> AppResult<ScheduledTaskDto> {
    let sql = format!("SELECT {TASK_COLUMNS} FROM scheduled_tasks WHERE id = ?1");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(row) => task_from_row(&row),
        None => Err(AppError::not_found("scheduled task not found")),
    }
}

/// GET /api/v1/admin/tasks
pub async fn list_tasks(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
) -> AppResult<Json<Vec<ScheduledTaskDto>>> {
    let sql = format!("SELECT {TASK_COLUMNS} FROM scheduled_tasks ORDER BY id");
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(state.db.library())
        .await?;
    let tasks = rows
        .iter()
        .map(task_from_row)
        .collect::<AppResult<Vec<_>>>()?;
    Ok(Json(tasks))
}

/// PATCH /api/v1/admin/tasks/{id}
pub async fn patch_task(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    PathParam(id): PathParam<i64>,
    OptionalApiJson(req): OptionalApiJson<UpdateTaskRequest>,
) -> AppResult<Json<ScheduledTaskDto>> {
    auth.require_csrf(&headers)?;
    let current = load_task(state.db.library(), id).await?;
    let now = now_ms();

    let name = match req.name {
        Some(raw) => {
            let trimmed = raw.trim().to_owned();
            if trimmed.is_empty() || trimmed.chars().count() > MAX_NAME_LEN {
                return Err(AppError::validation(format!(
                    "task name must be 1–{MAX_NAME_LEN} characters"
                ))
                .with_details(json!({ "field": "name" })));
            }
            trimmed
        }
        None => current.name.clone(),
    };
    if !name.eq_ignore_ascii_case(&current.name) {
        let taken: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM scheduled_tasks WHERE name = ?1 COLLATE NOCASE AND id != ?2",
        )
        .bind(&name)
        .bind(id)
        .fetch_one(state.db.library())
        .await?;
        if taken > 0 {
            return Err(
                AppError::conflict("a scheduled task with this name already exists")
                    .with_details(json!({ "field": "name", "code": "duplicate_name" })),
            );
        }
    }

    let interval_secs = match req.interval_secs {
        Some(interval) => {
            if !(MIN_INTERVAL_SECS..=MAX_INTERVAL_SECS).contains(&interval) {
                return Err(AppError::validation(format!(
                    "interval_secs must be between {MIN_INTERVAL_SECS} and {MAX_INTERVAL_SECS} seconds"
                ))
                .with_details(json!({
                    "field": "interval_secs",
                    "min": MIN_INTERVAL_SECS,
                    "max": MAX_INTERVAL_SECS,
                })));
            }
            interval
        }
        None => current.interval_secs,
    };

    let schedule_mode = match req.schedule_mode {
        Some(raw) => ScheduleMode::parse(&raw).ok_or_else(|| {
            AppError::validation("schedule_mode must be one of: interval, daily, weekly, biweekly")
                .with_details(json!({ "field": "schedule_mode" }))
        })?,
        None if req.interval_secs.is_some()
            && req.day_of_week.is_none()
            && req.hour.is_none()
            && req.minute.is_none() =>
        {
            ScheduleMode::Interval
        }
        None => ScheduleMode::parse(&current.schedule_mode).unwrap_or(ScheduleMode::Interval),
    };
    let day_of_week = match req.day_of_week {
        Some(day) if (1..=7).contains(&day) => day,
        Some(_) => {
            return Err(AppError::validation(
                "day_of_week must be between 1 (Monday) and 7 (Sunday)",
            )
            .with_details(json!({ "field": "day_of_week", "min": 1, "max": 7 })));
        }
        None => current.day_of_week,
    };
    let hour = match req.hour {
        Some(h) if h <= 23 => h,
        Some(_) => {
            return Err(AppError::validation("hour must be between 0 and 23")
                .with_details(json!({ "field": "hour", "min": 0, "max": 23 })));
        }
        None => current.hour,
    };
    let minute = match req.minute {
        Some(m) if m <= 59 => m,
        Some(_) => {
            return Err(AppError::validation("minute must be between 0 and 59")
                .with_details(json!({ "field": "minute", "min": 0, "max": 59 })));
        }
        None => current.minute,
    };
    let run_on_startup = req.run_on_startup.unwrap_or(current.run_on_startup);

    let enabled = req.enabled.unwrap_or(current.enabled);
    let current_mode =
        ScheduleMode::parse(&current.schedule_mode).unwrap_or(ScheduleMode::Interval);
    let wall_clock_changed = schedule_mode != current_mode
        || day_of_week != current.day_of_week
        || hour != current.hour
        || minute != current.minute;
    let interval_changed = interval_secs != current.interval_secs;

    let anchor_date = if schedule_mode == ScheduleMode::Biweekly {
        if current_mode != ScheduleMode::Biweekly
            || current.anchor_date.is_none()
            || wall_clock_changed
            || (enabled && !current.enabled)
        {
            schedule::compute_anchor_date(
                now.div_euclid(1000),
                day_of_week,
                hour,
                minute,
                &SystemLocalTz,
            )
            .map(schedule::format_date)
        } else {
            current.anchor_date.clone()
        }
    } else {
        None
    };

    let spec = TaskSchedule {
        enabled,
        mode: schedule_mode,
        interval_secs,
        day_of_week,
        hour,
        minute,
        anchor_date: anchor_date.clone(),
    };

    let needs_recompute = current.next_run_at.is_none()
        || !current.enabled
        || wall_clock_changed
        || (schedule_mode == ScheduleMode::Interval && interval_changed);
    let next_run_at: Option<i64> = if !enabled {
        None
    } else if needs_recompute {
        schedule::next_run_ms(&spec, now, &SystemLocalTz)
    } else {
        current.next_run_at
    };

    let result = sqlx::query(
        "UPDATE scheduled_tasks
         SET name = ?1, interval_secs = ?2, enabled = ?3, next_run_at = ?4, updated_at = ?5,
             schedule_mode = ?6, day_of_week = ?7, hour = ?8, minute = ?9,
             anchor_date = ?10, run_on_startup = ?11
         WHERE id = ?12",
    )
    .bind(&name)
    .bind(interval_secs)
    .bind(i64::from(enabled))
    .bind(next_run_at)
    .bind(now)
    .bind(schedule_mode.as_str())
    .bind(i64::from(day_of_week))
    .bind(i64::from(hour))
    .bind(i64::from(minute))
    .bind(&anchor_date)
    .bind(i64::from(run_on_startup))
    .bind(id)
    .execute(state.db.library())
    .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("scheduled task not found"));
    }
    state.db.bump_write_epoch();
    log_admin(
        &state.db,
        "admin.task_updated",
        &format!(
            "scheduled task '{name}' updated (enabled={enabled}, mode={}, startup={run_on_startup})",
            schedule_mode.as_str()
        ),
        &auth.account,
        None,
    )
    .await?;
    Ok(Json(load_task(state.db.library(), id).await?))
}

/// GET /api/v1/admin/tasks/runs?task_id=&limit=
pub async fn list_task_runs(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
    ApiQuery(q): ApiQuery<TaskRunsQuery>,
) -> AppResult<Json<Vec<TaskRunDto>>> {
    let limit = q
        .limit
        .unwrap_or(DEFAULT_RUNS_LIMIT)
        .clamp(1, MAX_RUNS_LIMIT);
    let sql = format!(
        "SELECT {TASK_RUN_COLUMNS} FROM task_runs
         WHERE (?1 IS NULL OR task_id = ?1)
         ORDER BY started_at DESC, id DESC
         LIMIT ?2"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(q.task_id)
        .bind(limit)
        .fetch_all(state.db.library())
        .await?;
    let runs = rows
        .iter()
        .map(task_run_from_row)
        .collect::<AppResult<Vec<_>>>()?;
    Ok(Json(runs))
}

/// Return the active run id for a task, if any. `running` rows left over from a
/// previous process (no in-memory job) are marked failed/interrupted here.
async fn active_run_for_task(state: &AppState, task_id: i64) -> AppResult<Option<i64>> {
    let run_ids: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM task_runs WHERE task_id = ?1 AND status IN ('queued', 'running') ORDER BY id",
    )
    .bind(task_id)
    .fetch_all(state.db.library())
    .await?;
    let mut active: Option<i64> = None;
    for run_id in run_ids {
        let job_id = format!("task-{run_id}");
        match state.jobs.job(&job_id) {
            Some(job) if !job.done => {
                if active.is_none() {
                    active = Some(run_id);
                }
            }
            Some(_) => {
                // Finished/cancelled in memory: the worker or cancel handler is
                // finalizing the row; do not treat it as blocking.
            }
            None => {
                let now = now_ms();
                let _ = sqlx::query(
                    "UPDATE task_runs SET status = 'failed', message = 'interrupted', finished_at = ?1
                     WHERE id = ?2 AND status IN ('queued', 'running')",
                )
                .bind(now)
                .bind(run_id)
                .execute(state.db.library())
                .await;
            }
        }
    }
    Ok(active)
}

/// Trigger one task run and spawn its background worker.
///
/// Shared by `POST /api/v1/admin/tasks/{id}/run` (`triggered_by = Some(username)`)
/// and the scheduler (`triggered_by = None`). Inserts the `task_runs` row,
/// updates the task's `last_*`/`next_run_at`, publishes the initial
/// `JobProgress`, logs the activity entry and returns immediately.
pub async fn trigger_task(
    state: &Arc<AppState>,
    task: &ScheduledTaskDto,
    triggered_by: Option<&str>,
) -> AppResult<TaskTriggerResponse> {
    if let Some(active_run) = active_run_for_task(state, task.id).await? {
        return Err(
            AppError::conflict("task is already running").with_details(json!({
                "reason": "task_running",
                "run_id": active_run,
            })),
        );
    }
    let now = now_ms();
    let run_origin = triggered_by.unwrap_or("scheduler").to_owned();
    let result = sqlx::query(
        "INSERT INTO task_runs (task_id, task_name, kind, status, started_at, triggered_by)
         VALUES (?1, ?2, ?3, 'running', ?4, ?5)",
    )
    .bind(task.id)
    .bind(&task.name)
    .bind(&task.kind)
    .bind(now)
    .bind(&run_origin)
    .execute(state.db.library())
    .await?;
    let run_id = result.last_insert_rowid();
    let job_id = format!("task-{run_id}");

    let next_run_at: Option<i64> = if task.enabled {
        schedule::next_run_ms(&task_schedule(task), now, &SystemLocalTz)
    } else {
        task.next_run_at
    };
    sqlx::query(
        "UPDATE scheduled_tasks
         SET last_run_at = ?1, last_status = 'running', last_message = ?2, next_run_at = ?3, updated_at = ?4
         WHERE id = ?5",
    )
    .bind(now)
    .bind("started")
    .bind(next_run_at)
    .bind(now)
    .bind(task.id)
    .execute(state.db.library())
    .await?;

    let mut job = crate::jobs::new_job(&job_id, &task.kind, &task.name);
    job.message = Some("started".to_owned());
    state.jobs.upsert_job(&state.events, job);
    state.db.bump_write_epoch();

    // Resolve the acting account for manual triggers so the activity feed shows
    // the username; scheduled runs are system-initiated.
    let actor_id: Option<i64> = match triggered_by {
        Some(username) => account_by_username(&state.db, username)
            .await?
            .map(|row| row.dto.id),
        None => None,
    };
    let origin = match triggered_by {
        Some(username) => format!("manual trigger by {username}"),
        None => "scheduled".to_owned(),
    };
    log_activity(
        &state.db,
        "task.started",
        "info",
        &format!("task '{}' started ({origin})", task.name),
        actor_id,
        None,
    )
    .await?;

    tokio::spawn(super::task_worker::run_task(
        Arc::clone(state),
        task.clone(),
        run_id,
        job_id.clone(),
    ));
    Ok(TaskTriggerResponse {
        run_id,
        task_id: task.id,
        job_id,
    })
}

/// POST /api/v1/admin/tasks/{id}/run
pub async fn run_task(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    PathParam(id): PathParam<i64>,
) -> AppResult<Json<TaskTriggerResponse>> {
    auth.require_csrf(&headers)?;
    let task = load_task(state.db.library(), id).await?;
    let response = trigger_task(&state, &task, Some(&auth.account.username)).await?;
    Ok(Json(response))
}

/// POST /api/v1/admin/tasks/{id}/cancel
///
/// Cancels every active run of this task: the task's own job, plus in-flight
/// scans (for `library_scan`) or trickplay jobs (for `trickplay`). Running
/// `task_runs` rows are marked `cancelled` synchronously so the response and run
/// history are immediately consistent; the worker honours the persisted status
/// and will not overwrite it. Returns `{ok:true}` even when nothing was running.
pub async fn cancel_task(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    PathParam(id): PathParam<i64>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    let task = load_task(state.db.library(), id).await?;
    let running: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM task_runs WHERE task_id = ?1 AND status IN ('queued', 'running') ORDER BY id",
    )
    .bind(id)
    .fetch_all(state.db.library())
    .await?;

    let mut jobs_cancelled: u32 = 0;
    for run_id in &running {
        if state.jobs.cancel_job(&format!("task-{run_id}")) {
            jobs_cancelled = jobs_cancelled.saturating_add(1);
        }
    }
    let work_cancelled: u32 = match task.kind.as_str() {
        "library_scan" => state.jobs.cancel_all_scans(),
        "trickplay" => state.jobs.cancel_jobs_with_prefix("trickplay"),
        _ => 0,
    };

    let now = now_ms();
    let mut runs_marked: u64 = 0;
    for run_id in &running {
        let result = sqlx::query(
            "UPDATE task_runs SET status = 'cancelled', message = ?1, finished_at = ?2
             WHERE id = ?3 AND status IN ('queued', 'running')",
        )
        .bind("cancelled by admin")
        .bind(now)
        .bind(run_id)
        .execute(state.db.library())
        .await?;
        runs_marked = runs_marked.saturating_add(result.rows_affected());
    }
    if runs_marked > 0 {
        let next_run_at: Option<i64> = if task.enabled {
            schedule::next_run_ms(&task_schedule(&task), now, &SystemLocalTz)
        } else {
            None
        };
        sqlx::query(
            "UPDATE scheduled_tasks
             SET last_status = 'cancelled', last_message = ?1, next_run_at = ?2, updated_at = ?3
             WHERE id = ?4",
        )
        .bind("cancelled by admin")
        .bind(next_run_at)
        .bind(now)
        .bind(id)
        .execute(state.db.library())
        .await?;
        state.db.bump_write_epoch();
    }
    // Publish a terminal snapshot right away (the worker also publishes one when
    // it wakes, which keeps SSE clients in sync without waiting for the worker).
    for run_id in &running {
        let job_id = format!("task-{run_id}");
        if let Some(mut job) = state.jobs.job(&job_id) {
            job.status = JobStatus::Cancelled;
            job.done = true;
            job.message = Some("cancelled by admin".to_owned());
            job.finished_at.get_or_insert(now);
            state.jobs.upsert_job(&state.events, job);
        }
    }
    log_admin(
        &state.db,
        "admin.task_cancelled",
        &format!(
            "scheduled task '{}' cancel requested ({} run(s) cancelled, {} scan/job(s) cancelled)",
            task.name,
            runs_marked,
            work_cancelled.saturating_add(jobs_cancelled)
        ),
        &auth.account,
        None,
    )
    .await?;
    Ok(Json(OkResponse::ok()))
}

/// One scheduler pass: trigger every enabled task that is due.
async fn scheduler_tick(state: &Arc<AppState>) -> AppResult<()> {
    let now = now_ms();
    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM scheduled_tasks
         WHERE enabled = 1 AND (next_run_at IS NULL OR next_run_at <= ?1)
         ORDER BY id"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(now)
        .fetch_all(state.db.library())
        .await?;
    let due = rows
        .iter()
        .map(task_from_row)
        .collect::<AppResult<Vec<_>>>()?;
    for task in due {
        match trigger_task(state, &task, None).await {
            Ok(response) => {
                tracing::info!(task = %task.name, run_id = response.run_id, "scheduled task triggered");
            }
            Err(err) => {
                tracing::warn!(task = %task.name, error = %err, "scheduled task trigger failed");
                if err.code == ErrorCode::Conflict {
                    // Already running: defer to the next scheduled slot so
                    // the tick stays cheap and does not retry every 25s.
                    let now = now_ms();
                    let next = schedule::next_run_ms(&task_schedule(&task), now, &SystemLocalTz);
                    let _ = sqlx::query(
                        "UPDATE scheduled_tasks SET next_run_at = ?1, updated_at = ?2 WHERE id = ?3",
                    )
                    .bind(next)
                    .bind(now)
                    .bind(task.id)
                    .execute(state.db.library())
                    .await;
                }
            }
        }
    }
    Ok(())
}

/// Startup reconciliation for enabled tasks:
/// * Advances overdue wall-clock (`daily`/`weekly`/`biweekly`) tasks to their
///   next strictly future slot so downtime never causes a surprise I/O burst.
/// * Returns enabled tasks with `run_on_startup = true` so the scheduler can
///   trigger them once after a brief settle delay.
pub async fn reconcile_startup_schedules(
    state: &Arc<AppState>,
) -> AppResult<Vec<ScheduledTaskDto>> {
    let now = now_ms();
    let sql = format!("SELECT {TASK_COLUMNS} FROM scheduled_tasks WHERE enabled = 1 ORDER BY id");
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(state.db.library())
        .await?;
    let tasks = rows
        .iter()
        .map(task_from_row)
        .collect::<AppResult<Vec<_>>>()?;
    let mut startup_tasks = Vec::new();
    for task in tasks {
        let spec = task_schedule(&task);
        if spec.mode.is_wall_clock() && task.next_run_at.is_none_or(|ts| ts <= now) {
            let next = schedule::next_run_ms(&spec, now, &SystemLocalTz);
            sqlx::query(
                "UPDATE scheduled_tasks SET next_run_at = ?1, updated_at = ?2 WHERE id = ?3",
            )
            .bind(next)
            .bind(now)
            .bind(task.id)
            .execute(state.db.library())
            .await?;
            state.db.bump_write_epoch();
        }
        if task.run_on_startup {
            startup_tasks.push(task);
        }
    }
    Ok(startup_tasks)
}

/// Spawn the periodic scheduler loop. Called once from `state.rs`; reconciles
/// wall-clock schedules on startup, triggers any `run_on_startup` tasks after a
/// short settle delay, and then polls every ~25s for due tasks.
pub fn spawn_scheduler(state: Arc<AppState>) {
    tokio::spawn(async move {
        match reconcile_startup_schedules(&state).await {
            Ok(startup_tasks) if !startup_tasks.is_empty() => {
                let startup_state = Arc::clone(&state);
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(STARTUP_SETTLE_SECS)).await;
                    for task in startup_tasks {
                        if let Err(err) = trigger_task(&startup_state, &task, None).await {
                            tracing::warn!(
                                task = %task.name,
                                error = %err,
                                "startup scheduled task trigger failed"
                            );
                        }
                    }
                });
            }
            Ok(_) => {}
            Err(err) => {
                tracing::warn!(error = %err, "startup schedule reconciliation failed");
            }
        }
        let mut ticker = tokio::time::interval(Duration::from_secs(SCHEDULER_TICK_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            if let Err(err) = scheduler_tick(&state).await {
                tracing::warn!(error = %err, "scheduled-task tick failed");
            }
        }
    });
}

/// Admin scheduled-task routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/admin/tasks", get(list_tasks))
        .route("/api/v1/admin/tasks/runs", get(list_task_runs))
        .route("/api/v1/admin/tasks/{id}", patch(patch_task))
        .route("/api/v1/admin/tasks/{id}/run", post(run_task))
        .route("/api/v1/admin/tasks/{id}/cancel", post(cancel_task))
}
