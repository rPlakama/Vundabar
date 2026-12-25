//! HLS transcoding session manager: lazy ffmpeg lifecycle, bounded
//! concurrency, idle reaping and transcode-directory isolation.
//!
//! A session is created (metadata + plan only, no process) when the planner
//! returns an HLS tier. `ffmpeg` is spawned lazily on the first playlist
//! request; all temporary files live strictly under
//! `config.transcode_dir/<session_id>/` (mode `0700`).

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::Duration;

use dashmap::DashMap;
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};
use vundabar_types::{ErrorCode, MediaSpace, PlaybackSessionDto, PlaybackTier};

use crate::auth::acl::{AuthContext, accessible_library_ids};
use crate::config::Config;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::events::EventBus;
use crate::jobs::JobRegistry;

use super::codec::HwKind;

/// Idle timeout before a session is reaped and its temp directory removed.
pub const SESSION_IDLE_TIMEOUT_MS: i64 = 45_000;
/// Concurrent stream-copy remux / audio-transcode ffmpeg processes.
pub const COPY_CONCURRENCY: usize = 4;
/// Concurrent hardware/software video-encode ffmpeg processes.
pub const ENCODE_CONCURRENCY: usize = 2;
const SWEEP_INTERVAL: Duration = Duration::from_secs(2);
const KILL_WAIT: Duration = Duration::from_secs(3);

/// How a session handles the video stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoMode {
    Copy,
    Sw,
    Hw(HwKind),
}

/// How a session handles the selected audio stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioMode {
    Copy,
    Aac,
}

/// Immutable ffmpeg recipe + player metadata for one HLS session.
#[derive(Debug, Clone)]
pub struct SessionPlan {
    /// Canonical source media path (never written to).
    pub source_path: PathBuf,
    /// Zero-based ordinal among audio streams (`-map 0:a:<ordinal>`).
    pub audio_ordinal: Option<u32>,
    /// Start position in milliseconds (`-ss` before `-i` when > 0).
    pub start_ms: i64,
    pub video: VideoMode,
    pub audio: AudioMode,
    /// Source video codec (drives `-tag:v hvc1` for HEVC stream copy).
    pub source_video_codec: String,
    /// Output height when transcoding downscales the video.
    pub scale_height: Option<i32>,
    /// Advertised output resolution and bitrate for the master playlist.
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub bandwidth_bps: u64,
    /// RFC 6381 codec string advertised to MediaSource (`None` if unknown).
    pub codecs: Option<String>,
}

/// Session creation input from the planner.
#[derive(Debug, Clone)]
pub struct NewSession {
    pub item_id: i64,
    pub library_id: i64,
    pub media_file_id: i64,
    pub tier: PlaybackTier,
    pub plan: SessionPlan,
}

/// Observed ffmpeg process state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessState {
    Running,
    ExitedOk,
    ExitedFailed,
}

#[derive(Default)]
struct SessionState {
    child: Option<Child>,
    started: bool,
    exited: bool,
    exit_success: bool,
    permit: Option<OwnedSemaphorePermit>,
}

impl SessionState {
    fn refresh(&mut self) {
        let observed = match self.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(Some(status)) => Some(Ok(status.success())),
                Ok(None) => None,
                Err(err) => {
                    tracing::warn!(error = %err, "watch transcode child status unavailable");
                    Some(Err(()))
                }
            },
            None => None,
        };
        if let Some(outcome) = observed {
            self.child = None;
            self.exited = true;
            self.exit_success = outcome.unwrap_or(false);
            self.permit = None;
        }
    }
}

/// One live HLS session (metadata + lazy ffmpeg process).
pub struct Session {
    pub id: String,
    pub item_id: i64,
    pub library_id: i64,
    pub media_file_id: i64,
    pub tier: PlaybackTier,
    pub created_at: i64,
    /// Session temp directory under `config.transcode_dir` (mode `0700`).
    pub dir: PathBuf,
    pub plan: SessionPlan,
    last_seen_ms: AtomicI64,
    state: Mutex<SessionState>,
}

impl Session {
    /// Refresh the idle timestamp (called on every session access).
    pub fn touch(&self) {
        self.last_seen_ms.store(now_ms(), Ordering::Relaxed);
    }

    /// Last access timestamp in Unix milliseconds.
    #[must_use]
    pub fn last_seen_ms(&self) -> i64 {
        self.last_seen_ms.load(Ordering::Relaxed)
    }

    /// Timestamp at which an idle session becomes eligible for reaping.
    #[must_use]
    pub fn expires_at(&self) -> i64 {
        self.last_seen_ms().saturating_add(SESSION_IDLE_TIMEOUT_MS)
    }

