//! Background execution for scheduled-task runs.
//!
//! [`run_task`] is spawned by `admin::tasks::trigger_task` for both manual
//! triggers and the scheduler. It executes the task kind, publishes
//! `JobProgress` snapshots (`job_id = "task-<run_id>"`), finalizes the
//! `task_runs` row and updates `scheduled_tasks.last_*` / `next_run_at`, and
//! records a `task.finished` activity entry.
//!
//! Task kinds:
//! * `library_scan` — spawn scans for every library (skipping ones already
//!   running), poll until all finish, then complete/fail/cancel;
//! * `trickplay` — for each library with `options.trickplay_enabled == true`,
//!   queue trickplay jobs via `watch::trickplay::spawn_library_jobs` and complete;
//! * `cache_cleanup` — remove stale transcode session dirs (all contents older
//!   than 1h), old backups beyond `settings.backup_retention`, and stale
//!   trickplay caches whose media file no longer exists.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use vundabar_types::ErrorCode;
use vundabar_types::admin::{JobProgressDto, ScheduledTaskDto};
use vundabar_types::events::{JobStatus, ScanPhase};

use crate::activity::log_activity;
use crate::auth::acl::list_library_rows;
use crate::db::now_ms;
use crate::state::AppState;

#[path = "task_worker_lru.rs"]
mod task_worker_lru;

use super::schedule::{self, ScheduleMode, SystemLocalTz, TaskSchedule};

/// Poll period while waiting for background scans to finish.
const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Upper bound for waiting on a `library_scan` run (24h) so a wedged scanner
/// cannot keep a run "running" forever.
const MAX_SCAN_WAIT_SECS: u64 = 24 * 3600;
/// Transcode session directories whose files are all older than this are stale.
const STALE_TRANSCODE_SECS: i64 = 3600;
/// Maximum length of a persisted run message.
const MAX_MESSAGE_CHARS: usize = 500;

/// Terminal status of one task execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunStatus {
    Completed,
    Failed,
    Cancelled,
}

impl RunStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    fn job_status(self) -> JobStatus {
        match self {
            Self::Completed => JobStatus::Completed,
            Self::Failed => JobStatus::Failed,
            Self::Cancelled => JobStatus::Cancelled,
        }
    }

    fn from_db(raw: &str) -> Self {
        match raw {
            "completed" => Self::Completed,
            "cancelled" => Self::Cancelled,
            _ => Self::Failed,
        }
    }

    fn level(self) -> &'static str {
        match self {
            Self::Completed => "info",
            Self::Failed => "error",
            Self::Cancelled => "warn",
        }
    }
}

fn truncate(message: String) -> String {
    if message.chars().count() <= MAX_MESSAGE_CHARS {
        return message;
    }
    let mut out: String = message.chars().take(MAX_MESSAGE_CHARS - 1).collect();
    out.push('…');
    out
}

fn mtime_ms(meta: &std::fs::Metadata) -> Option<i64> {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|dur| i64::try_from(dur.as_millis()).unwrap_or(i64::MAX))
}

/// Publish a `JobProgress` snapshot (SSE + overview), preserving `started_at`.
fn publish_job(
    state: &Arc<AppState>,
    job_id: &str,
    task: &ScheduledTaskDto,
    status: JobStatus,
    pct: Option<u32>,
    message: Option<String>,
    done: bool,
) {
    let now = now_ms();
    let started_at = state
        .jobs
        .job(job_id)
        .map(|job| job.started_at)
        .unwrap_or(now);
    state.jobs.upsert_job(
        &state.events,
        JobProgressDto {
            job_id: job_id.to_owned(),
            kind: task.kind.clone(),
            label: task.name.clone(),
            status,
            pct,
            message,
            done,
            started_at,
            finished_at: if done { Some(now) } else { None },
        },
    );
}

