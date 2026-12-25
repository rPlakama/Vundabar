//! In-memory registry of active scans and background jobs (trickplay,
//! translation, scheduled task runs). Also publishes SSE `ScanProgress` /
//! `JobProgressDto` events so the Admin UI and Scan HUD stay live without polling.

use std::sync::Arc;

use dashmap::DashMap;
use vundabar_types::admin::{JobProgressDto, ScanProgressDto};
use vundabar_types::events::{JobStatus, ScanPhase, SseEvent};

use crate::db::now_ms;
use crate::events::EventBus;

/// Maximum recent (finished) scans / jobs retained in memory for the overview.
const MAX_RECENT: usize = 32;

/// Shared scan/job registry.
#[derive(Debug, Default)]
pub struct JobRegistry {
    scans: DashMap<String, ScanProgressDto>,
    jobs: DashMap<String, JobProgressDto>,
    cancelled_jobs: DashMap<String, ()>,
    cancelled_scans: DashMap<String, ()>,
}

impl JobRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Generate a new unique scan id.
    #[must_use]
    pub fn new_scan_id() -> String {
        format!("scan-{}", uuid::Uuid::now_v7())
    }

    /// Generate a new unique job id with a namespace prefix.
    #[must_use]
    pub fn new_job_id(prefix: &str) -> String {
        format!("{prefix}-{}", uuid::Uuid::now_v7())
    }

    // -- scans ---------------------------------------------------------------

    /// Insert or replace a scan snapshot and publish `ScanProgress`.
    pub fn upsert_scan(&self, bus: &EventBus, scan: ScanProgressDto) {
        let event = SseEvent::ScanProgress {
            library_id: scan.library_id,
            library_name: scan.library_name.clone(),
            space: scan.space,
            phase: scan.phase,
            files_total: scan.files_total,
            files_done: scan.files_done,
            items_created: scan.items_created,
            items_updated: scan.items_updated,
            items_skipped: scan.items_skipped,
            errors: scan.errors,
            done: scan.done,
        };
        bus.publish(event);
        self.scans.insert(scan.scan_id.clone(), scan);
        self.prune_scans();
    }

    /// Request cancellation of a running scan (the scanner polls
    /// [`Self::is_scan_cancelled`] between files/phases). Returns true when the
    /// scan was still running.
    pub fn cancel_scan(&self, scan_id: &str) -> bool {
        self.cancelled_scans.insert(scan_id.to_owned(), ());
        if let Some(mut scan) = self.scans.get_mut(scan_id)
            && !scan.done
        {
            scan.cancelled = true;
            return true;
        }
        false
    }

    /// Cancel every running scan; returns the number cancelled.
    pub fn cancel_all_scans(&self) -> u32 {
        let ids: Vec<String> = self
            .scans
            .iter()
            .filter(|s| !s.done)
            .map(|s| s.scan_id.clone())
            .collect();
        let mut n = 0;
        for id in ids {
            if self.cancel_scan(&id) {
                n += 1;
            }
        }
        n
    }

    /// Whether cancellation was requested for a scan.
    #[must_use]
    pub fn is_scan_cancelled(&self, scan_id: &str) -> bool {
        self.cancelled_scans.contains_key(scan_id)
    }

    /// Remove a scan snapshot (used by tests / cancellation cleanup).
    pub fn remove_scan(&self, scan_id: &str) {
        self.scans.remove(scan_id);
    }

    /// Snapshot of one scan.
    #[must_use]
    pub fn scan(&self, scan_id: &str) -> Option<ScanProgressDto> {
        self.scans.get(scan_id).map(|s| s.clone())
    }

    /// All scans, active first, newest first within each group.
    #[must_use]
    pub fn scans(&self) -> Vec<ScanProgressDto> {
        let mut out: Vec<ScanProgressDto> = self.scans.iter().map(|s| s.clone()).collect();
        out.sort_by(|a, b| {
            a.done
                .cmp(&b.done)
                .then_with(|| b.started_at.cmp(&a.started_at))
        });
        out
    }

    /// Active (not yet finished) scans.
    #[must_use]
    pub fn active_scans(&self) -> Vec<ScanProgressDto> {
        let mut out: Vec<ScanProgressDto> = self
            .scans
            .iter()
            .filter(|s| !s.done)
            .map(|s| s.clone())
            .collect();
        out.sort_by_key(|j| std::cmp::Reverse(j.started_at));
        out
    }

    /// Whether any scan is currently running for the given library.
    #[must_use]
    pub fn scan_running_for(&self, library_id: i64) -> bool {
        self.scans
            .iter()
            .any(|s| s.library_id == library_id && !s.done)
    }

    /// Mark a scan finished (completed/failed/cancelled) and publish the
    /// terminal `ScanProgress` event.
    pub fn finish_scan(&self, bus: &EventBus, scan: &mut ScanProgressDto, phase: ScanPhase) {
        scan.phase = phase;
        scan.done = true;
        scan.finished_at = Some(now_ms());
        scan.error = match phase {
            ScanPhase::Completed | ScanPhase::Cancelled => None,
            ScanPhase::Failed => Some("scan failed".to_owned()),
            _ => scan.error.clone(),
        };
        self.upsert_scan(bus, scan.clone());
    }

    fn prune_scans(&self) {
        let finished: Vec<(String, i64)> = self
            .scans
            .iter()
            .filter(|s| s.done)
            .map(|s| (s.scan_id.clone(), s.finished_at.unwrap_or(s.started_at)))
            .collect();
        if finished.len() <= MAX_RECENT {
            return;
        }
        let mut finished = finished;
        finished.sort_by_key(|(_, ts)| *ts);
        let excess = finished.len() - MAX_RECENT;
        for (id, _) in finished.into_iter().take(excess) {
            self.scans.remove(&id);
            self.cancelled_scans.remove(&id);
        }
    }

    // -- jobs ----------------------------------------------------------------

    /// Insert or replace a job snapshot and publish `JobProgressDto`.
    pub fn upsert_job(&self, bus: &EventBus, job: JobProgressDto) {
        let event = SseEvent::JobProgress {
            job_id: job.job_id.clone(),
            kind: job.kind.clone(),
            label: job.label.clone(),
            status: job.status,
            pct: job.pct.map(|p| p as f32),
            message: job.message.clone(),
            done: job.done,
        };
        bus.publish(event);
        self.jobs.insert(job.job_id.clone(), job);
        self.prune_jobs();
    }

    /// Snapshot of one job.
    #[must_use]
    pub fn job(&self, job_id: &str) -> Option<JobProgressDto> {
        self.jobs.get(job_id).map(|j| j.clone())
    }

    /// All jobs, active first, newest first.
    #[must_use]
    pub fn jobs(&self) -> Vec<JobProgressDto> {
        let mut out: Vec<JobProgressDto> = self.jobs.iter().map(|j| j.clone()).collect();
        out.sort_by(|a, b| {
            a.done
                .cmp(&b.done)
                .then_with(|| b.started_at.cmp(&a.started_at))
        });
        out
    }

    /// Active jobs only.
    #[must_use]
    pub fn active_jobs(&self) -> Vec<JobProgressDto> {
        let mut out: Vec<JobProgressDto> = self
            .jobs
            .iter()
            .filter(|j| !j.done)
            .map(|j| j.clone())
            .collect();
        out.sort_by_key(|j| std::cmp::Reverse(j.started_at));
        out
    }

    /// Mark a job cancelled. Workers poll [`Self::is_cancelled`] between steps.
    pub fn cancel_job(&self, job_id: &str) -> bool {
        self.cancelled_jobs.insert(job_id.to_owned(), ());
        if let Some(mut job) = self.jobs.get_mut(job_id)
            && !job.done
        {
            job.status = JobStatus::Cancelled;
            job.done = true;
            job.finished_at = Some(now_ms());
            return true;
        }
        false
    }

    /// Request cancellation for any running job whose id starts with `prefix`.
    pub fn cancel_jobs_with_prefix(&self, prefix: &str) -> u32 {
        let ids: Vec<String> = self
            .jobs
            .iter()
            .filter(|j| !j.done && j.job_id.starts_with(prefix))
            .map(|j| j.job_id.clone())
            .collect();
        let mut n = 0;
        for id in ids {
            if self.cancel_job(&id) {
                n += 1;
            }
        }
        n
    }

    /// Clear a previous cancellation request so a retried job (reusing the
    /// same id, keeping the SSE `job_id` stable) can run again. Call this
    /// before re-publishing the retried job snapshot with [`Self::upsert_job`].
    pub fn clear_job_cancel(&self, job_id: &str) {
        self.cancelled_jobs.remove(job_id);
    }

    /// Whether cancellation was requested for a job.
    #[must_use]
    pub fn is_cancelled(&self, job_id: &str) -> bool {
        self.cancelled_jobs.contains_key(job_id)
    }

    fn prune_jobs(&self) {
        let finished: Vec<(String, i64)> = self
            .jobs
            .iter()
            .filter(|j| j.done)
            .map(|j| (j.job_id.clone(), j.finished_at.unwrap_or(j.started_at)))
            .collect();
        if finished.len() <= MAX_RECENT {
            return;
        }
        let mut finished = finished;
        finished.sort_by_key(|(_, ts)| *ts);
        let excess = finished.len() - MAX_RECENT;
        for (id, _) in finished.into_iter().take(excess) {
            self.jobs.remove(&id);
            self.cancelled_jobs.remove(&id);
        }
    }
}