    fn is_expired(&self, now: i64) -> bool {
        now.saturating_sub(self.last_seen_ms()) >= SESSION_IDLE_TIMEOUT_MS
    }

    /// Current process state; `None` while the session has not started yet.
    pub async fn process_state(&self) -> Option<ProcessState> {
        let mut state = self.state.lock().await;
        state.refresh();
        if state.child.is_some() {
            Some(ProcessState::Running)
        } else if state.exited {
            Some(if state.exit_success {
                ProcessState::ExitedOk
            } else {
                ProcessState::ExitedFailed
            })
        } else {
            None
        }
    }

    /// Whether ffmpeg is currently running for this session.
    pub async fn running(&self) -> bool {
        matches!(self.process_state().await, Some(ProcessState::Running))
    }
}

pub struct TranscodeManager {
    inner: Arc<ManagerInner>,
}

struct ManagerInner {
    config: Arc<Config>,
    db: Arc<Db>,
    #[allow(dead_code, reason = "reserved for transcode lifecycle SSE events")]
    events: Arc<EventBus>,
    #[allow(dead_code, reason = "reserved for transcode job progress reporting")]
    jobs: Arc<JobRegistry>,
    sessions: DashMap<String, Arc<Session>>,
    copy_sem: Arc<Semaphore>,
    encode_sem: Arc<Semaphore>,
    sweeper_started: AtomicBool,
}

impl TranscodeManager {
    /// Construct the manager; sessions start lazily when a playlist is fetched.
    #[must_use]
    pub fn new(
        config: &Config,
        db: Arc<Db>,
        events: Arc<EventBus>,
        jobs: Arc<JobRegistry>,
    ) -> Self {
        Self {
            inner: Arc::new(ManagerInner {
                config: Arc::new(config.clone()),
                db,
                events,
                jobs,
                sessions: DashMap::new(),
                copy_sem: Arc::new(Semaphore::new(COPY_CONCURRENCY)),
                encode_sem: Arc::new(Semaphore::new(ENCODE_CONCURRENCY)),
                sweeper_started: AtomicBool::new(false),
            }),
        }
    }

    /// Create a session record + isolated directory; ffmpeg is not spawned yet.
    pub async fn create_session(&self, new: NewSession) -> AppResult<Arc<Session>> {
        self.inner.create_session(new).await
    }

    /// Look up a live session by id (validates the id shape), reject a session
    /// whose idle lease already expired (reaping it immediately), and mark the
    /// returned session as used.
    pub async fn get_session(&self, id: &str) -> Option<Arc<Session>> {
        if !is_valid_session_id(id) {
            return None;
        }
        let session = self
            .inner
            .sessions
            .get(id)
            .map(|entry| Arc::clone(entry.value()))?;
        if session.is_expired(now_ms()) {
            // Re-check atomically: a concurrent request may have refreshed it.
            let removed = self
                .inner
                .sessions
                .remove_if(id, |_, live| live.is_expired(now_ms()));
            if let Some((_, expired)) = removed {
                shutdown_session(&expired).await;
                return None;
            }
            if session.is_expired(now_ms()) {
                return None;
            }
        }
        session.touch();
        Some(session)
    }

    /// Stop and remove one session (idempotent); returns whether it was live.
    pub async fn stop(&self, session: &Arc<Session>) -> bool {
        let removed = self.inner.sessions.remove(&session.id).is_some();
        shutdown_session(session).await;
        removed
    }

    /// Reap idle sessions immediately.
    pub async fn sweep_idle(&self) {
        self.inner.sweep_idle().await;
    }

    /// List sessions visible to `auth` (admins see all; members only sessions
    /// for libraries they can access).
    pub async fn list_sessions(&self, auth: &AuthContext) -> AppResult<Vec<PlaybackSessionDto>> {
        self.inner.list_sessions(auth).await
    }

    /// Spawn ffmpeg for a session if it is not running yet.
    pub async fn ensure_started(&self, session: &Arc<Session>) -> AppResult<()> {
        self.inner.ensure_started(session).await
    }

    /// Borrow one encode semaphore slot for bounded offline download transcoding.
    pub fn try_acquire_encode_permit(&self) -> Option<OwnedSemaphorePermit> {
        Arc::clone(&self.inner.encode_sem).try_acquire_owned().ok()
    }
}

