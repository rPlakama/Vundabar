//! Incremental Watch library scanner (W2-S3).
//!
//! The scan coordinator (`crate::scanners::spawn_library_scan`) registers the
//! scan, calls [`run_scan`] and writes the terminal phase + `LibraryUpdated`
//! event; this module only emits per-phase `ScanProgress` snapshots.
//!
//! Phases: `Discovering` → `Probing` (bounded `spawn_blocking` ffprobe fan-out,
//! stat-gate skip for unchanged `(size, mtime)` files) → `Persisting`
//! (series/seasons/items/media files/streams/chapters/attachments/segments/
//! taxonomy) → artwork/palette refresh → `Pruning` (removed files, orphan
//! series/seasons/items, stale artwork/palette/trickplay caches).
//!
//! Safety:
//! * The library root is **read-only**: only `ffprobe`, `ffmpeg` (trickplay,
//!   elsewhere) and plain reads happen against media; caches go to
//!   `config.cache_dir`.
//! * Every `fs_path` is canonical and verified inside the canonical root;
//!   symlinks are ignored by discovery.
//! * **Empty-root guard**: when discovery finds zero media files, or the root
//!   is missing/unreadable, nothing is pruned (a vanished mount can never wipe
//!   a catalog).
//! * Cancellation is polled between probe batches and files; a cancelled scan
//!   returns `Ok(())` and never prunes.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use vundabar_probe::{ProbeOutput, probe_path};
use vundabar_types::MediaSpace;
use vundabar_types::admin::ScanProgressDto;
use vundabar_types::events::ScanPhase;

use crate::auth::acl::LibraryRow;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::scanner_artwork;
use crate::watch::scanner_fs::{
    DiscoveredFile, ExistingFile, discover_root, load_existing, load_item_series,
};
use crate::watch::scanner_persist::persist_probed_file;

/// Default probe concurrency cap: network filesystems (sshfs/SMB/NFS) are
/// latency-bound, so a wide pool keeps many `ffprobe` processes in flight.
const MAX_PROBE_CONCURRENCY: usize = 16;
/// Hard upper bound for `VUNDABAR_PROBE_CONCURRENCY`.
const HARD_PROBE_CONCURRENCY: usize = 64;

/// Effective ffprobe concurrency: `VUNDABAR_PROBE_CONCURRENCY` (1..=64)
/// override, else `min(16, available_parallelism)`.
fn probe_concurrency() -> usize {
    if let Ok(raw) = std::env::var("VUNDABAR_PROBE_CONCURRENCY")
        && let Ok(value) = raw.trim().parse::<usize>()
    {
        return value.clamp(1, HARD_PROBE_CONCURRENCY);
    }
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, MAX_PROBE_CONCURRENCY)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FilePlan {
    Probe,
    Skipped,
}

fn publish(state: &AppState, snapshot: &ScanProgressDto) {
    state.jobs.upsert_scan(&state.events, snapshot.clone());
}

fn placeholders(count: usize) -> String {
    let mut out = String::with_capacity(count * 2);
    for index in 0..count {
        if index > 0 {
            out.push(',');
        }
        out.push('?');
    }
    out
}

fn abs_path_text(file: &DiscoveredFile) -> &str {
    &file.abs_key
}

