//! Incremental Listen (music) library scanner.
//!
//! The scan coordinator (`crate::scanners::spawn_library_scan`) registers the
//! scan, calls [`run_scan`] and writes the terminal phase + `LibraryUpdated`
//! event; this module emits per-phase `ScanProgress` snapshots.
//!
//! Phases: `Discovering` (read-only walk for probe-supported audio files) →
//! `Probing` (bounded `spawn_blocking` native audio probe fan-out with an
//! incremental `(size, mtime, probe_version)` stat-gate; probed files are
//! persisted in batched SQLite transactions) → `Pruning` (removed files,
//! orphan albums/artists/taxonomy, stale cover rows) → `Persisting` (embedded
//! FLAC/MP3 cover or sibling `cover.*` extraction + M3 palette caching).
//!
//! Safety:
//! * The library root is **read-only**: only `open`/`read`/`stat` happen
//!   against media files; covers and palettes go to `config.cache_dir`.
//! * **Empty-root guard**: when discovery finds zero audio files (or the root
//!   is missing/unreadable), nothing is pruned.
//! * Cancellation is polled between probe completions and before each phase; a
//!   cancelled scan returns `Ok(())` and never prunes.
//! * Probe failures are counted in `ScanProgressDto.errors` and never abort the
//!   scan; failed files simply keep/leave no row and are retried next scan.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use futures_util::StreamExt as _;
use tokio::task::JoinError;
use vundabar_probe::PROBE_SCHEMA_VERSION;
use vundabar_types::MediaSpace;
use vundabar_types::admin::ScanProgressDto;
use vundabar_types::events::ScanPhase;

use crate::auth::acl::LibraryRow;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

use super::artwork::{prepare_covers, purge_album_artwork, save_covers};
use super::discover::{DiscoveredAudio, discover_audio};
use super::scanner_store::{
    ExistingAudioFile, ProbedAudio, delete_missing_files, load_caches, load_cover_artwork,
    load_existing_audio_files, load_track_albums, pending_cover_sources, prune_orphans,
    recompute_album_aggregates, upsert_file,
};
use super::tags::extract_embedded_tags;

/// Files probed + persisted per SQLite write transaction batch.
const DB_TX_BATCH_SIZE: usize = 32;
/// Default probe concurrency upper bound (native header probes are cheap I/O).
const MAX_PROBE_CONCURRENCY: usize = 8;
/// Hard upper bound for `VUNDABAR_LISTEN_PROBE_CONCURRENCY`.
const HARD_PROBE_CONCURRENCY: usize = 32;

/// Effective native audio probe concurrency.
fn probe_concurrency() -> usize {
    if let Ok(raw) = std::env::var("VUNDABAR_LISTEN_PROBE_CONCURRENCY")
        && let Ok(value) = raw.trim().parse::<usize>()
    {
        return value.clamp(1, HARD_PROBE_CONCURRENCY);
    }
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, MAX_PROBE_CONCURRENCY)
}

fn publish(state: &AppState, snapshot: &ScanProgressDto) {
    state.jobs.upsert_scan(&state.events, snapshot.clone());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FilePlan {
    Probe,
    Skipped,
}

fn map_join_error(what: &str) -> impl FnOnce(JoinError) -> AppError + '_ {
    move |err| AppError::internal(format!("{what} worker failed: {err}"))
}

/// Probe one audio file on the blocking pool (read-only) and extract embedded
/// genres/tags in the same hop. Uses pure-Rust `probe_audio_path` first and
/// falls back to `ffprobe` for containers outside the native parser
/// (M4A/AAC/WMA/APE/WavPack/AIFF/DSD).
async fn probe_one(path: PathBuf) -> Result<ProbedAudio, String> {
    tokio::task::spawn_blocking(move || {
        let meta = match vundabar_probe::probe_audio_path(&path) {
            Ok(meta) => meta,
            Err(native_err) => {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                // Native parser handles flac/wav/mp3/ogg/oga/opus authoritatively;
                // ffprobe fallback serves m4a/aac/wma/ape/wv/aiff/dsf/dff and must
                // report a valid audio stream (ffprobe exits 0 with 0 Hz/0 ch on garbage .flac).
                if matches!(
                    ext.as_str(),
                    "flac" | "wav" | "mp3" | "ogg" | "oga" | "opus"
                ) {
                    return Err(native_err.to_string());
                }
                let probe = vundabar_probe::probe_path(&path).map_err(|err| err.to_string())?;
                let audio = probe
                    .streams
                    .iter()
                    .find(|s| {
                        s.kind == vundabar_probe::StreamKind::Audio
                            && s.tech.sample_rate.is_some_and(|r| r > 0)
                            && s.channels.is_some_and(|c| c > 0)
                    })
                    .ok_or_else(|| "no valid audio stream found".to_owned())?;
                vundabar_probe::AudioProbeMeta {
                    container: probe.container(&path),
                    codec: audio.codec.clone(),
                    sample_rate: audio.tech.sample_rate.and_then(|r| u32::try_from(r).ok()),
                    channels: audio.channels.and_then(|c| u8::try_from(c).ok()),
                    bits_per_sample: audio.tech.bit_depth.and_then(|b| u8::try_from(b).ok()),
                    duration_ms: (probe.duration_ms > 0).then_some(probe.duration_ms),
                    bit_rate: audio
                        .bit_rate
                        .or(probe.bit_rate)
                        .and_then(|b| u64::try_from(b).ok()),
                    title: probe.title,
                    ..vundabar_probe::AudioProbeMeta::default()
                }
            }
        };
        let tags = extract_embedded_tags(&path);
        Ok(ProbedAudio { meta, tags })
    })
    .await
    .map_err(|err| format!("probe worker failed: {err}"))?
}

