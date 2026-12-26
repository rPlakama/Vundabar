//! On-demand FFmpeg runner for full-timeline VOD HLS sessions.
//!
//! The pre-computed VOD playlist (`stream.m3u8`) is served immediately without
//! starting FFmpeg. Segments are produced lazily by one FFmpeg child per
//! session, spawned with `-start_number N` + `-ss N*6` (`build_hls_ffmpeg_args_at`)
//! so every produced segment keeps its real movie timestamp (`-copyts`).
//!
//! Safety and lifecycle rules:
//! - `init.mp4` is written in place, so it is only read once the current run
//!   produced output (or exited); reads happen under the runner mutex.
//! - A segment is complete only once `temp_file` renamed the final `seg_N.m4s`
//!   non-empty and FFmpeg's internal `ffmpeg.m3u8` lists it, the child exited,
//!   or the next segment exists. The atomic rename makes overwrites on restart
//!   safe for concurrent readers.
//! - Requests inside the current window (`active_start_seg <= N <= head + 3`)
//!   wait for the child and `SIGCONT` it when paused; holes, seeks before
//!   `active_start_seg`, forward jumps beyond the window, and exited/parked
//!   children restart FFmpeg at `N` (`-start_number N`, `-ss N*6`).
//! - 1 s sweeper: `ahead = highest_ready_seg - last_requested_seg`; `SIGSTOP`
//!   at 15 segments ahead, `SIGCONT` at 8 or when a request nears the head.
//!   Segments with `K + 8 < last_requested_seg` are pruned (`init.mp4` stays).
//! - 90 s without an init/segment request parks the child (permit released)
//!   while metadata, `init.mp4` and completed segments survive; 30 min metadata
//!   expiry is handled by [`super::sessions::TranscodeManager`].
//! - A clean FFmpeg exit that never produced a declared final segment (small
//!   audio tail past video EOF) maps to typed 404 `state = "end_of_stream"`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use vundabar_types::ErrorCode;

use crate::db::now_ms;
use crate::error::{AppError, AppResult};

use super::ffmpeg;
use super::hls::parse_segment_token;
use super::sessions::{
    COPY_CONCURRENCY, ENCODE_CONCURRENCY, SessionPlan, VideoMode, at_capacity_error,
    log_transcode_failure, starting_error, transcode_failed,
};

/// FFmpeg child idle timeout: 90 s without an init/segment request parks the
/// child (permit released) while session metadata and on-disk segments stay
/// alive for [`super::sessions::SESSION_IDLE_TIMEOUT_MS`].
pub const CHILD_IDLE_TIMEOUT_MS: i64 = 90_000;
/// Bounded wait for one segment request before returning a retryable 503.
pub const SEGMENT_WAIT_TIMEOUT: Duration = Duration::from_secs(15);
/// Bounded wait for `init.mp4` readiness before returning a retryable 503.
pub const INIT_WAIT_TIMEOUT: Duration = Duration::from_secs(15);
/// How far ahead of the last requested segment the child may encode before
/// `SIGSTOP` (~90 s at 6 s segments).
pub const THROTTLE_STOP_AHEAD_SEGS: u32 = 15;
/// When the child is paused, resume once the head is within this many segments
/// of the last requested segment (~48 s at 6 s segments).
pub const THROTTLE_CONT_AHEAD_SEGS: u32 = 8;
/// Behind-playhead retention: segments with `K + 8 < last_requested_seg` are
/// deleted (keeps 8 segments ≈ 48 s behind the playhead).
pub const PRUNE_KEEP_BEHIND_SEGS: u32 = 8;
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const KILL_WAIT: Duration = Duration::from_secs(3);
const MAX_START_HISTORY: usize = 32;

/// Diagnostic snapshot of one runner (exposed for deterministic integration
/// tests; not part of the wire API).
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerSnapshot {
    pub active_start_seg: u32,
    pub highest_ready_seg: Option<u32>,
    pub last_requested_seg: u32,
    pub paused_pid: bool,
    pub child_running: bool,
    pub child_pid: Option<u32>,
    pub init_ready: bool,
    pub complete_segments: Vec<u32>,
    pub clean_exit: bool,
    pub failed_exit: bool,
    pub last_request_ms: Option<i64>,
    pub run_seq: u64,
    /// `-start_number` values of every FFmpeg spawn for this session (bounded).
    pub start_history: Vec<u32>,
}