/// Scan one Watch library, emitting `ScanProgress` snapshots as it goes.
pub async fn run_scan(state: &Arc<AppState>, library: &LibraryRow, scan_id: &str) -> AppResult<()> {
    if library.space != MediaSpace::Watch {
        return Err(AppError::bad_request("not a watch library"));
    }
    let now = now_ms();
    let started_at = state
        .jobs
        .scan(scan_id)
        .map(|scan| scan.started_at)
        .unwrap_or(now);
    let mut snapshot = ScanProgressDto {
        scan_id: scan_id.to_owned(),
        library_id: library.id,
        library_name: library.name.clone(),
        space: library.space,
        phase: ScanPhase::Discovering,
        files_total: 0,
        files_done: 0,
        items_created: 0,
        items_updated: 0,
        items_skipped: 0,
        errors: 0,
        done: false,
        started_at,
        finished_at: None,
        cancelled: false,
        error: None,
    };
    publish(state, &snapshot);

    // --- Discovering -------------------------------------------------------
    let root_path = PathBuf::from(&library.root_path);
    let discovery = tokio::task::spawn_blocking(move || discover_root(&root_path))
        .await
        .map_err(|err| AppError::internal(format!("discovery worker failed: {err}")))?;
    let (root, files, discovery_errors) = match discovery {
        Ok(result) => result,
        Err(err) => {
            snapshot.errors = snapshot.errors.saturating_add(1);
            publish(state, &snapshot);
            return Err(err);
        }
    };
    snapshot.errors = discovery_errors;
    let total = files.len() as u64;
    snapshot.files_total = total;
    if files.is_empty() {
        // Empty-root guard: never prune when the root yields no media at all.
        tracing::warn!(
            library = %library.name,
            "watch scan found no media files; skipping prune (empty-root guard)"
        );
        publish(state, &snapshot);
        return Ok(());
    }

    // --- Existing state + stat-gate ---------------------------------------
    let existing = load_existing(&state.db, library.id).await?;
    let mut item_series: HashMap<i64, Option<i64>> =
        load_item_series(&state.db, library.id).await?;
    let mut plans: Vec<FilePlan> = Vec::with_capacity(files.len());
    let mut skipped_count = 0u64;
    for file in &files {
        let unchanged = existing
            .get(abs_path_text(file))
            .is_some_and(|row| row.fs_size == file.size && row.fs_mtime_ns == file.mtime_ns);
        if unchanged {
            skipped_count += 1;
            plans.push(FilePlan::Skipped);
        } else {
            plans.push(FilePlan::Probe);
        }
    }
    snapshot.phase = ScanPhase::Probing;
    snapshot.files_done = skipped_count;
    snapshot.items_skipped = skipped_count;
    publish(state, &snapshot);

    // --- Probing + Persisting (streaming, overlapped) -----------------------
    // A continuous bounded pool keeps up to `probe_concurrency()` ffprobes in
    // flight with no chunk barrier; each completed result is persisted as soon
    // as it and every earlier file are ready. Item ids therefore stay in
    // discovery order while DB writes overlap with network-bound probes, and
    // `ScanProgress` advances on every completion.
    snapshot.phase = ScanPhase::Probing;
    let concurrency = probe_concurrency();
    let scan_ts = now_ms();
    let total_files = files.len();
    let mut file_items: HashMap<String, i64> = existing
        .iter()
        .map(|(path, row)| (path.clone(), row.item_id))
        .collect();
    let mut pending: VecDeque<usize> = plans
        .iter()
        .enumerate()
        .filter_map(|(index, plan)| (*plan == FilePlan::Probe).then_some(index))
        .collect();
    let mut in_flight = 0usize;
    let mut probes_done = 0u64;
    let mut next_persist = 0usize;
    let mut results: HashMap<usize, Result<ProbeOutput, String>> = HashMap::new();
    let mut set: tokio::task::JoinSet<(usize, Result<ProbeOutput, String>)> =
        tokio::task::JoinSet::new();
    while !pending.is_empty() || !set.is_empty() {
        while in_flight < concurrency {
            let Some(index) = pending.pop_front() else {
                break;
            };
            let path = files[index].abs_path.clone();
            set.spawn(async move {
                let outcome = match tokio::task::spawn_blocking(move || probe_path(&path)).await {
                    Ok(Ok(probe)) => Ok(probe),
                    Ok(Err(err)) => Err(err.to_string()),
                    Err(_) => Err("probe worker failed".to_owned()),
                };
                (index, outcome)
            });
            in_flight += 1;
        }
        let Some(joined) = set.join_next().await else {
            break;
        };
        in_flight = in_flight.saturating_sub(1);
        if state.jobs.is_scan_cancelled(scan_id) {
            return Ok(());
        }
        match joined {
            Ok((index, outcome)) => {
                probes_done = probes_done.saturating_add(1);
                if let Err(message) = &outcome {
                    snapshot.errors = snapshot.errors.saturating_add(1);
                    tracing::warn!(
                        library = %library.name,
                        rel_path = %files[index].rel_key,
                        error = %message,
                        "watch probe failed"
                    );
                }
                results.insert(index, outcome);
            }
            Err(_) => {
                probes_done = probes_done.saturating_add(1);
                snapshot.errors = snapshot.errors.saturating_add(1);
                tracing::warn!(library = %library.name, "watch probe worker failed");
            }
        }
        snapshot.files_done = skipped_count.saturating_add(probes_done);

        // Persist every ready result in discovery order.
        while next_persist < total_files {
            if plans[next_persist] == FilePlan::Skipped {
                next_persist += 1;
                continue;
            }
            let Some(outcome) = results.remove(&next_persist) else {
                break;
            };
            let index = next_persist;
            next_persist += 1;
            let Ok(probe) = outcome else {
                continue;
            };
            let file = &files[index];
            let existing_row = existing.get(abs_path_text(file));
            match persist_probed_file(
                state,
                &root,
                library.id,
                existing_row,
                file,
                &probe,
                scan_ts,
            )
            .await
            {
                Ok(result) => {
                    if result.created {
                        snapshot.items_created = snapshot.items_created.saturating_add(1);
                    } else {
                        snapshot.items_updated = snapshot.items_updated.saturating_add(1);
                    }
                    file_items.insert(file.abs_key.clone(), result.item_id);
                    item_series.insert(result.item_id, result.series_id);
                }
                Err(err) => {
                    snapshot.errors = snapshot.errors.saturating_add(1);
                    tracing::warn!(
                        library = %library.name,
                        rel_path = %file.rel_key,
                        error = %err,
                        "watch persist failed"
                    );
                }
            }
            if state.jobs.is_scan_cancelled(scan_id) {
                return Ok(());
            }
        }
        snapshot.phase = if snapshot.items_created + snapshot.items_updated > 0 {
            ScanPhase::Persisting
        } else {
            ScanPhase::Probing
        };
        publish(state, &snapshot);
    }
    snapshot.phase = ScanPhase::Persisting;
    snapshot.files_done = total_files as u64;
    state.db.bump_write_epoch();
    publish(state, &snapshot);
    if state.jobs.is_scan_cancelled(scan_id) {
        return Ok(());
    }

    // --- Artwork + palettes (also heals wiped caches for skipped files) ----
    scanner_artwork::refresh_artwork(state, &root, &files, &file_items, &item_series).await?;
    state.db.bump_write_epoch();
    if state.jobs.is_scan_cancelled(scan_id) {
        return Ok(());
    }

    // --- Pruning -----------------------------------------------------------
    snapshot.phase = ScanPhase::Pruning;
    publish(state, &snapshot);
    let discovered: HashSet<String> = files.iter().map(|file| file.abs_key.clone()).collect();
    prune(state, library.id, &existing, &discovered).await?;
    state.db.bump_write_epoch();
    publish(state, &snapshot);
    Ok(())
}