/// Entry point spawned by `trigger_task`.
pub(crate) async fn run_task(
    state: Arc<AppState>,
    task: ScheduledTaskDto,
    run_id: i64,
    job_id: String,
) {
    let (status, message) = match task.kind.as_str() {
        "library_scan" => run_library_scan(&state, &task, &job_id).await,
        "trickplay" => run_trickplay(&state, &task, &job_id).await,
        "cache_cleanup" => run_cache_cleanup(&state, &task, &job_id).await,
        other => (RunStatus::Failed, format!("unknown task kind '{other}'")),
    };
    finalize_run(&state, &task, run_id, &job_id, status, message).await;
}

/// Persist the terminal state of a run, publish the terminal job snapshot,
/// update the task row (next run when enabled) and log the activity entry.
/// Honours a status already persisted by `cancel_task` (it never overwrites a
/// cancelled row).
async fn finalize_run(
    state: &Arc<AppState>,
    task: &ScheduledTaskDto,
    run_id: i64,
    job_id: &str,
    status: RunStatus,
    message: String,
) {
    let now = now_ms();
    let message = truncate(message);
    let existing: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT status, message FROM task_runs WHERE id = ?1")
            .bind(run_id)
            .fetch_optional(state.db.library())
            .await
            .unwrap_or(None);
    // If the row was already finalized (e.g. cancelled by an admin), keep the
    // persisted status/message as the source of truth.
    let (mut final_status, mut final_message) = match existing {
        Some((status_raw, existing_message)) if is_terminal_status(&status_raw) => (
            RunStatus::from_db(&status_raw),
            existing_message.unwrap_or(message),
        ),
        _ => (status, message),
    };

    // Refresh the task row FIRST: observers poll `task_runs` for a terminal
    // status and then read `scheduled_tasks`; writing `last_status` only after
    // the run row is terminal exposes a brief "completed run, running task"
    // window (and made `admin_task_runs` flaky under load).
    update_task_row(state, task, final_status, &final_message, now).await;

    let updated = sqlx::query(
        "UPDATE task_runs SET status = ?1, message = ?2, finished_at = ?3
         WHERE id = ?4 AND status IN ('queued', 'running')",
    )
    .bind(final_status.as_str())
    .bind(&final_message)
    .bind(now)
    .bind(run_id)
    .execute(state.db.library())
    .await;
    let updated_rows = updated.map(|done| done.rows_affected()).unwrap_or(0);

    if updated_rows == 0 {
        // `cancel_task` may have finalized the row between our read and write;
        // adopt its persisted status and keep the task row in sync.
        let existing: Option<(String, Option<String>)> =
            sqlx::query_as("SELECT status, message FROM task_runs WHERE id = ?1")
                .bind(run_id)
                .fetch_optional(state.db.library())
                .await
                .unwrap_or(None);
        if let Some((status_raw, existing_message)) = existing
            && is_terminal_status(&status_raw)
        {
            let adopted_status = RunStatus::from_db(&status_raw);
            let adopted_message = existing_message.unwrap_or_else(|| final_message.clone());
            if adopted_status != final_status || adopted_message != final_message {
                final_status = adopted_status;
                final_message = adopted_message;
                update_task_row(state, task, final_status, &final_message, now).await;
            }
        }
    }

    publish_job(
        state,
        job_id,
        task,
        final_status.job_status(),
        Some(100),
        Some(final_message.clone()),
        true,
    );
    state.db.bump_write_epoch();
    let _ = log_activity(
        &state.db,
        "task.finished",
        final_status.level(),
        &format!(
            "task '{}' {}: {}",
            task.name,
            final_status.as_str(),
            final_message
        ),
        None,
        None,
    )
    .await;
}

/// Whether a `task_runs.status` value is terminal.
fn is_terminal_status(raw: &str) -> bool {
    matches!(raw, "completed" | "failed" | "cancelled")
}