struct RunnerState {
    child: Option<Child>,
    child_pid: Option<u32>,
    paused: bool,
    permit: Option<OwnedSemaphorePermit>,
    /// `-start_number` of the current (or most recent) run.
    active_start_seg: u32,
    /// Highest segment such that every segment in `[active_start_seg, highest]`
    /// is complete; advanced incrementally so pruning older segments below the
    /// playhead never resets it.
    highest_ready_seg: Option<u32>,
    last_requested_seg: u32,
    last_request_ms: Option<i64>,
    last_segment_requested: bool,
    /// Segments known complete on disk (may include segments below
    /// `active_start_seg` produced by an earlier run; pruned below the
    /// behind-playhead window).
    complete: BTreeSet<u32>,
    /// `init.mp4` is readable for the current run (see module docs).
    init_ready: bool,
    /// The current run produced at least one playlist entry / segment or exited.
    run_has_output: bool,
    /// The most recent run reached EOF cleanly (missing segments beyond its
    /// head are genuinely end-of-stream, not transient failures).
    clean_exit: bool,
    /// The most recent run exited non-zero.
    failed_exit: bool,
    /// Monotonic per-session run counter; lets a waiting request attribute a
    /// failure to the run it actually waited on.
    run_seq: u64,
    start_history: Vec<u32>,
    spawned_at_ms: i64,
}

impl RunnerState {
    fn new(initial_seg: u32) -> Self {
        Self {
            child: None,
            child_pid: None,
            paused: false,
            permit: None,
            active_start_seg: initial_seg,
            highest_ready_seg: None,
            last_requested_seg: initial_seg,
            last_request_ms: None,
            last_segment_requested: false,
            complete: BTreeSet::new(),
            init_ready: false,
            run_has_output: false,
            clean_exit: false,
            failed_exit: false,
            run_seq: 0,
            start_history: Vec::new(),
            spawned_at_ms: 0,
        }
    }

    fn head(&self) -> u32 {
        self.highest_ready_seg.unwrap_or(self.active_start_seg)
    }

    fn ahead(&self) -> u32 {
        match self.highest_ready_seg {
            Some(head) => head.saturating_sub(self.last_requested_seg),
            None => 0,
        }
    }
}

/// Per-session on-demand HLS segment runner.
pub struct VodRunner {
    session_id: String,
    dir: PathBuf,
    plan: SessionPlan,
    total_segments: u32,
    initial_seg: u32,
    heavy: bool,
    copy_sem: Arc<Semaphore>,
    encode_sem: Arc<Semaphore>,
    state: Mutex<RunnerState>,
}

impl VodRunner {
    /// Create the runner for a session (no process is spawned yet).
    #[must_use]
    pub fn new(
        session_id: String,
        dir: PathBuf,
        plan: SessionPlan,
        copy_sem: Arc<Semaphore>,
        encode_sem: Arc<Semaphore>,
    ) -> Self {
        let layout = ffmpeg::hls_segment_plan(plan.duration_ms);
        // Never start on the final segment boundary: video may end before it
        // (audio tail) and seeking at/after EOF lands on an earlier keyframe;
        // one segment earlier always has a real keyframe when the last does.
        let initial_seg = ffmpeg::initial_segment_for(plan.start_ms, layout.total_segments)
            .min(layout.total_segments.saturating_sub(2));
        let heavy = matches!(plan.video, VideoMode::Sw | VideoMode::Hw(_));
        Self {
            session_id,
            dir,
            plan,
            total_segments: layout.total_segments,
            initial_seg,
            heavy,
            copy_sem,
            encode_sem,
            state: Mutex::new(RunnerState::new(initial_seg)),
        }
    }

    /// Whether the FFmpeg child is currently alive.
    pub async fn is_running(&self) -> bool {
        let mut state = self.state.lock().await;
        self.refresh_locked(&mut state).await;
        state.child.is_some()
    }

