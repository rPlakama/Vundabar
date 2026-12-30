//! HLS transcoding session manager: bounded concurrency, two-tier idle
//! expiry (park the FFmpeg child after 90 s without segment/init requests while
//! keeping lightweight session metadata alive for 30 minutes), and
//! transcode-directory isolation.
//!
//! A session is created (metadata + plan only, no process) when the planner
//! returns an HLS tier. `ffmpeg` is spawned on demand by
//! [`super::vod_runner::VodRunner`] when a segment or init request arrives;
//! all temporary files live strictly under `config.transcode_dir/<session_id>/`
//! (mode `0700`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::Duration;

use dashmap::DashMap;
use tokio::sync::Semaphore;
use vundabar_types::{ErrorCode, MediaSpace, PlaybackSessionDto, PlaybackTier};

use crate::auth::acl::{AuthContext, accessible_library_ids};
use crate::config::Config;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::events::EventBus;
use crate::jobs::JobRegistry;

use super::codec::HwKind;
use super::compat_matrix::{AudioTarget, VideoCompatAction};
use super::vod_runner::{RunnerSnapshot, VodRunner};

/// Session metadata idle timeout: reaped after 30 minutes without any session
/// access (playlist, init/segment request, heartbeat or listing refresh).
///
/// The FFmpeg child itself is parked much earlier (after 90 s without an
/// init/segment request) while the session metadata and on-disk segments stay
/// alive; see [`super::vod_runner::CHILD_IDLE_TIMEOUT_MS`].
pub const SESSION_IDLE_TIMEOUT_MS: i64 = 30 * 60 * 1000;
/// Concurrent stream-copy remux / audio-transcode ffmpeg processes.
pub const COPY_CONCURRENCY: usize = 4;
/// Concurrent hardware/software video-encode ffmpeg processes.
pub const ENCODE_CONCURRENCY: usize = 2;
/// Maximum live session metadata entries retained in memory at once.
pub const MAX_SESSIONS: usize = 32;
const MAX_LOG_TAIL_BYTES: u64 = 4096;
const SWEEP_INTERVAL: Duration = Duration::from_secs(1);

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
    Transcode(AudioTarget),
}

impl AudioMode {
    /// True when the audio track is re-encoded rather than stream-copied.
    #[must_use]
    pub const fn is_transcode(self) -> bool {
        matches!(self, Self::Transcode(_))
    }

    /// RFC 6381 codec string when transcoding audio.
    #[must_use]
    pub fn transcode_codec_string(self) -> String {
        match self {
            Self::Transcode(target) => super::codec::audio_codec_string(target.codec.label())
                .unwrap_or_else(|| "mp4a.40.2".to_owned()),
            Self::Copy => "mp4a.40.2".to_owned(),
        }
    }
}

/// Immutable ffmpeg recipe + player metadata for one HLS session.
#[derive(Debug, Clone)]
pub struct SessionPlan {
    /// Canonical source media path (never written to).
    pub source_path: PathBuf,
    /// Zero-based ordinal among audio streams (`-map 0:a:<ordinal>`).
    pub audio_ordinal: Option<u32>,
    /// Initial resume position in milliseconds. Used to pick the first
    /// on-demand segment (`-start_number N`, `-ss N * 6`); the pre-computed VOD
    /// playlist always starts at segment 0 and `hls_start_ms` is `0`.
    pub start_ms: i64,
    /// Container duration in milliseconds; the VOD playlist segment count and
    /// the runner's end-of-stream guard derive from this.
    pub duration_ms: i64,
    pub video: VideoMode,
    pub audio: AudioMode,
    /// Source video codec (drives `-tag:v hvc1` for HEVC stream copy).
    pub source_video_codec: String,
    /// Selected source audio codec (e.g. `opus` -> `-strict -2` on fMP4 copy).
    pub source_audio_codec: Option<String>,
    /// Output height when transcoding downscales the video.
    pub scale_height: Option<i32>,
    /// Advertised output resolution and bitrate for the master playlist.
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub bandwidth_bps: u64,
    /// RFC 6381 codec string advertised to MediaSource (`None` if unknown).
    pub codecs: Option<String>,
    /// Zero-based ordinal of the embedded image subtitle stream to burn into
    /// the encoded video (`[0:s:<ordinal>]overlay=...`) when the user explicitly
    /// selected a `requires_burn_in` track. `None` for every other plan.
    pub burn_in_subtitle_ordinal: Option<u32>,
    /// Compatibility transform (DV P7→HDR10 strip or HDR/DV→SDR tone mapping).
    pub video_compat: VideoCompatAction,
    /// Optional HLS `VIDEO-RANGE` attribute (`"PQ"` | `"HLG"`).
    pub video_range: Option<String>,
}

/// Session creation input from the planner.
#[derive(Debug, Clone)]
pub struct NewSession {
    pub owner_account_id: i64,
    pub item_id: i64,
    pub library_id: i64,
    pub media_file_id: i64,
    pub tier: PlaybackTier,
    pub plan: SessionPlan,
}

