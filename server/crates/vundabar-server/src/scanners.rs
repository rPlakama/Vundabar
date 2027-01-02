//! Scan coordinator shared by the Admin API and the scheduled-task runner.
//!
//! [`spawn_library_scan`] registers a `ScanProgressDto` in the job registry,
//! publishes it over SSE, then runs the space-specific scanner
//! (`watch::scanner::run_scan` or `read::scanner::run_scan`) on a Tokio task.
//! On completion it records the terminal phase, emits `LibraryUpdated`,
//! bumps `library_rev` (search index invalidation) and writes an activity log
//! entry. Cancellation is polled by the scanner via
//! `state.jobs.is_scan_cancelled(scan_id)`.

use std::sync::{Arc, OnceLock};

use tokio::sync::Semaphore;
use vundabar_types::MediaSpace;
use vundabar_types::admin::ScanProgressDto;
use vundabar_types::events::{ScanPhase, SseEvent};

use crate::activity::log_activity;
use crate::auth::acl::LibraryRow;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::jobs::JobRegistry;
use crate::state::AppState;

/// True when a library's `options.auto_match_metadata` flag is enabled.
#[must_use]
pub fn library_auto_match_enabled(options: &serde_json::Value) -> bool {
    options
        .get("auto_match_metadata")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// Global cap on concurrent library scans so multi-library bursts cannot stack
/// multiple probe/index/artwork memory spikes simultaneously.
fn scan_semaphore() -> &'static Semaphore {
    static SEM: OnceLock<Semaphore> = OnceLock::new();
    SEM.get_or_init(|| Semaphore::new(2))
}

/// Start a background scan for one library. Returns the initial snapshot
/// (`phase: queued`) immediately; progress arrives over SSE and via
/// `state.jobs`.
pub fn spawn_library_scan(
    state: &Arc<AppState>,
    library: &LibraryRow,
    trigger: &str,
) -> AppResult<ScanProgressDto> {
    if state.jobs.scan_running_for(library.id) {
        return Err(AppError::conflict(
            "a scan is already running for this library",
        ));
    }
    let scan_id = JobRegistry::new_scan_id();
    let progress = ScanProgressDto {
        scan_id: scan_id.clone(),
        library_id: library.id,
        library_name: library.name.clone(),
        space: library.space,
        phase: ScanPhase::Queued,
        files_total: 0,
        files_done: 0,
        items_created: 0,
        items_updated: 0,
        items_skipped: 0,
        errors: 0,
        done: false,
        started_at: now_ms(),
        finished_at: None,
        cancelled: false,
        error: None,
    };
    state.jobs.upsert_scan(&state.events, progress.clone());

    let task_state = Arc::clone(state);
    let task_library = library.clone();
    let task_scan_id = scan_id.clone();
    let trigger_owned = trigger.to_owned();
    tokio::spawn(async move {
        let _permit = scan_semaphore().acquire().await;
        let _ = log_activity(
            &task_state.db,
            "scan.started",
            "info",
            &format!("scan of '{}' started ({trigger_owned})", task_library.name),
            None,
            Some(task_library.id),
        )
        .await;

        let result = match task_library.space {
            MediaSpace::Watch => {
                Box::pin(crate::watch::scanner::run_scan(
                    &task_state,
                    &task_library,
                    &task_scan_id,
                ))
                .await
            }
            MediaSpace::Read => {
                Box::pin(crate::read::scanner::run_scan(
                    &task_state,
                    &task_library,
                    &task_scan_id,
                ))
                .await
            }
            MediaSpace::Listen => {
                Box::pin(crate::listen::scanner::run_scan(
                    &task_state,
                    &task_library,
                    &task_scan_id,
                ))
                .await
            }
        };

        let cancelled = task_state.jobs.is_scan_cancelled(&task_scan_id);
        let phase = match &result {
            Ok(()) if cancelled => ScanPhase::Cancelled,
            Ok(()) => ScanPhase::Completed,
            Err(_) if cancelled => ScanPhase::Cancelled,
            Err(_) => ScanPhase::Failed,
        };
        let mut snapshot = task_state
            .jobs
            .scan(&task_scan_id)
            .unwrap_or(ScanProgressDto {
                scan_id: task_scan_id.clone(),
                library_id: task_library.id,
                library_name: task_library.name.clone(),
                space: task_library.space,
                phase: ScanPhase::Queued,
                files_total: 0,
                files_done: 0,
                items_created: 0,
                items_updated: 0,
                items_skipped: 0,
                errors: 0,
                done: false,
                started_at: now_ms(),
                finished_at: None,
                cancelled: false,
                error: None,
            });
        snapshot.done = true;
        snapshot.phase = phase;
        snapshot.finished_at = Some(now_ms());
        snapshot.cancelled = cancelled;
        if let Err(err) = &result {
            snapshot.errors = snapshot.errors.saturating_add(1);
            snapshot.error = Some(err.to_string());
        }
        task_state
            .jobs
            .upsert_scan(&task_state.events, snapshot.clone());
        task_state.events.publish(SseEvent::LibraryUpdated {
            library_id: snapshot.library_id,
            space: snapshot.space,
        });
        if matches!(phase, ScanPhase::Completed) {
            let _ = task_state.db.bump_meta_counter("library_rev").await;
            let _ = task_state.db.bump_meta_counter("search_rev").await;
        }
        let (level, message) = match phase {
            ScanPhase::Completed => (
                "info",
                format!(
                    "scan of '{}' completed: {} created, {} updated, {} skipped, {} error(s)",
                    task_library.name,
                    snapshot.items_created,
                    snapshot.items_updated,
                    snapshot.items_skipped,
                    snapshot.errors
                ),
            ),
            ScanPhase::Cancelled => ("warn", format!("scan of '{}' cancelled", task_library.name)),
            _ => (
                "error",
                format!(
                    "scan of '{}' failed: {}",
                    task_library.name,
                    snapshot
                        .error
                        .clone()
                        .unwrap_or_else(|| "unknown error".to_owned())
                ),
            ),
        };
        let _ = log_activity(
            &task_state.db,
            "scan.finished",
            level,
            &message,
            None,
            Some(task_library.id),
        )
        .await;

        // Post-scan metadata auto-match: when the library has
        // `options.auto_match_metadata = true` and this scan added new entries,
        // automatically enqueue a metadata match sweep for the newly added items.
        if matches!(phase, ScanPhase::Completed)
            && snapshot.items_created > 0
            && library_auto_match_enabled(&task_library.options)
        {
            maybe_trigger_post_scan_auto_match(
                Arc::clone(&task_state),
                &task_library,
                snapshot.items_created,
            )
            .await;
        }
    });

    Ok(progress)
}