impl ManagerInner {
    async fn create_session(self: &Arc<Self>, new: NewSession) -> AppResult<Arc<Session>> {
        self.sweep_idle().await;
        let transcode_root = &self.config.transcode_dir;
        tokio::fs::create_dir_all(transcode_root).await?;

        let mut id = crate::auth::password::random_token(12)?;
        while self.sessions.contains_key(&id) {
            id = crate::auth::password::random_token(12)?;
        }
        let dir = transcode_root.join(&id);
        // Clear any stale directory with this id (interrupted earlier run).
        match tokio::fs::remove_dir_all(&dir).await {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        tokio::fs::create_dir(&dir).await?;
        {
            use std::os::unix::fs::PermissionsExt as _;
            tokio::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).await?;
        }
        if !crate::paths::path_within(transcode_root, &dir) {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(AppError::internal(
                "transcode session directory escaped the transcode root",
            ));
        }

        let now = now_ms();
        let session = Arc::new(Session {
            id,
            item_id: new.item_id,
            library_id: new.library_id,
            media_file_id: new.media_file_id,
            tier: new.tier,
            created_at: now,
            dir,
            plan: new.plan,
            last_seen_ms: AtomicI64::new(now),
            state: Mutex::new(SessionState::default()),
        });
        self.sessions
            .insert(session.id.clone(), Arc::clone(&session));
        self.ensure_sweeper();
        Ok(session)
    }

    fn ensure_sweeper(self: &Arc<Self>) {
        if self.sweeper_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(SWEEP_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                inner.sweep_idle().await;
            }
        });
    }

    async fn sweep_idle(&self) {
        let now = now_ms();
        let expired: Vec<String> = self
            .sessions
            .iter()
            .filter(|entry| entry.value().is_expired(now))
            .map(|entry| entry.key().clone())
            .collect();
        for id in expired {
            // Re-check atomically: a request may have touched the session.
            let Some((_, session)) = self
                .sessions
                .remove_if(&id, |_, session| session.is_expired(now))
            else {
                continue;
            };
            shutdown_session(&session).await;
        }
    }

    async fn list_sessions(&self, auth: &AuthContext) -> AppResult<Vec<PlaybackSessionDto>> {
        self.sweep_idle().await;
        let allowed: Option<HashSet<i64>> = if auth.is_admin() {
            None
        } else {
            Some(
                accessible_library_ids(&self.db, auth, MediaSpace::Watch)
                    .await?
                    .into_iter()
                    .collect(),
            )
        };
        let sessions: Vec<Arc<Session>> = self
            .sessions
            .iter()
            .map(|entry| Arc::clone(entry.value()))
            .collect();
        let mut out: Vec<PlaybackSessionDto> = Vec::with_capacity(sessions.len());
        for session in sessions {
            if let Some(allowed) = &allowed
                && !allowed.contains(&session.library_id)
            {
                continue;
            }
            let running = session.running().await;
            let last_seen = session.last_seen_ms();
            out.push(PlaybackSessionDto {
                id: session.id.clone(),
                item_id: session.item_id,
                media_file_id: session.media_file_id,
                tier: session.tier,
                created_at: session.created_at,
                last_seen_at: last_seen,
                expires_at: last_seen.saturating_add(SESSION_IDLE_TIMEOUT_MS),
                running,
            });
        }
        out.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(out)
    }

    async fn ensure_started(&self, session: &Arc<Session>) -> AppResult<()> {
        let mut state = session.state.lock().await;
        state.refresh();
        if state.child.is_some() {
            return Ok(());
        }
        if state.started {
            let failed = state.exited && !state.exit_success;
            drop(state);
            if failed {
                log_transcode_failure(session).await;
                return Err(transcode_failed(&session.id));
            }
            // ffmpeg already finished successfully; the caller serves the files.
            return Ok(());
        }

        let heavy = matches!(session.plan.video, VideoMode::Sw | VideoMode::Hw(_));
        let semaphore = if heavy {
            Arc::clone(&self.encode_sem)
        } else {
            Arc::clone(&self.copy_sem)
        };
        let limit = if heavy {
            ENCODE_CONCURRENCY
        } else {
            COPY_CONCURRENCY
        };
        let permit = match semaphore.try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                return Err(AppError::new(
                    ErrorCode::ServiceUnavailable,
                    "transcode capacity reached; retry shortly",
                )
                .with_details(serde_json::json!({
                    "session_id": session.id,
                    "retry_after_ms": 1000,
                    "in_use": limit,
                    "state": "at_capacity",
                })));
            }
        };

        let log_path = session.dir.join("ffmpeg.log");
        let log_file = match tokio::fs::File::create(&log_path).await {
            Ok(file) => file,
            Err(err) => {
                tracing::error!(error = %err, session = %session.id, "create transcode log");
                return Err(AppError::internal("failed to prepare transcode session"));
            }
        };
        let log_std = log_file.into_std().await;
        let stderr = match log_std.try_clone() {
            Ok(handle) => handle,
            Err(err) => {
                tracing::error!(error = %err, session = %session.id, "clone transcode log handle");
                return Err(AppError::internal("failed to prepare transcode session"));
            }
        };

        let args = ffmpeg_args(session);
        let mut command = Command::new("ffmpeg");
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log_std))
            .stderr(Stdio::from(stderr))
            .kill_on_drop(true);
        match command.spawn() {
            Ok(child) => {
                state.child = Some(child);
                state.started = true;
                state.exited = false;
                state.exit_success = false;
                state.permit = Some(permit);
                tracing::debug!(session = %session.id, tier = ?session.tier, "watch HLS transcode started");
                Ok(())
            }
            Err(err) => {
                drop(permit);
                if err.kind() == std::io::ErrorKind::NotFound {
                    return Err(AppError::new(
                        ErrorCode::ServiceUnavailable,
                        "ffmpeg is not available on this server",
                    )
                    .with_details(serde_json::json!({
                        "session_id": session.id,
                        "missing": "ffmpeg",
                        "state": "unavailable",
                    })));
                }
                tracing::error!(error = %err, session = %session.id, "spawn ffmpeg");
                Err(AppError::new(
                    ErrorCode::ServiceUnavailable,
                    "failed to start transcode process",
                )
                .with_details(serde_json::json!({
                    "session_id": session.id,
                    "retry_after_ms": 1000,
                    "state": "spawn_failed",
                })))
            }
        }
    }
}