/// One live HLS session (metadata + on-demand FFmpeg runner).
pub struct Session {
    pub id: String,
    pub owner_account_id: i64,
    pub item_id: i64,
    pub library_id: i64,
    pub media_file_id: i64,
    pub tier: PlaybackTier,
    pub created_at: i64,
    /// Session temp directory under `config.transcode_dir` (mode `0700`).
    pub dir: PathBuf,
    pub plan: SessionPlan,
    last_seen_ms: AtomicI64,
    /// On-demand segment runner: single FFmpeg child, throttling, pruning and
    /// init-segment safety for this session.
    pub runner: VodRunner,
}

impl Session {
    /// Refresh the metadata idle timestamp (called on every session access,
    /// including heartbeats — heartbeats do not touch the child idle timer).
    pub fn touch(&self) {
        self.last_seen_ms.store(now_ms(), Ordering::Relaxed);
    }

    /// Last metadata access timestamp in Unix milliseconds.
    #[must_use]
    pub fn last_seen_ms(&self) -> i64 {
        self.last_seen_ms.load(Ordering::Relaxed)
    }

    /// Timestamp at which an idle session's metadata becomes eligible for
    /// reaping (30 minutes after the last access).
    #[must_use]
    pub fn expires_at(&self) -> i64 {
        self.last_seen_ms().saturating_add(SESSION_IDLE_TIMEOUT_MS)
    }

    /// Whether the metadata idle lease expired relative to `now`.
    fn is_expired_at(&self, now: i64) -> bool {
        now.saturating_sub(self.last_seen_ms()) >= SESSION_IDLE_TIMEOUT_MS
    }

    /// Whether the FFmpeg child is currently alive for this session.
    pub async fn running(&self) -> bool {
        self.runner.is_running().await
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
    create_guard: parking_lot::Mutex<()>,
    copy_sem: Arc<Semaphore>,
    encode_sem: Arc<Semaphore>,
    sweeper_started: AtomicBool,
}

impl TranscodeManager {
    /// Construct the manager sharing an existing `Arc<Config>`.
    #[must_use]
    pub fn with_shared_config(
        config: Arc<Config>,
        db: Arc<Db>,
        events: Arc<EventBus>,
        jobs: Arc<JobRegistry>,
    ) -> Self {
        Self {
            inner: Arc::new(ManagerInner {
                config,
                db,
                events,
                jobs,
                sessions: DashMap::new(),
                create_guard: parking_lot::Mutex::new(()),
                copy_sem: Arc::new(Semaphore::new(COPY_CONCURRENCY)),
                encode_sem: Arc::new(Semaphore::new(ENCODE_CONCURRENCY)),
                sweeper_started: AtomicBool::new(false),
            }),
        }
    }

    /// Construct the manager; sessions start on demand when an init/segment
    /// file is requested (never for playlists).
    #[must_use]
    pub fn new(
        config: &Config,
        db: Arc<Db>,
        events: Arc<EventBus>,
        jobs: Arc<JobRegistry>,
    ) -> Self {
        Self::with_shared_config(Arc::new(config.clone()), db, events, jobs)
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
        let now = now_ms();
        if session.is_expired_at(now) {
            // Re-check atomically: a concurrent request may have refreshed it.
            let removed = self
                .inner
                .sessions
                .remove_if(id, |_, live| live.is_expired_at(now));
            if let Some((_, expired)) = removed {
                shutdown_session(&expired).await;
                return None;
            }
            if session.is_expired_at(now) {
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

    /// Reap expired sessions and park idle children using the real clock.
    pub async fn sweep_idle(&self) {
        self.sweep_idle_at(now_ms()).await;
    }

    /// Deterministic sweep hook: reap sessions whose metadata lease expired at
    /// `now_ms`, park children idle for 90 s relative to `now_ms`, and apply
    /// throttle/pruning using that clock reading. Production calls this with
    /// [`now_ms`] every second; integration tests pass a shifted timestamp to
    /// exercise the 90 s child park and 30 min metadata expiry without waiting.
    #[doc(hidden)]
    pub async fn sweep_idle_at(&self, now_ms: i64) {
        self.inner.sweep_idle_at(now_ms).await;
    }

    /// Diagnostic snapshot of one session's runner state (test hook).
    #[doc(hidden)]
    pub async fn runner_snapshot(&self, session_id: &str) -> Option<RunnerSnapshot> {
        if !is_valid_session_id(session_id) {
            return None;
        }
        let session = self
            .inner
            .sessions
            .get(session_id)
            .map(|entry| Arc::clone(entry.value()))?;
        Some(session.runner.snapshot().await)
    }

    /// List sessions visible to `auth` (admins see all; members only sessions
    /// for libraries they can access).
    pub async fn list_sessions(&self, auth: &AuthContext) -> AppResult<Vec<PlaybackSessionDto>> {
        self.inner.list_sessions(auth).await
    }

    /// Borrow one encode semaphore slot for bounded offline download transcoding.
    pub fn try_acquire_encode_permit(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        Arc::clone(&self.inner.encode_sem).try_acquire_owned().ok()
    }
}

impl ManagerInner {
    async fn create_session(self: &Arc<Self>, new: NewSession) -> AppResult<Arc<Session>> {
        self.sweep_idle().await;
        if self.sessions.len() >= MAX_SESSIONS {
            return Err(at_capacity_error("", MAX_SESSIONS));
        }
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
        let plan = new.plan;
        let runner = VodRunner::new(
            id.clone(),
            dir.clone(),
            plan.clone(),
            Arc::clone(&self.copy_sem),
            Arc::clone(&self.encode_sem),
        );
        let session = Arc::new(Session {
            id,
            owner_account_id: new.owner_account_id,
            item_id: new.item_id,
            library_id: new.library_id,
            media_file_id: new.media_file_id,
            tier: new.tier,
            created_at: now,
            dir,
            plan,
            last_seen_ms: AtomicI64::new(now),
            runner,
        });
        let at_capacity = {
            let _guard = self.create_guard.lock();
            if self.sessions.len() >= MAX_SESSIONS {
                true
            } else {
                self.sessions
                    .insert(session.id.clone(), Arc::clone(&session));
                false
            }
        };
        if at_capacity {
            let _ = tokio::fs::remove_dir_all(&session.dir).await;
            return Err(at_capacity_error(&session.id, MAX_SESSIONS));
        }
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
                inner.sweep_idle_at(now_ms()).await;
            }
        });
    }