async fn maybe_trigger_post_scan_auto_match(
    state: Arc<AppState>,
    library: &LibraryRow,
    items_created: u64,
) {
    let settings = match crate::settings::load_settings(&state.db, &state.config).await {
        Ok(s) => s,
        Err(err) => {
            tracing::warn!(library = %library.name, error = %err, "post-scan auto-match: failed to load settings");
            return;
        }
    };
    if !settings.metadata_providers.iter().any(|p| p.enabled) {
        return;
    }
    let limit = u32::try_from(items_created).unwrap_or(100).clamp(1, 100);
    let result = match library.space {
        MediaSpace::Watch => {
            crate::watch::metadata_api::trigger_watch_library_auto_match(
                state,
                library.id,
                library.kind.as_str(),
                limit,
                None,
            )
            .await
        }
        MediaSpace::Read => {
            crate::read::metadata_review::trigger_read_library_auto_match(
                state, library.id, limit, None,
            )
            .await
        }
        MediaSpace::Listen => {
            crate::listen::metadata_api::trigger_listen_library_auto_match(
                state, library.id, false, limit, None,
            )
            .await
        }
    };
    match result {
        Ok(Some(accepted)) => {
            tracing::info!(
                library = %library.name,
                job_id = %accepted.job_id,
                count = accepted.works,
                "post-scan metadata auto-match queued for newly scanned additions"
            );
        }
        Ok(None) => {}
        Err(err) => {
            tracing::warn!(
                library = %library.name,
                error = %err,
                "post-scan metadata auto-match failed to enqueue"
            );
        }
    }
}

/// Cancel a scan by id; returns true if it was running.
#[must_use]
pub fn cancel_scan(state: &AppState, scan_id: &str) -> bool {
    state.jobs.cancel_scan(scan_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn library_auto_match_enabled_reads_option_flag() {
        assert!(library_auto_match_enabled(
            &serde_json::json!({ "auto_match_metadata": true })
        ));
        assert!(!library_auto_match_enabled(
            &serde_json::json!({ "auto_match_metadata": false })
        ));
        assert!(!library_auto_match_enabled(&serde_json::json!({})));
        assert!(!library_auto_match_enabled(&serde_json::Value::Null));
    }

    #[tokio::test]
    async fn scan_on_missing_library_fails_gracefully_and_reports_terminal_phase() {
        let root = std::env::temp_dir().join(format!(
            "vundabar-scanners-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::create_dir_all(&root);
        let Ok(config) = Config::for_test_root(&root) else {
            return;
        };
        let Ok(state) =
            crate::build_state(config, &crate::startup_trace::StartupTrace::new(false)).await
        else {
            return;
        };
        // Library row whose root disappears after registration.
        let lib_root = root.join("vanished");
        let _ = std::fs::create_dir_all(&lib_root);
        let _ = state.db.library().acquire().await.map(|_| ());
        let now = now_ms();
        let inserted = sqlx::query(
            "INSERT INTO libraries (name, space, kind, root_path, options_json, declarative, created_at) VALUES ('Vanished', 'watch', 'films', ?1, '{}', 0, ?2)",
        )
        .bind(lib_root.to_string_lossy().to_string())
        .bind(now)
        .execute(state.db.library())
        .await;
        let library_id = match inserted {
            Ok(done) => done.last_insert_rowid(),
            Err(_) => return,
        };
        let library = match crate::auth::acl::get_library(&state.db, library_id).await {
            Ok(library) => library,
            Err(_) => return,
        };
        let _ = std::fs::remove_dir_all(&lib_root);
        let scan = spawn_library_scan(&state, &library, "test");
        assert!(scan.is_ok(), "spawn: {:?}", scan.err());
        let scan_id = match scan {
            Ok(scan) => scan.scan_id,
            Err(_) => return,
        };
        // Wait for the background task to reach a terminal phase.
        let mut terminal = None;
        for _ in 0..100 {
            if let Some(snapshot) = state.jobs.scan(&scan_id)
                && snapshot.done
            {
                terminal = Some(snapshot);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let snapshot = terminal.expect("scan did not finish in time");
        assert!(snapshot.done);
        assert!(
            matches!(
                snapshot.phase,
                ScanPhase::Failed | ScanPhase::Completed | ScanPhase::Cancelled
            ),
            "unexpected phase: {:?}",
            snapshot.phase
        );
        state.db.shutdown().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