    /// Diagnostic snapshot after refreshing observed child/filesystem state.
    pub async fn snapshot(&self) -> RunnerSnapshot {
        let mut state = self.state.lock().await;
        self.refresh_locked(&mut state).await;
        RunnerSnapshot {
            active_start_seg: state.active_start_seg,
            highest_ready_seg: state.highest_ready_seg,
            last_requested_seg: state.last_requested_seg,
            paused_pid: state.paused,
            child_running: state.child.is_some(),
            child_pid: state.child_pid,
            init_ready: state.init_ready,
            complete_segments: state.complete.iter().copied().collect(),
            clean_exit: state.clean_exit,
            failed_exit: state.failed_exit,
            last_request_ms: state.last_request_ms,
            run_seq: state.run_seq,
            start_history: state.start_history.clone(),
        }
    }

    /// Ensure `init.mp4` is complete and return its bytes (read under the
    /// runner mutex so a concurrent restart cannot truncate it mid-read).
    pub async fn prepare_init(&self) -> AppResult<Vec<u8>> {
        let deadline = Instant::now() + INIT_WAIT_TIMEOUT;
        let init_path = self.dir.join("init.mp4");
        let mut waiting_seq: Option<u64> = None;
        let mut owned_seq: Option<u64> = None;
        loop {
            let mut state = self.state.lock().await;
            self.refresh_locked(&mut state).await;
            state.last_request_ms = Some(now_ms());
            if !state.last_segment_requested {
                state.last_requested_seg = self.initial_seg;
            }
            if state.init_ready {
                match tokio::fs::read(&init_path).await {
                    Ok(bytes) if !bytes.is_empty() => return Ok(bytes),
                    Ok(_) | Err(_) => state.init_ready = false,
                }
            }
            let failed_for_request = state.failed_exit
                && state.child.is_none()
                && (waiting_seq == Some(state.run_seq) || owned_seq == Some(state.run_seq));
            if failed_for_request {
                drop(state);
                log_transcode_failure(&self.session_id, &self.dir).await;
                return Err(transcode_failed(&self.session_id));
            }
            if state.child.is_some() {
                waiting_seq = Some(state.run_seq);
                drop(state);
                if Instant::now() >= deadline {
                    return Err(starting_error(&self.session_id, 250));
                }
                tokio::time::sleep(POLL_INTERVAL).await;
                continue;
            }
            if state.clean_exit {
                return Err(end_of_stream_error(&self.session_id, self.initial_seg));
            }
            // Never started, parked, or a previous run failed: start at the
            // session's initial segment.
            let seq = self.spawn_locked(&mut state, self.initial_seg).await?;
            owned_seq = Some(seq);
            waiting_seq = None;
            drop(state);
            if Instant::now() >= deadline {
                return Err(starting_error(&self.session_id, 250));
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    }

    /// Ensure segment `segment` is complete on disk; returns a typed 503 while
    /// warming up/timed out or a typed 404 `end_of_stream` when a clean FFmpeg
    /// run reached EOF before producing the declared final segment.
    pub async fn prepare_segment(&self, segment: u32) -> AppResult<()> {
        if segment >= self.total_segments {
            return Err(segment_not_found());
        }
        let deadline = Instant::now() + SEGMENT_WAIT_TIMEOUT;
        let mut waiting_seq: Option<u64> = None;
        let mut owned_seq: Option<u64> = None;
        loop {
            let mut state = self.state.lock().await;
            self.refresh_locked(&mut state).await;
            state.last_request_ms = Some(now_ms());
            state.last_requested_seg = segment;
            state.last_segment_requested = true;
            self.prune_locked(&mut state).await;
            if state.complete.contains(&segment) && self.segment_nonempty(segment).await {
                state.complete.insert(segment);
                self.throttle_locked(&mut state, false);
                return Ok(());
            }
            // A hole in the completed set (file pruned or removed externally)
            // must be regenerated rather than reported ready.
            state.complete.remove(&segment);
            let failed_for_request = state.failed_exit
                && state.child.is_none()
                && (waiting_seq == Some(state.run_seq) || owned_seq == Some(state.run_seq));
            if failed_for_request {
                drop(state);
                log_transcode_failure(&self.session_id, &self.dir).await;
                return Err(transcode_failed(&self.session_id));
            }
            if state.child.is_some() {
                let head = state.head();
                let hole = state.highest_ready_seg.is_some_and(|head| segment <= head);
                let out_of_window =
                    segment < state.active_start_seg || segment > head.saturating_add(3) || hole;
                if !out_of_window {
                    waiting_seq = Some(state.run_seq);
                    self.throttle_locked(&mut state, false);
                    drop(state);
                    if Instant::now() >= deadline {
                        return Err(starting_error(&self.session_id, 500));
                    }
                    tokio::time::sleep(POLL_INTERVAL).await;
                    continue;
                }
                // Seek/hole/forward gap: restart FFmpeg at this segment.
                let seq = self.spawn_locked(&mut state, segment).await?;
                owned_seq = Some(seq);
                waiting_seq = None;
                drop(state);
                if Instant::now() >= deadline {
                    return Err(starting_error(&self.session_id, 500));
                }
                tokio::time::sleep(POLL_INTERVAL).await;
                continue;
            }
            // No child is running.
            if state.clean_exit {
                // A run that reached EOF cleanly never produced this segment.
                // Restarting FFmpeg at/after EOF can land on a prior keyframe
                // and emit wrong PTS, so report `end_of_stream` instead; only a
                // missing segment within the produced range is a prune hole.
                let beyond_produced = match state.highest_ready_seg {
                    Some(head) => segment > head,
                    None => true,
                };
                if beyond_produced {
                    return Err(end_of_stream_error(&self.session_id, segment));
                }
            }
            // Never started, parked, failed previous run, or a prune hole:
            // restart FFmpeg at `segment` (`-start_number N` + `-ss N*6`).
            let seq = self.spawn_locked(&mut state, segment).await?;
            owned_seq = Some(seq);
            waiting_seq = None;
            drop(state);
            if Instant::now() >= deadline {
                return Err(starting_error(&self.session_id, 500));
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    }

    /// Sweeper tick at `now_ms`: refresh state, prune behind-playhead segments,
    /// throttle (`SIGSTOP`/`SIGCONT`) and park a child idle for 90 s.
    pub async fn sweep_at(&self, now_ms: i64) {
        let mut state = self.state.lock().await;
        self.refresh_locked(&mut state).await;
        self.prune_locked(&mut state).await;
        if state.child.is_none() {
            return;
        }
        self.throttle_locked(&mut state, true);
        let idle_since = state.last_request_ms.unwrap_or(state.spawned_at_ms);
        if now_ms.saturating_sub(idle_since) >= CHILD_IDLE_TIMEOUT_MS {
            self.park_locked(&mut state).await;
        }
    }

    /// Stop the FFmpeg child (SIGCONT + SIGKILL + wait), release its permit and
    /// mark the session stopped. The caller removes the session directory.
    pub async fn shutdown(&self) {
        let mut state = self.state.lock().await;
        self.kill_child_locked(&mut state, "shutdown").await;
        state.clean_exit = false;
        state.failed_exit = false;
    }

    // -- internals ---------------------------------------------------------

    async fn segment_nonempty(&self, segment: u32) -> bool {
        nonempty_file(&self.segment_path(segment)).await
    }

    async fn init_nonempty(&self) -> bool {
        nonempty_file(&self.dir.join("init.mp4")).await
    }

    fn segment_path(&self, segment: u32) -> PathBuf {
        self.dir.join(format!("seg_{segment:05}.m4s"))
    }

    /// Refresh observed child state, completed-segment set and the incremental
    /// contiguous frontier. Never holds the lock across a wait.
    async fn refresh_locked(&self, state: &mut RunnerState) {
        // 1. Observe a natural child exit (non-blocking).
        let mut natural_exit: Option<bool> = None;
        if let Some(child) = state.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => natural_exit = Some(status.success()),
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(error = %err, session = %self.session_id, "watch transcode child status unavailable");
                }
            }
        }
        if let Some(ok) = natural_exit {
            state.child = None;
            state.child_pid = None;
            state.paused = false;
            state.permit = None;
            state.clean_exit = ok;
            state.failed_exit = !ok;
            state.run_has_output = true;
            tracing::debug!(session = %self.session_id, clean = ok, "watch HLS ffmpeg exited");
        }

        // 2. While FFmpeg runs, its internal playlist lists segments only after
        //    their temp file was renamed into place (`temp_file` makes that
        //    rename atomic). Never re-add a segment that was pruned: only trust
        //    a playlist entry once its final non-empty file exists. Once the
        //    child is gone the directory scan below is authoritative instead
        //    (a stale playlist must not resurrect pruned segments).
        if state.child.is_some()
            && let Ok(text) = tokio::fs::read_to_string(self.dir.join("ffmpeg.m3u8")).await
        {
            let mut playlist_any = false;
            for line in text.lines() {
                if let Some(segment) = parse_segment_token(line) {
                    playlist_any = true;
                    if segment < self.total_segments
                        && !state.complete.contains(&segment)
                        && self.segment_nonempty(segment).await
                    {
                        state.complete.insert(segment);
                    }
                }
            }
            if playlist_any {
                state.run_has_output = true;
            }
        }

        // 3. Once no child is running, trust final segment files on disk (a
        //    clean/forced exit may leave FFmpeg's internal playlist truncated
        //    or absent). `temp_file` guarantees final names are complete.
        if state.child.is_none()
            && let Ok(mut entries) = tokio::fs::read_dir(&self.dir).await
        {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                let Some(segment) = parse_segment_token(&name) else {
                    continue;
                };
                if segment >= self.total_segments {
                    continue;
                }
                if let Ok(meta) = entry.metadata().await
                    && meta.is_file()
                    && meta.len() > 0
                {
                    state.complete.insert(segment);
                }
            }
        }

        // 4. Advance the contiguous frontier incrementally from `highest + 1`
        //    (or `active_start_seg` when nothing is known yet). Pruning older
        //    segments below the playhead must not reset it; a segment only
        //    counts while its final file still exists non-empty.
        loop {
            let next = match state.highest_ready_seg {
                Some(head) => head.saturating_add(1),
                None => state.active_start_seg,
            };
            if next >= self.total_segments || !state.complete.contains(&next) {
                break;
            }
            if !self.segment_nonempty(next).await {
                state.complete.remove(&next);
                break;
            }
            state.highest_ready_seg = Some(next);
            if next == u32::MAX {
                break;
            }
        }

        // 5. `init.mp4` is written in place; only expose it once the current
        //    run produced output (playlist entry / exited) or the child is gone.
        state.init_ready =
            self.init_nonempty().await && (state.run_has_output || state.child.is_none());
    }