    async fn sweep_idle(&self) {
        self.sweep_idle_at(now_ms()).await;
    }

    /// Two-tier sweep: metadata expiry (30 min) first, then per-live-session
    /// throttle/prune/child-park (90 s child idle) evaluated at `now`.
    async fn sweep_idle_at(&self, now: i64) {
        let expired: Vec<String> = self
            .sessions
            .iter()
            .filter(|entry| entry.value().is_expired_at(now))
            .map(|entry| entry.key().clone())
            .collect();
        for id in expired {
            // Re-check atomically: a request or heartbeat may have touched it.
            let Some((_, session)) = self
                .sessions
                .remove_if(&id, |_, session| session.is_expired_at(now))
            else {
                continue;
            };
            shutdown_session(&session).await;
        }
        let live: Vec<Arc<Session>> = self
            .sessions
            .iter()
            .map(|entry| Arc::clone(entry.value()))
            .collect();
        for session in live {
            session.runner.sweep_at(now).await;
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

/// Typed 503 returned while a segment/init is still warming up (the runner
/// keeps waiting internally until its bounded timeout).
#[must_use]
pub fn starting_error(session_id: &str, retry_after_ms: u32) -> AppError {
    AppError::new(
        ErrorCode::ServiceUnavailable,
        "transcode is still starting; retry shortly",
    )
    .with_details(serde_json::json!({
        "session_id": session_id,
        "retry_after_ms": retry_after_ms,
        "state": "starting",
    }))
}

/// Typed 503 when all copy/encode slots are busy.
#[must_use]
pub fn at_capacity_error(session_id: &str, limit: usize) -> AppError {
    AppError::new(
        ErrorCode::ServiceUnavailable,
        "transcode capacity reached; retry shortly",
    )
    .with_details(serde_json::json!({
        "session_id": session_id,
        "retry_after_ms": 1000,
        "in_use": limit,
        "state": "at_capacity",
    }))
}

/// Log the tail of a session's ffmpeg log server-side (never sent to clients).
pub async fn log_transcode_failure(session_id: &str, dir: &Path) {
    use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};

    let mut buf = Vec::new();
    if let Ok(mut file) = tokio::fs::File::open(dir.join("ffmpeg.log")).await
        && let Ok(meta) = file.metadata().await
    {
        let start = meta.len().saturating_sub(MAX_LOG_TAIL_BYTES);
        if file.seek(std::io::SeekFrom::Start(start)).await.is_ok() {
            let _ = file.take(MAX_LOG_TAIL_BYTES).read_to_end(&mut buf).await;
        }
    }
    let log = String::from_utf8_lossy(&buf);
    let trimmed = log.trim();
    let count = trimmed.chars().count();
    let tail: String = if count > 400 {
        trimmed.chars().skip(count - 400).collect()
    } else {
        trimmed.to_owned()
    };
    tracing::error!(session = %session_id, log = %tail, "watch HLS transcode process failed");
}

/// Kill the session's ffmpeg process (SIGCONT + SIGKILL + wait), release the
/// semaphore permit, then remove the session directory. Idempotent.
async fn shutdown_session(session: &Session) {
    session.runner.shutdown().await;
    match tokio::fs::remove_dir_all(&session.dir).await {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            tracing::warn!(error = %err, session = %session.id, "remove transcode session directory");
        }
    }
}