impl Drop for ManagerInner {
    fn drop(&mut self) {
        // Best-effort synchronous cleanup of session directories; ffmpeg
        // children are killed on drop (`kill_on_drop(true)`).
        for entry in self.sessions.iter() {
            let dir = entry.value().dir.clone();
            if let Err(err) = std::fs::remove_dir_all(&dir)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                tracing::debug!(error = %err, dir = %dir.display(), "remove transcode dir on shutdown");
            }
        }
    }
}

/// Validate a session id shape before any filesystem or map access.
fn is_valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// Typed 503 for a transcode process that failed to produce HLS output.
#[must_use]
pub fn transcode_failed(session_id: &str) -> AppError {
    AppError::new(
        ErrorCode::ServiceUnavailable,
        "transcode failed to produce HLS output",
    )
    .with_details(serde_json::json!({
        "session_id": session_id,
        "retry_after_ms": 1000,
        "state": "failed",
    }))
}

/// Log the tail of the session's ffmpeg log server-side (never sent to clients).
pub async fn log_transcode_failure(session: &Session) {
    let log = tokio::fs::read_to_string(session.dir.join("ffmpeg.log"))
        .await
        .unwrap_or_default();
    let trimmed = log.trim();
    let count = trimmed.chars().count();
    let tail: String = if count > 400 {
        trimmed.chars().skip(count - 400).collect()
    } else {
        trimmed.to_owned()
    };
    tracing::error!(session = %session.id, log = %tail, "watch HLS transcode process failed");
}

/// Kill the session's ffmpeg process (if any), wait for it, then remove the
/// session directory. Idempotent.
async fn shutdown_session(session: &Session) {
    let child = {
        let mut state = session.state.lock().await;
        state.permit = None;
        let child = state.child.take();
        if child.is_none() && state.started {
            state.exited = true;
        }
        child
    };
    if let Some(mut child) = child {
        if let Err(err) = child.start_kill() {
            tracing::debug!(error = %err, session = %session.id, "watch transcode kill request");
        }
        match tokio::time::timeout(KILL_WAIT, child.wait()).await {
            Ok(Ok(_status)) => {}
            Ok(Err(err)) => {
                tracing::debug!(error = %err, session = %session.id, "watch transcode wait failed");
            }
            Err(_) => {
                tracing::warn!(session = %session.id, "watch transcode process did not exit in time");
            }
        }
    }
    match tokio::fs::remove_dir_all(&session.dir).await {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            tracing::warn!(error = %err, session = %session.id, "remove transcode session directory");
        }
    }
}

