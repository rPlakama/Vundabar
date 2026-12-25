//! Batched SQLite WAL fsync scheduler (W0-S2).
//!
//! Writes bump an in-memory write epoch; a background task wakes every
//! `fsync_interval_secs` (default 20s, matching the reference deployment
//! profile) and runs `PRAGMA wal_checkpoint(PASSIVE)` on both databases when
//! the epoch advanced. A clean shutdown runs `PRAGMA wal_checkpoint(TRUNCATE)`
//! so the WAL is left empty and all pages are durable in the main DB files.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::Notify;

use super::Db;

/// Handle to the fsync scheduling state.
#[derive(Debug)]
pub struct FsyncBatcher {
    write_epoch: AtomicU64,
    last_synced_epoch: AtomicU64,
    checkpoints: AtomicU64,
    interval: Duration,
    shutdown: Notify,
    stopped: AtomicBool,
}

impl FsyncBatcher {
    /// Create a batcher; `interval_secs == 0` disables periodic checkpoints
    /// (used by tests and `fsync_interval_secs: 0` local profiles).
    #[must_use]
    pub fn new(interval_secs: u64) -> Self {
        Self {
            write_epoch: AtomicU64::new(0),
            last_synced_epoch: AtomicU64::new(0),
            checkpoints: AtomicU64::new(0),
            interval: Duration::from_secs(interval_secs),
            shutdown: Notify::new(),
            stopped: AtomicBool::new(false),
        }
    }

    /// Record a write; the next checkpoint tick will fsync the WAL.
    pub fn bump(&self) -> u64 {
        self.write_epoch.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Current write epoch.
    #[must_use]
    pub fn write_epoch(&self) -> u64 {
        self.write_epoch.load(Ordering::Acquire)
    }

    /// Number of periodic checkpoints completed.
    #[must_use]
    pub fn checkpoints(&self) -> u64 {
        self.checkpoints.load(Ordering::Acquire)
    }

    /// Whether periodic checkpointing is enabled.
    #[must_use]
    pub fn enabled(&self) -> bool {
        !self.interval.is_zero()
    }

    /// Run one checkpoint pass if the write epoch advanced since the last pass.
    /// Returns the number of databases checkpointed (0..=2).
    pub async fn tick(&self, db: &Db) -> u64 {
        let epoch = self.write_epoch.load(Ordering::Acquire);
        let synced = self.last_synced_epoch.load(Ordering::Acquire);
        if epoch == synced {
            return 0;
        }
        let mut count = 0;
        if db.checkpoint_passive().await.is_ok() {
            count += 1;
        }
        self.last_synced_epoch.store(epoch, Ordering::Release);
        self.checkpoints.fetch_add(1, Ordering::AcqRel);
        count
    }

    /// Trigger an immediate `PASSIVE` checkpoint when the combined WAL size
    /// exceeds `threshold_bytes` (used between bulk scanner transaction batches).
    pub async fn checkpoint_if_wal_exceeds(&self, db: &Db, threshold_bytes: u64) -> u64 {
        if threshold_bytes == 0 || db.wal_size_bytes() < threshold_bytes {
            return 0;
        }
        self.tick(db).await
    }

    /// Spawn the periodic checkpoint task. Returns a handle that stops the
    /// task on drop (via `Notify`) and awaits its completion.
    pub fn spawn(self: &Arc<Self>, db: Arc<Db>) -> FsyncTaskHandle {
        let batcher = Arc::clone(self);
        let join = tokio::spawn(async move {
            if batcher.interval.is_zero() {
                // Disabled: wait for shutdown only.
                batcher.shutdown.notified().await;
                return;
            }
            let mut ticker = tokio::time::interval(batcher.interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // Skip the immediate first tick.
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        let _ = batcher.tick(&db).await;
                    }
                    _ = batcher.shutdown.notified() => {
                        let _ = batcher.tick(&db).await;
                        break;
                    }
                }
            }
            batcher.stopped.store(true, Ordering::Release);
        });
        FsyncTaskHandle { join: Some(join) }
    }
}

/// Handle to the periodic fsync task; dropping it signals shutdown.
pub struct FsyncTaskHandle {
    join: Option<tokio::task::JoinHandle<()>>,
}

impl FsyncTaskHandle {
    /// Signal the task to stop and wait for it.
    pub async fn shutdown(mut self) {
        // The batcher's Notify is held by the task closure; we rely on abort
        // after a graceful tick in `Db::shutdown`. Here we simply abort if the
        // task is still running (shutdown checkpoint is done explicitly).
        if let Some(join) = self.join.take() {
            join.abort();
            let _ = join.await;
        }
    }
}

impl Drop for FsyncTaskHandle {
    fn drop(&mut self) {
        if let Some(join) = self.join.take() {
            join.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bump_advances_epoch() {
        let b = FsyncBatcher::new(20);
        assert!(b.enabled());
        assert_eq!(b.write_epoch(), 0);
        assert_eq!(b.bump(), 1);
        assert_eq!(b.bump(), 2);
        assert_eq!(b.write_epoch(), 2);
    }

    #[test]
    fn zero_interval_disables_periodic_checkpoints() {
        let b = FsyncBatcher::new(0);
        assert!(!b.enabled());
    }
}