    /// Delete segments with `K + 8 < last_requested_seg` (strictly below the
    /// 8-segment behind-playhead window). Never touches `init.mp4`.
    async fn prune_locked(&self, state: &mut RunnerState) {
        let last_requested = state.last_requested_seg;
        let stale: Vec<u32> = state
            .complete
            .iter()
            .copied()
            .filter(|segment| segment.saturating_add(PRUNE_KEEP_BEHIND_SEGS) < last_requested)
            .collect();
        for segment in stale {
            state.complete.remove(&segment);
            match tokio::fs::remove_file(self.segment_path(segment)).await {
                Ok(()) => {
                    tracing::debug!(session = %self.session_id, segment, "pruned HLS segment behind playhead");
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    tracing::warn!(error = %err, session = %self.session_id, segment, "prune HLS segment");
                }
            }
        }
    }

    /// Apply throttle state. `allow_stop` is true only on the 1 s sweeper
    /// tick; request paths only ever resume a paused child.
    fn throttle_locked(&self, state: &mut RunnerState, allow_stop: bool) {
        let Some(pid) = state.child_pid else {
            return;
        };
        if state.child.is_none() {
            return;
        }
        let Some(_head) = state.highest_ready_seg else {
            if state.paused {
                self.resume_locked(state, pid);
            }
            return;
        };
        let ahead = state.ahead();
        if state.paused {
            if ahead <= THROTTLE_CONT_AHEAD_SEGS {
                self.resume_locked(state, pid);
            }
        } else if allow_stop && ahead >= THROTTLE_STOP_AHEAD_SEGS {
            match send_signal(pid, libc::SIGSTOP) {
                Ok(()) => {
                    state.paused = true;
                    tracing::debug!(session = %self.session_id, pid, ahead, "watch HLS ffmpeg throttled (SIGSTOP)");
                }
                Err(err) => {
                    tracing::warn!(error = %err, session = %self.session_id, pid, "SIGSTOP ffmpeg child");
                }
            }
        }
    }