/// Scan one Listen library, emitting `ScanProgress` snapshots as it goes.
pub async fn run_scan(state: &Arc<AppState>, library: &LibraryRow, scan_id: &str) -> AppResult<()> {
    if library.space != MediaSpace::Listen {
        return Err(AppError::bad_request("not a listen library"));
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
    let discovery = tokio::task::spawn_blocking(move || discover_audio(&root_path))
        .await
        .map_err(map_join_error("discovery"))?;
    let (_root, files, discovery_errors) = match discovery {
        Ok(result) => result,
        Err(err) => {
            snapshot.errors = snapshot.errors.saturating_add(1);
            publish(state, &snapshot);
            return Err(err);
        }
    };
    snapshot.errors = discovery_errors;
    snapshot.files_total = files.len() as u64;
    if files.is_empty() {
        // Empty-root guard: never prune when the root yields no audio at all.
        tracing::warn!(
            library = %library.name,
            "listen scan found no audio files; skipping prune (empty-root guard)"
        );
        publish(state, &snapshot);
        return Ok(());
    }
    if state.jobs.is_scan_cancelled(scan_id) {
        return Ok(());
    }

    // --- Existing state + stat-gate ---------------------------------------
    let existing = load_existing_audio_files(&state.db, library.id).await?;
    let track_albums = load_track_albums(&state.db, library.id).await?;
    let mut caches = load_caches(&state.db, library.id).await?;
    let mut plans: Vec<FilePlan> = Vec::with_capacity(files.len());
    let mut skipped_count = 0u64;
    for file in &files {
        let unchanged = existing.get(&file.abs_key).is_some_and(|row| {
            row.fs_size == file.size
                && row.fs_mtime_ns == file.mtime_ns
                && row.probe_version >= PROBE_SCHEMA_VERSION
        });
        if unchanged {
            skipped_count = skipped_count.saturating_add(1);
            plans.push(FilePlan::Skipped);
        } else {
            plans.push(FilePlan::Probe);
        }
    }
    snapshot.phase = ScanPhase::Probing;
    snapshot.files_done = skipped_count;
    snapshot.items_skipped = skipped_count;
    publish(state, &snapshot);

    // --- Probing + persisting (bounded fan-out, batched transactions) ------
    let scan_now = now_ms();
    let targets: Vec<(usize, PathBuf)> = plans
        .iter()
        .enumerate()
        .filter(|(_, plan)| **plan == FilePlan::Probe)
        .map(|(index, _)| (index, files[index].abs_path.clone()))
        .collect();
    let mut touched_albums: HashSet<i64> = HashSet::new();
    let mut probed_done = 0u64;

    if !targets.is_empty() {
        let concurrency = probe_concurrency();
        let mut probe_stream = futures_util::stream::iter(targets)
            .map(|(index, path)| async move { (index, probe_one(path).await) })
            .buffered(concurrency);
        let mut pending: Vec<(usize, Result<ProbedAudio, String>)> = Vec::new();
        loop {
            while pending.len() < DB_TX_BATCH_SIZE {
                match probe_stream.next().await {
                    Some(item) => pending.push(item),
                    None => break,
                }
            }
            if pending.is_empty() {
                break;
            }
            if state.jobs.is_scan_cancelled(scan_id) {
                drop(probe_stream);
                return Ok(());
            }
            let mut tx = state.db.library().begin().await?;
            for (index, outcome) in pending.drain(..) {
                probed_done = probed_done.saturating_add(1);
                let file: &DiscoveredAudio = &files[index];
                match outcome {
                    Ok(probed) => {
                        let existing_row: Option<ExistingAudioFile> =
                            existing.get(&file.abs_key).copied();
                        let old_album = existing_row
                            .and_then(|row| track_albums.get(&row.track_id).copied().flatten());
                        match upsert_file(
                            &mut tx,
                            &mut caches,
                            library.id,
                            file,
                            &probed,
                            existing_row,
                            scan_now,
                        )
                        .await
                        {
                            Ok(outcome) => {
                                if outcome.created {
                                    snapshot.items_created =
                                        snapshot.items_created.saturating_add(1);
                                } else {
                                    snapshot.items_updated =
                                        snapshot.items_updated.saturating_add(1);
                                }
                                touched_albums.insert(outcome.album_id);
                                if let Some(old_album) = old_album
                                    && old_album != outcome.album_id
                                {
                                    touched_albums.insert(old_album);
                                }
                            }
                            Err(err) => {
                                snapshot.errors = snapshot.errors.saturating_add(1);
                                tracing::warn!(
                                    library = %library.name,
                                    rel_path = %file.rel_key,
                                    error = %err,
                                    "listen persist failed"
                                );
                            }
                        }
                    }
                    Err(message) => {
                        snapshot.errors = snapshot.errors.saturating_add(1);
                        tracing::warn!(
                            library = %library.name,
                            rel_path = %file.rel_key,
                            error = %message,
                            "listen probe failed"
                        );
                    }
                }
                snapshot.files_done = snapshot.files_done.saturating_add(1);
            }
            tx.commit().await?;
            state.db.bump_write_epoch();
            publish(state, &snapshot);
        }
    }
    if probed_done == 0 {
        snapshot.files_done = skipped_count;
    }
    if state.jobs.is_scan_cancelled(scan_id) {
        return Ok(());
    }

    // --- Pruning: removed files, orphan rows, stale artwork -----------------
    snapshot.phase = ScanPhase::Pruning;
    publish(state, &snapshot);
    let discovered_paths: HashSet<&str> = files.iter().map(|file| file.abs_key.as_str()).collect();
    let missing: Vec<ExistingAudioFile> = existing
        .iter()
        .filter(|(path, _)| !discovered_paths.contains(path.as_str()))
        .map(|(_, row)| *row)
        .collect();
    let (removed_tracks, pruned_album_ids) =
        delete_missing_files(&state.db, &missing, &track_albums).await?;
    for album_id in &pruned_album_ids {
        touched_albums.insert(*album_id);
    }
    recompute_album_aggregates(&state.db, library.id, scan_now).await?;
    let orphan_album_ids = prune_orphans(&state.db, library.id).await?;
    let mut removed_artwork = 0u64;
    if !orphan_album_ids.is_empty() {
        removed_artwork = removed_artwork.saturating_add(
            purge_album_artwork(state, &orphan_album_ids)
                .await
                .unwrap_or_else(|err| {
                    tracing::warn!(library = %library.name, error = %err, "listen prune artwork failed");
                    0
                }),
        );
    }
    let _ = removed_tracks;
    let _ = removed_artwork;

    // --- Persisting: cover art extraction + palette caching ----------------
    if state.jobs.is_scan_cancelled(scan_id) {
        return Ok(());
    }
    snapshot.phase = ScanPhase::Persisting;
    publish(state, &snapshot);
    let cover_state = load_cover_artwork(&state.db).await?;
    let sources =
        pending_cover_sources(&state.db, library.id, &touched_albums, &cover_state).await?;
    if !sources.is_empty() {
        let cache_dir = state.config.cache_dir.clone();
        let prepared = tokio::task::spawn_blocking(move || prepare_covers(&cache_dir, sources))
            .await
            .map_err(map_join_error("artwork"))?;
        let prepared_ids: HashSet<i64> = prepared.iter().map(|cover| cover.album_id).collect();
        if let Err(err) = save_covers(state, &prepared).await {
            snapshot.errors = snapshot.errors.saturating_add(1);
            tracing::warn!(library = %library.name, error = %err, "listen cover persist failed");
        }
        // Albums touched this scan whose cover source disappeared (or became
        // unreadable) must not keep serving the previous art.
        let stale: Vec<i64> = touched_albums
            .iter()
            .filter(|album_id| {
                cover_state.contains_key(album_id) && !prepared_ids.contains(album_id)
            })
            .copied()
            .collect();
        if !stale.is_empty()
            && let Err(err) = purge_album_artwork(state, &stale).await
        {
            tracing::warn!(library = %library.name, error = %err, "listen stale artwork purge failed");
        }
    }
    publish(state, &snapshot);
    Ok(())
}