/// Refresh `scheduled_tasks.last_*` / `next_run_at` for a finished run.
///
/// Computes `next_run_at` via the task's configured schedule (interval or
/// wall-clock) when still enabled, else `None` (disabled tasks are not
/// rescheduled).
async fn update_task_row(
    state: &Arc<AppState>,
    task: &ScheduledTaskDto,
    status: RunStatus,
    message: &str,
    now: i64,
) {
    type ScheduleRow = (i64, i64, String, i64, i64, i64, Option<String>);
    let current: Option<ScheduleRow> = sqlx::query_as(
        "SELECT enabled, interval_secs, schedule_mode, day_of_week, hour, minute, anchor_date
         FROM scheduled_tasks WHERE id = ?1",
    )
    .bind(task.id)
    .fetch_optional(state.db.library())
    .await
    .unwrap_or(None);
    let Some((enabled, interval_secs, mode_raw, day_raw, hour_raw, minute_raw, anchor_date)) =
        current
    else {
        return;
    };
    let spec = TaskSchedule {
        enabled: enabled != 0,
        mode: ScheduleMode::parse(&mode_raw).unwrap_or(ScheduleMode::Interval),
        interval_secs,
        day_of_week: u8::try_from(day_raw.clamp(1, 7)).unwrap_or(7),
        hour: u8::try_from(hour_raw.clamp(0, 23)).unwrap_or(3),
        minute: u8::try_from(minute_raw.clamp(0, 59)).unwrap_or(0),
        anchor_date,
    };
    let next_run_at = schedule::next_run_ms(&spec, now, &SystemLocalTz);
    let _ = sqlx::query(
        "UPDATE scheduled_tasks
         SET last_status = ?1, last_message = ?2, next_run_at = ?3, updated_at = ?4
         WHERE id = ?5",
    )
    .bind(status.as_str())
    .bind(message)
    .bind(next_run_at)
    .bind(now)
    .bind(task.id)
    .execute(state.db.library())
    .await;
}