/// Convenience constructor for a fresh running job snapshot.
#[must_use]
pub fn new_job(job_id: &str, kind: &str, label: &str) -> JobProgressDto {
    JobProgressDto {
        job_id: job_id.to_owned(),
        kind: kind.to_owned(),
        label: label.to_owned(),
        status: JobStatus::Running,
        pct: Some(0),
        message: None,
        done: false,
        started_at: now_ms(),
        finished_at: None,
    }
}

/// Shared handle type used in `AppState`.
pub type SharedJobs = Arc<JobRegistry>;

#[cfg(test)]
mod tests {
    use super::*;
    use vundabar_types::MediaSpace;

    fn scan(scan_id: &str, library_id: i64) -> ScanProgressDto {
        ScanProgressDto {
            scan_id: scan_id.to_owned(),
            library_id,
            library_name: "Lib".into(),
            space: MediaSpace::Watch,
            phase: ScanPhase::Discovering,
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
        }
    }

    #[test]
    fn scan_upsert_and_finish_publish_events() {
        let bus = EventBus::new(32);
        let mut rx = bus.subscribe();
        let reg = JobRegistry::new();
        let mut s = scan("scan-1", 7);
        reg.upsert_scan(&bus, s.clone());
        assert!(reg.scan_running_for(7));
        assert_eq!(reg.active_scans().len(), 1);
        reg.finish_scan(&bus, &mut s, ScanPhase::Completed);
        assert!(!reg.scan_running_for(7));
        assert!(reg.active_scans().is_empty());
        let mut seen = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            seen.push(ev);
        }
        assert!(
            seen.len() >= 2,
            "expected progress + terminal events, got {seen:?}"
        );
        assert!(matches!(
            seen.last(),
            Some(SseEvent::ScanProgress { done: true, .. })
        ));
    }

    #[test]
    fn job_cancel_marks_done_and_boxed() {
        let bus = EventBus::new(16);
        let reg = JobRegistry::new();
        let job = new_job("trickplay-1", "trickplay", "Trickplay");
        reg.upsert_job(&bus, job);
        assert_eq!(reg.active_jobs().len(), 1);
        assert!(reg.cancel_job("trickplay-1"));
        assert!(reg.is_cancelled("trickplay-1"));
        assert_eq!(reg.active_jobs().len(), 0);
        let j = reg.job("trickplay-1");
        assert_eq!(j.map(|j| j.status), Some(JobStatus::Cancelled));
        assert!(!reg.cancel_job("trickplay-1"), "already finished");
    }
}