/// Remove rows for media files that disappeared plus the items, seasons,
/// series and cache entries they leave behind.
async fn prune(
    state: &Arc<AppState>,
    library_id: i64,
    existing: &HashMap<String, ExistingFile>,
    discovered: &HashSet<String>,
) -> AppResult<()> {
    let pool = state.db.library();
    let stale_media: Vec<i64> = existing
        .iter()
        .filter(|(path, _)| !discovered.contains(*path))
        .map(|(_, row)| row.media_file_id)
        .collect();
    if !stale_media.is_empty() {
        let sql = format!(
            "DELETE FROM watch_media_files WHERE id IN ({})",
            placeholders(stale_media.len())
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for id in &stale_media {
            query = query.bind(*id);
        }
        query.execute(pool).await?;
    }
    // Items whose media file vanished (or that never got one).
    sqlx::query(
        "DELETE FROM watch_items WHERE library_id = ?1 AND NOT EXISTS
            (SELECT 1 FROM watch_media_files mf WHERE mf.item_id = watch_items.id)",
    )
    .bind(library_id)
    .execute(pool)
    .await?;
    // Seasons left without episodes.
    sqlx::query(
        "DELETE FROM watch_seasons WHERE series_id IN
            (SELECT id FROM watch_series WHERE library_id = ?1)
         AND NOT EXISTS (SELECT 1 FROM watch_items item WHERE item.season_id = watch_seasons.id)",
    )
    .bind(library_id)
    .execute(pool)
    .await?;
    // Series left without any item.
    sqlx::query(
        "DELETE FROM watch_series WHERE library_id = ?1 AND NOT EXISTS
            (SELECT 1 FROM watch_items item WHERE item.series_id = watch_series.id)",
    )
    .bind(library_id)
    .execute(pool)
    .await?;
    crate::watch::scanner_taxonomy::cleanup_orphan_taxonomy(state).await?;

    // Cache tables live in media.db and are keyed by catalog ids: keep only
    // entries that still exist somewhere in the catalog.
    let valid_items: HashSet<i64> = sqlx::query_scalar("SELECT id FROM watch_items")
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
    let valid_series: HashSet<i64> = sqlx::query_scalar("SELECT id FROM watch_series")
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
    crate::watch::artwork_store::cleanup_stale_watch_artwork(state, &valid_items, &valid_series)
        .await?;
    let valid_media: HashSet<i64> = sqlx::query_scalar("SELECT id FROM watch_media_files")
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
    crate::watch::trickplay::cleanup_stale(state, &valid_media).await?;
    Ok(())
}