    fn resume_locked(&self, state: &mut RunnerState, pid: u32) {
        match send_signal(pid, libc::SIGCONT) {
            Ok(()) => {
                state.paused = false;
                tracing::debug!(session = %self.session_id, pid, "watch HLS ffmpeg resumed (SIGCONT)");
            }
            Err(err) => {
                // The child most likely exited; the next refresh observes it.
                tracing::warn!(error = %err, session = %self.session_id, pid, "SIGCONT ffmpeg child");
                state.paused = false;
            }
        }
    }

    /// SIGCONT (if paused) + SIGKILL + bounded wait for the current child,
    /// releasing its semaphore permit. Used by park, restart and shutdown.
    async fn kill_child_locked(&self, state: &mut RunnerState, why: &str) {
        let child = state.child.take();
        let pid = state.child_pid.take();
        let was_paused = state.paused;
        let permit = state.permit.take();
        state.paused = false;
        if let Some(mut child) = child {
            if let Some(pid) = pid {
                if was_paused && let Err(err) = send_signal(pid, libc::SIGCONT) {
                    tracing::debug!(error = %err, session = %self.session_id, "{why}: SIGCONT before kill");
                }
                if let Err(err) = send_signal(pid, libc::SIGKILL) {
                    tracing::debug!(error = %err, session = %self.session_id, "{why}: SIGKILL ffmpeg child");
                }
            }
            if let Err(err) = child.start_kill() {
                tracing::debug!(error = %err, session = %self.session_id, "{why}: start_kill ffmpeg child");
            }
            match tokio::time::timeout(KILL_WAIT, child.wait()).await {
                Ok(Ok(_status)) => {}
                Ok(Err(err)) => {
                    tracing::debug!(error = %err, session = %self.session_id, "{why}: wait for ffmpeg child");
                }
                Err(_) => {
                    tracing::warn!(session = %self.session_id, "{why}: ffmpeg child did not exit in time");
                }
            }
        }
        drop(permit);
    }