/// Build the ffmpeg argument vector for a session's plan (everything after
/// `ffmpeg`).
fn ffmpeg_args(session: &Session) -> Vec<String> {
    let plan = &session.plan;
    let dir = session.dir.to_string_lossy().into_owned();
    let mut args: Vec<String> = Vec::new();
    args.extend(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"].map(str::to_owned));
    if matches!(plan.video, VideoMode::Hw(HwKind::Vaapi)) {
        args.extend(["-vaapi_device", "/dev/dri/renderD128"].map(str::to_owned));
    }
    args.extend(["-fflags", "+genpts"].map(str::to_owned));
    if plan.start_ms > 0 {
        args.extend([
            "-ss".to_owned(),
            format!("{}.{:03}", plan.start_ms / 1000, plan.start_ms % 1000),
        ]);
    }
    args.push("-i".to_owned());
    args.push(plan.source_path.to_string_lossy().into_owned());
    args.extend(["-map", "0:V:0"].map(str::to_owned));
    if let Some(ordinal) = plan.audio_ordinal {
        args.push("-map".to_owned());
        args.push(format!("0:a:{ordinal}"));
    }
    args.extend(["-sn", "-dn", "-map_chapters", "-1"].map(str::to_owned));

    match plan.video {
        VideoMode::Copy => {
            args.extend(["-c:v", "copy"].map(str::to_owned));
            if matches!(
                plan.source_video_codec.to_ascii_lowercase().as_str(),
                "hevc" | "h265"
            ) {
                args.extend(["-tag:v", "hvc1"].map(str::to_owned));
            }
        }
        VideoMode::Sw => {
            args.extend(
                [
                    "-c:v",
                    "libx264",
                    "-preset",
                    "veryfast",
                    "-crf",
                    "23",
                    "-pix_fmt",
                    "yuv420p",
                    "-g",
                    "48",
                    "-keyint_min",
                    "48",
                    "-sc_threshold",
                    "0",
                ]
                .map(str::to_owned),
            );
            if let Some(height) = plan.scale_height {
                args.extend(["-vf".to_owned(), format!("scale=-2:{height}")]);
            }
        }
        VideoMode::Hw(kind) => {
            let scale = plan.scale_height.map(|height| format!("scale=-2:{height}"));
            match kind {
                HwKind::Vaapi => {
                    let filter = match scale {
                        Some(scale) => format!("{scale},format=nv12,hwupload"),
                        None => "format=nv12,hwupload".to_owned(),
                    };
                    args.extend([
                        "-vf".to_owned(),
                        filter,
                        "-c:v".to_owned(),
                        "h264_vaapi".to_owned(),
                        "-qp".to_owned(),
                        "23".to_owned(),
                    ]);
                }
                HwKind::Qsv => {
                    if let Some(scale) = scale {
                        args.extend(["-vf".to_owned(), scale]);
                    }
                    args.extend(
                        [
                            "-c:v",
                            "h264_qsv",
                            "-pix_fmt",
                            "nv12",
                            "-preset",
                            "veryfast",
                            "-global_quality",
                            "23",
                        ]
                        .map(str::to_owned),
                    );
                }
                HwKind::Nvenc => {
                    if let Some(scale) = scale {
                        args.extend(["-vf".to_owned(), scale]);
                    }
                    args.extend(
                        [
                            "-c:v",
                            "h264_nvenc",
                            "-pix_fmt",
                            "yuv420p",
                            "-preset",
                            "p4",
                            "-cq",
                            "23",
                            "-b:v",
                            "0",
                        ]
                        .map(str::to_owned),
                    );
                }
            }
        }
    }
    if matches!(plan.video, VideoMode::Hw(_)) {
        args.extend(["-g", "48"].map(str::to_owned));
    }
    if !matches!(plan.video, VideoMode::Copy) {
        args.extend(["-force_key_frames", "expr:gte(t,n_forced*2)"].map(str::to_owned));
    }

    match plan.audio_ordinal {
        Some(_) => match plan.audio {
            AudioMode::Copy => args.extend(["-c:a", "copy"].map(str::to_owned)),
            AudioMode::Aac => {
                args.extend(
                    [
                        "-c:a",
                        "aac",
                        "-b:a",
                        "192k",
                        "-ac",
                        "2",
                        "-af",
                        "aresample=async=1:min_hard_comp=0.100000",
                    ]
                    .map(str::to_owned),
                );
            }
        },
        None => args.push("-an".to_owned()),
    }

    let segment_pattern = format!("{dir}/seg_%05d.m4s");
    let playlist = format!("{dir}/stream.m3u8");
    args.extend(
        [
            "-avoid_negative_ts",
            "make_zero",
            "-f",
            "hls",
            "-hls_time",
            "2",
            "-hls_playlist_type",
            "event",
            "-hls_list_size",
            "0",
            "-hls_segment_type",
            "fmp4",
            "-hls_flags",
            "independent_segments+temp_file",
            "-hls_fmp4_init_filename",
            "init.mp4",
        ]
        .map(str::to_owned),
    );
    args.push("-hls_segment_filename".to_owned());
    args.push(segment_pattern);
    args.push(playlist);
    args
}