/// `library_scan`: scan every library opted into auto-scan, poll to completion.
async fn run_library_scan(
    state: &Arc<AppState>,
    task: &ScheduledTaskDto,
    job_id: &str,
) -> (RunStatus, String) {
    let libraries = match list_library_rows(&state.db, None).await {
        Ok(libraries) => libraries,
        Err(err) => {
            return (
                RunStatus::Failed,
                format!("could not list libraries: {err}"),
            );
        }
    };
    if libraries.is_empty() {
        return (
            RunStatus::Completed,
            "no libraries configured to scan".to_owned(),
        );
    }

    let mut eligible = Vec::with_capacity(libraries.len());
    let mut opted_out: usize = 0;
    for library in libraries {
        let auto_scan = library
            .options
            .get("auto_scan")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if auto_scan {
            eligible.push(library);
        } else {
            opted_out += 1;
        }
    }
    if eligible.is_empty() {
        return (
            RunStatus::Completed,
            format!("all {opted_out} library(ies) opted out of auto-scan"),
        );
    }

    let mut scan_ids: Vec<String> = Vec::new();
    let mut spawn_errors: Vec<String> = Vec::new();
    let mut already_running: usize = 0;
    for library in &eligible {
        if state.jobs.scan_running_for(library.id) {
            already_running += 1;
            continue;
        }
        match crate::scanners::spawn_library_scan(state, library, "scheduled") {
            Ok(progress) => scan_ids.push(progress.scan_id),
            Err(err) if err.code == ErrorCode::Conflict => {
                already_running += 1;
            }
            Err(err) => spawn_errors.push(format!("'{}': {}", library.name, err.message)),
        }
    }
    if scan_ids.is_empty() {
        if spawn_errors.is_empty() {
            let suffix = if opted_out > 0 {
                format!(" ({opted_out} opted out)")
            } else {
                String::new()
            };
            return (
                RunStatus::Completed,
                format!(
                    "all {already_running} library scan(s) already running; nothing to do{suffix}"
                ),
            );
        }
        return (
            RunStatus::Failed,
            format!("could not start scans: {}", spawn_errors.join("; ")),
        );
    }

    let total = scan_ids.len();
    let mut last_pct: Option<u32> = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(MAX_SCAN_WAIT_SECS);
    loop {
        if state.jobs.is_cancelled(job_id) {
            for scan_id in &scan_ids {
                let _ = state.jobs.cancel_scan(scan_id);
            }
            return (RunStatus::Cancelled, "cancelled".to_owned());
        }

        let mut done: usize = 0;
        let mut created: u64 = 0;
        let mut updated: u64 = 0;
        let mut skipped_items: u64 = 0;
        let mut item_errors: u64 = 0;
        let mut any_cancelled = false;
        let mut any_failed = false;
        let mut failed_names: Vec<String> = Vec::new();
        let mut all_done = true;
        for scan_id in &scan_ids {
            let Some(scan) = state.jobs.scan(scan_id) else {
                // Snapshot aged out of the registry: treat as finished.
                done += 1;
                continue;
            };
            if !scan.done {
                all_done = false;
                continue;
            }
            done += 1;
            created = created.saturating_add(scan.items_created);
            updated = updated.saturating_add(scan.items_updated);
            skipped_items = skipped_items.saturating_add(scan.items_skipped);
            item_errors = item_errors.saturating_add(scan.errors);
            if scan.phase == ScanPhase::Cancelled || scan.cancelled {
                any_cancelled = true;
            }
            if scan.phase == ScanPhase::Failed {
                any_failed = true;
                failed_names.push(format!("'{}'", scan.library_name));
            }
        }
        let denom = u32::try_from(total.max(1)).unwrap_or(1);
        let pct = u32::try_from(done)
            .unwrap_or(0)
            .saturating_mul(100)
            .checked_div(denom)
            .unwrap_or(0);
        if last_pct != Some(pct) {
            last_pct = Some(pct);
            publish_job(
                state,
                job_id,
                task,
                JobStatus::Running,
                Some(pct),
                Some(format!("{done}/{total} scan(s) finished")),
                false,
            );
        }
        if all_done {
            let mut parts = vec![format!(
                "{done} scan(s) finished: {created} created, {updated} updated, {skipped_items} skipped, {item_errors} error(s)"
            )];
            if already_running > 0 {
                parts.push(format!("{already_running} already running"));
            }
            if opted_out > 0 {
                parts.push(format!("{opted_out} opted out"));
            }
            if !spawn_errors.is_empty() {
                parts.push(format!("spawn errors: {}", spawn_errors.join("; ")));
            }
            let summary = parts.join("; ");
            if any_cancelled {
                return (RunStatus::Cancelled, summary);
            }
            if any_failed || !spawn_errors.is_empty() {
                return (
                    RunStatus::Failed,
                    format!("scan failed for {}: {summary}", failed_names.join(", ")),
                );
            }
            return (RunStatus::Completed, summary);
        }
        if tokio::time::Instant::now() >= deadline {
            for scan_id in &scan_ids {
                let _ = state.jobs.cancel_scan(scan_id);
            }
            return (
                RunStatus::Failed,
                "timed out waiting for scans to finish".to_owned(),
            );
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// `trickplay`: queue trickplay generation for every library that opted in.
async fn run_trickplay(
    state: &Arc<AppState>,
    task: &ScheduledTaskDto,
    job_id: &str,
) -> (RunStatus, String) {
    if state.jobs.is_cancelled(job_id) {
        return (RunStatus::Cancelled, "cancelled".to_owned());
    }
    publish_job(
        state,
        job_id,
        task,
        JobStatus::Running,
        Some(10),
        Some("queueing trickplay jobs".to_owned()),
        false,
    );
    let libraries = match list_library_rows(&state.db, None).await {
        Ok(libraries) => libraries,
        Err(err) => {
            return (
                RunStatus::Failed,
                format!("could not list libraries: {err}"),
            );
        }
    };
    let enabled: Vec<_> = libraries
        .into_iter()
        .filter(|library| {
            library
                .options
                .get("trickplay_enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .collect();
    if enabled.is_empty() {
        return (
            RunStatus::Completed,
            "no libraries with trickplay enabled".to_owned(),
        );
    }
    let mut scheduled: u32 = 0;
    let mut errors: Vec<String> = Vec::new();
    for library in &enabled {
        if state.jobs.is_cancelled(job_id) {
            return (RunStatus::Cancelled, "cancelled".to_owned());
        }
        match crate::watch::trickplay::spawn_library_jobs(state, library).await {
            Ok(count) => scheduled = scheduled.saturating_add(count),
            Err(err) => errors.push(format!("'{}': {}", library.name, err.message)),
        }
    }
    if errors.is_empty() {
        (
            RunStatus::Completed,
            format!(
                "queued {scheduled} trickplay job(s) across {} library(ies)",
                enabled.len()
            ),
        )
    } else {
        (
            RunStatus::Failed,
            format!(
                "trickplay failed for {}; {scheduled} job(s) queued",
                errors.join("; ")
            ),
        )
    }
}

/// Counters reported by `cache_cleanup`.
#[derive(Debug, Default, Clone, Copy)]
struct CleanupCounts {
    transcode_dirs: u64,
    trickplay_dirs: u64,
    trickplay_rows: u64,
    backups: u64,
    subtitle_files: u64,
    font_files: u64,
}

const SUBTITLE_CACHE_BUDGET_BYTES: u64 = 512 * 1024 * 1024;
const FONT_CACHE_BUDGET_BYTES: u64 = 512 * 1024 * 1024;

/// `cache_cleanup`: transcode orphans, old backups and stale trickplay caches.
async fn run_cache_cleanup(
    state: &Arc<AppState>,
    task: &ScheduledTaskDto,
    job_id: &str,
) -> (RunStatus, String) {
    if state.jobs.is_cancelled(job_id) {
        return (RunStatus::Cancelled, "cancelled".to_owned());
    }
    publish_job(
        state,
        job_id,
        task,
        JobStatus::Running,
        Some(10),
        Some("cleaning stale transcode sessions".to_owned()),
        false,
    );
    let transcode_dir: PathBuf = state.config.transcode_dir.clone();
    let transcode_dirs = match tokio::task::spawn_blocking(move || {
        cleanup_transcode_dirs(&transcode_dir, STALE_TRANSCODE_SECS)
    })
    .await
    {
        Ok(count) => count,
        Err(_) => {
            return (
                RunStatus::Failed,
                "transcode cleanup task failed".to_owned(),
            );
        }
    };
    if state.jobs.is_cancelled(job_id) {
        return (RunStatus::Cancelled, "cancelled".to_owned());
    }

    publish_job(
        state,
        job_id,
        task,
        JobStatus::Running,
        Some(45),
        Some("pruning old backups".to_owned()),
        false,
    );
    let retention_days = match crate::settings::load_settings(&state.db, &state.config).await {
        Ok(settings) => settings.backup_retention.clamp(1, 3650),
        Err(_) => 7,
    };
    let backups_dir = super::backup::backups_dir(&state.config);
    let backups = match tokio::task::spawn_blocking(move || {
        super::backup::prune_old_backups(&backups_dir, retention_days, None)
    })
    .await
    {
        Ok(count) => count,
        Err(_) => return (RunStatus::Failed, "backup cleanup task failed".to_owned()),
    };
    if state.jobs.is_cancelled(job_id) {
        return (RunStatus::Cancelled, "cancelled".to_owned());
    }

    publish_job(
        state,
        job_id,
        task,
        JobStatus::Running,
        Some(75),
        Some("cleaning stale trickplay caches".to_owned()),
        false,
    );
    let (trickplay_dirs, trickplay_rows) = cleanup_stale_trickplay(state).await;
    if state.jobs.is_cancelled(job_id) {
        return (RunStatus::Cancelled, "cancelled".to_owned());
    }
    publish_job(
        state,
        job_id,
        task,
        JobStatus::Running,
        Some(90),
        Some("enforcing subtitle and font cache budgets".to_owned()),
        false,
    );
    let sub_dir = state.config.cache_dir.join("subtitles");
    let font_dir = state.config.cache_dir.join("fonts");
    let (subtitle_files, font_files) = match tokio::task::spawn_blocking(move || {
        let subs = task_worker_lru::prune_cache_dir_lru(&sub_dir, SUBTITLE_CACHE_BUDGET_BYTES);
        let fonts = task_worker_lru::prune_cache_dir_lru(&font_dir, FONT_CACHE_BUDGET_BYTES);
        (subs, fonts)
    })
    .await
    {
        Ok(pair) => pair,
        Err(_) => (0, 0),
    };
    let counts = CleanupCounts {
        transcode_dirs,
        trickplay_dirs,
        trickplay_rows,
        backups,
        subtitle_files,
        font_files,
    };
    (
        RunStatus::Completed,
        format!(
            "removed {} stale transcode dir(s), {} stale trickplay dir(s) ({} cache row(s)), {} old backup(s), {} subtitle file(s), {} font file(s)",
            counts.transcode_dirs,
            counts.trickplay_dirs,
            counts.trickplay_rows,
            counts.backups,
            counts.subtitle_files,
            counts.font_files
        ),
    )
}

/// Remove direct subdirectories of `transcode_dir` whose files are all older
/// than `stale_secs`. Empty directories are judged by their own mtime.
fn cleanup_transcode_dirs(transcode_dir: &Path, stale_secs: i64) -> u64 {
    let cutoff = now_ms().saturating_sub(stale_secs.saturating_mul(1000));
    let mut removed = 0u64;
    let Ok(entries) = std::fs::read_dir(transcode_dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let newest = newest_file_mtime_ms(&path).or_else(|| mtime_ms(&meta));
        if newest.is_some_and(|newest| newest < cutoff) && std::fs::remove_dir_all(&path).is_ok() {
            removed = removed.saturating_add(1);
        }
    }
    removed
}

/// Newest mtime (ms) among regular files below `dir`; `None` when it has no files.
fn newest_file_mtime_ms(dir: &Path) -> Option<i64> {
    let mut newest: Option<i64> = None;
    for entry in walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if let Some(ms) = mtime_ms(&meta) {
            newest = Some(newest.map_or(ms, |current| current.max(ms)));
        }
    }
    newest
}

/// Remove `candidate` only when it canonically stays inside `root` and is not
/// `root` itself. Returns true when a directory was removed.
fn remove_dir_within(root: &Path, candidate: &Path) -> bool {
    let Ok(canonical_root) = std::fs::canonicalize(root) else {
        return false;
    };
    let Ok(canonical) = std::fs::canonicalize(candidate) else {
        return false;
    };
    if canonical == canonical_root || !canonical.starts_with(&canonical_root) {
        return false;
    }
    std::fs::remove_dir_all(&canonical).is_ok()
}

/// Remove trickplay cache rows + sprite dirs whose media file no longer exists
/// in `watch_media_files`. Returns `(dirs_removed, rows_removed)`.
async fn cleanup_stale_trickplay(state: &Arc<AppState>) -> (u64, u64) {
    let rows: Vec<(i64, String)> =
        match sqlx::query_as("SELECT media_file_id, sprite_dir FROM trickplay_cache")
            .fetch_all(state.db.media())
            .await
        {
            Ok(rows) => rows,
            Err(_) => return (0, 0),
        };
    let mut dirs_removed = 0u64;
    let mut rows_removed = 0u64;
    for (media_file_id, sprite_dir) in rows {
        let exists: i64 =
            match sqlx::query_scalar("SELECT count(*) FROM watch_media_files WHERE id = ?1")
                .bind(media_file_id)
                .fetch_one(state.db.library())
                .await
            {
                Ok(count) => count,
                Err(_) => continue,
            };
        if exists > 0 {
            continue;
        }
        if !sprite_dir.is_empty() {
            let raw = Path::new(&sprite_dir);
            let candidate = if raw.is_absolute() {
                raw.to_path_buf()
            } else {
                state.config.cache_dir.join(raw)
            };
            if remove_dir_within(&state.config.cache_dir, &candidate) {
                dirs_removed = dirs_removed.saturating_add(1);
            }
        }
        if sqlx::query("DELETE FROM trickplay_cache WHERE media_file_id = ?1")
            .bind(media_file_id)
            .execute(state.db.media())
            .await
            .is_ok()
        {
            rows_removed = rows_removed.saturating_add(1);
        }
    }
    (dirs_removed, rows_removed)
}