    /// Park an idle child: kill + release permit + clean partial `.tmp` files,
    /// keeping session metadata, `init.mp4` and completed segments.
    async fn park_locked(&self, state: &mut RunnerState) {
        self.kill_child_locked(state, "child idle park").await;
        state.clean_exit = false;
        state.failed_exit = false;
        self.remove_temp_artifacts().await;
        tracing::debug!(session = %self.session_id, "watch HLS ffmpeg parked after idle timeout");
    }

    /// Remove partial FFmpeg temp artifacts (`*.tmp`) and the internal playlist
    /// before a new run; completed segments and `init.mp4` are preserved.
    async fn remove_temp_artifacts(&self) {
        if let Ok(mut entries) = tokio::fs::read_dir(&self.dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                let is_artifact =
                    name == "ffmpeg.m3u8" || name == "ffmpeg.m3u8.tmp" || name.ends_with(".tmp");
                if !is_artifact {
                    continue;
                }
                let path = entry.path();
                if let Err(err) = tokio::fs::remove_file(&path).await
                    && err.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::debug!(error = %err, session = %self.session_id, "remove transcode run artifact");
                }
            }
        }
    }

    /// Spawn a fresh FFmpeg run at `start_seg` (`-start_number N` + `-ss N*6`).
    /// Kills any previous child first, then re-acquires the capacity permit.
    async fn spawn_locked(&self, state: &mut RunnerState, start_seg: u32) -> AppResult<u64> {
        // 1. Stop the previous child (SIGCONT before SIGKILL) and release its
        //    permit before re-acquiring a slot for the new run.
        self.kill_child_locked(state, "restart").await;
        state.clean_exit = false;
        state.failed_exit = false;

        // 2. Acquire the bounded copy/encode permit (at-capacity is a typed 503).
        let (sem, limit) = if self.heavy {
            (&self.encode_sem, ENCODE_CONCURRENCY)
        } else {
            (&self.copy_sem, COPY_CONCURRENCY)
        };
        let permit = match Arc::clone(sem).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => return Err(at_capacity_error(&self.session_id, limit)),
        };

        // 3. Fresh FFmpeg log (stdout + stderr) and clean stale run artifacts.
        let log_path = self.dir.join("ffmpeg.log");
        let log_file = match tokio::fs::File::create(&log_path).await {
            Ok(file) => file,
            Err(err) => {
                drop(permit);
                tracing::error!(error = %err, session = %self.session_id, "create transcode log");
                return Err(AppError::internal("failed to prepare transcode session"));
            }
        };
        let log_std = log_file.into_std().await;
        let stderr = match log_std.try_clone() {
            Ok(handle) => handle,
            Err(err) => {
                drop(permit);
                tracing::error!(error = %err, session = %self.session_id, "clone transcode log handle");
                return Err(AppError::internal("failed to prepare transcode session"));
            }
        };
        self.remove_temp_artifacts().await;

        // 4. Spawn `ffmpeg -start_number N -ss N*6 ...`.
        let dir = self.dir.to_string_lossy().into_owned();
        let args = ffmpeg::build_hls_ffmpeg_args_at(&self.plan, &dir, start_seg);
        let mut command = Command::new(ffmpeg::ffmpeg_bin());
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log_std))
            .stderr(Stdio::from(stderr))
            .kill_on_drop(true);
        match command.spawn() {
            Ok(child) => {
                state.child_pid = child.id();
                state.child = Some(child);
                state.permit = Some(permit);
                state.paused = false;
                state.active_start_seg = start_seg;
                state.highest_ready_seg = None;
                state.init_ready = false;
                state.run_has_output = false;
                state.clean_exit = false;
                state.failed_exit = false;
                state.spawned_at_ms = now_ms();
                state.run_seq = state.run_seq.wrapping_add(1);
                if state.start_history.len() >= MAX_START_HISTORY {
                    state.start_history.remove(0);
                }
                state.start_history.push(start_seg);
                tracing::debug!(
                    session = %self.session_id,
                    start_seg,
                    start_ms = ffmpeg::segment_start_ms(start_seg),
                    "watch HLS ffmpeg started (on-demand)"
                );
                Ok(state.run_seq)
            }
            Err(err) => {
                drop(permit);
                if err.kind() == std::io::ErrorKind::NotFound {
                    return Err(AppError::new(
                        ErrorCode::ServiceUnavailable,
                        "ffmpeg is not available on this server",
                    )
                    .with_details(serde_json::json!({
                        "session_id": self.session_id,
                        "missing": "ffmpeg",
                        "state": "unavailable",
                    })));
                }
                tracing::error!(error = %err, session = %self.session_id, "spawn ffmpeg");
                Err(AppError::new(
                    ErrorCode::ServiceUnavailable,
                    "failed to start transcode process",
                )
                .with_details(serde_json::json!({
                    "session_id": self.session_id,
                    "retry_after_ms": 1000,
                    "state": "spawn_failed",
                })))
            }
        }
    }
}

/// 404 for a segment index outside the declared VOD playlist.
fn segment_not_found() -> AppError {
    AppError::not_found("HLS resource not found")
}

/// Typed 404 for a declared final segment that a clean FFmpeg run never
/// produced (e.g. video ends at a 6 s boundary while the container duration
/// carries a larger audio tail). Distinct from `state = "expired"`: clients
/// should treat it as end-of-stream, not renegotiate.
fn end_of_stream_error(session_id: &str, segment: u32) -> AppError {
    AppError::not_found("HLS segment is beyond the encoded end of stream").with_details(
        serde_json::json!({
            "session_id": session_id,
            "segment_index": segment,
            "state": "end_of_stream",
        }),
    )
}

/// Whether `path` is an existing non-empty regular file.
async fn nonempty_file(path: &Path) -> bool {
    match tokio::fs::metadata(path).await {
        Ok(meta) => meta.is_file() && meta.len() > 0,
        Err(_) => false,
    }
}

/// Send a signal to an FFmpeg child through `kill(2)`.
fn send_signal(pid: u32, signal: i32) -> std::io::Result<()> {
    let pid = libc::pid_t::try_from(pid).map_err(|_| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "process id out of range")
    })?;
    // SAFETY: `kill(2)` receives a validated positive pid and a fixed libc
    // signal constant (SIGSTOP/SIGCONT/SIGKILL); it touches no Rust memory and
    // the single call aliases nothing.
    let rc = unsafe { libc::kill(pid, signal) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}
