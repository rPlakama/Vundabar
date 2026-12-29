//! Native Linux video playback bridge powered by `mpv` JSON IPC.
//!
//! Launches `mpv` as a separate hardware-accelerated native window controlled
//! from the in-app **`mpv` Playback Modal** and mini-dock via `mpv.sock`.
//! Captures `stderr` diagnostics, exposes full track/chapter/speed/volume/delay
//! IPC, handles HLS fallback and `auto_play_next`, and queues failed progress
//! syncs into SQLite `offline_progress_queue`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use vundabar_types::{WatchProgressUpdate, WatchSegmentDto};

use crate::client::{ApiClientError, VundabarClient};
use crate::prefs::MpvPrefs;
use crate::protocol::{MpvChapter, MpvTrack, NowPlayingState};

const STDERR_RING_CAP: usize = 32;
const PROGRESS_RETRY_CAP: usize = 64;
const IPC_EVENT_SKIP_LIMIT: usize = 64;

struct MpvIpcConn {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    next_req_id: u32,
}

impl MpvIpcConn {
    async fn connect(ipc_path: &Path) -> Result<Self, String> {
        let stream = UnixStream::connect(ipc_path)
            .await
            .map_err(|e| format!("connect mpv ipc: {e}"))?;
        let (read_half, write_half) = stream.into_split();
        Ok(Self {
            reader: BufReader::new(read_half),
            writer: write_half,
            next_req_id: 1,
        })
    }

    fn alloc_req_id(&mut self) -> u32 {
        let id = self.next_req_id;
        self.next_req_id = self.next_req_id.wrapping_add(1);
        if self.next_req_id == 0 {
            self.next_req_id = 1;
        }
        id
    }

    async fn write_line(&mut self, line: &str) -> Result<(), String> {
        self.writer
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("write mpv ipc: {e}"))?;
        self.writer
            .write_all(b"\n")
            .await
            .map_err(|e| format!("write mpv newline: {e}"))?;
        self.writer
            .flush()
            .await
            .map_err(|e| format!("flush mpv ipc: {e}"))?;
        Ok(())
    }

    /// Generic typed `get_property` IPC helper (`/inherit` deduplication).
    /// Returns `Err` only on transport/EOF/timeout failure so callers know to reconnect.
    async fn get_property<T: DeserializeOwned>(&mut self, prop: &str) -> Result<Option<T>, String> {
        let req_id = self.alloc_req_id();
        let msg = format!(r#"{{"command":["get_property","{prop}"],"request_id":{req_id}}}"#);
        self.write_line(&msg).await?;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        let mut line = String::new();
        for _ in 0..IPC_EVENT_SKIP_LIMIT {
            line.clear();
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(format!("mpv ipc timeout reading {prop}"));
            }
            let n = tokio::time::timeout(remaining, self.reader.read_line(&mut line))
                .await
                .map_err(|_| format!("mpv ipc timeout reading {prop}"))?
                .map_err(|e| format!("read mpv ipc: {e}"))?;
            if n == 0 {
                return Err("mpv ipc disconnected (EOF)".to_owned());
            }
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&line)
                && val.get("request_id").and_then(|v| v.as_u64()) == Some(u64::from(req_id))
            {
                let Some(data) = val.get("data") else {
                    return Ok(None);
                };
                return Ok(serde_json::from_value(data.clone()).ok());
            }
        }
        Err(format!("mpv ipc exceeded event skip limit for {prop}"))
    }
}

#[derive(Debug, Clone)]
struct PendingProgress {
    item_id: i64,
    update: WatchProgressUpdate,
}

#[derive(Default)]
struct ProgressRetryQueue {
    items: VecDeque<PendingProgress>,
}

impl ProgressRetryQueue {
    /// Enqueue or coalesce the latest progress update for `item_id`, keeping memory bounded.
    fn push(&mut self, item_id: i64, update: WatchProgressUpdate) {
        if let Some(existing) = self.items.iter_mut().find(|p| p.item_id == item_id) {
            let watched = update.watched.or(existing.update.watched);
            existing.update = update;
            existing.update.watched = watched;
            return;
        }
        if self.items.len() >= PROGRESS_RETRY_CAP {
            let _ = self.items.pop_front();
        }
        self.items.push_back(PendingProgress { item_id, update });
    }

    fn drain_all(&mut self) -> Vec<PendingProgress> {
        self.items.drain(..).collect()
    }

    fn requeue_front(&mut self, entries: Vec<PendingProgress>) {
        for entry in entries.into_iter().rev() {
            if self.items.iter().any(|p| p.item_id == entry.item_id) {
                continue;
            }
            if self.items.len() >= PROGRESS_RETRY_CAP {
                // Keep newer entries already queued and drop older failed ones.
                continue;
            }
            self.items.push_front(entry);
        }
    }

    fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

struct ActiveSession {
    item_id: i64,
    child: Child,
    state: NowPlayingState,
    stderr_ring: Arc<Mutex<VecDeque<String>>>,
}

/// Parameters for launching one native `mpv` playback session.
pub struct PlayLaunch {
    pub item_id: i64,
    pub title: String,
    pub stream_url: String,
    pub auth_header: Option<String>,
    pub start_secs: f64,
    pub playback_mode: String,
    pub fallback_hls_url: Option<String>,
    pub chapters: Vec<MpvChapter>,
    pub skip_segments: Vec<WatchSegmentDto>,
    pub next_item_id: Option<i64>,
    pub next_item_title: Option<String>,
    pub auto_play_next: bool,
    pub mpv_prefs: MpvPrefs,
    pub preferred_audio_lang: Option<String>,
    pub preferred_sub_lang: Option<String>,
    pub initial_aid: Option<i32>,
    pub initial_sid: Option<i32>,
}

/// Core-owned native `mpv` playback manager.
#[derive(Clone)]
pub struct DesktopPlayer {
    ipc_path: PathBuf,
    session: Arc<Mutex<Option<ActiveSession>>>,
    ipc: Arc<Mutex<Option<MpvIpcConn>>>,
    progress_retries: Arc<Mutex<ProgressRetryQueue>>,
}

impl DesktopPlayer {
    /// Create a player controller storing its private `mpv.sock` under `config_dir`.
    #[must_use]
    pub fn new(config_dir: &Path) -> Self {
        Self {
            ipc_path: config_dir.join("mpv.sock"),
            session: Arc::new(Mutex::new(None)),
            ipc: Arc::new(Mutex::new(None)),
            progress_retries: Arc::new(Mutex::new(ProgressRetryQueue::default())),
        }
    }

    /// Snapshot the current playback state, if a video is running.
    pub async fn now_playing(&self) -> Option<NowPlayingState> {
        self.session.lock().await.as_ref().map(|s| s.state.clone())
    }

    /// Launch `mpv` with hardware decoding, auth headers, prefs, and IPC control.
    pub async fn play(
        &self,
        client: VundabarClient,
        launch: PlayLaunch,
        on_update: Arc<dyn Fn(Option<NowPlayingState>) + Send + Sync>,
        on_auto_next: Arc<dyn Fn(i64) + Send + Sync>,
    ) -> Result<NowPlayingState, String> {
        self.stop().await;
        let _ = tokio::fs::remove_file(&self.ipc_path).await;

        let prefs = launch.mpv_prefs.clamped();
        let mut cmd = Command::new("mpv");
        cmd.arg(if prefs.hwdec {
            "--hwdec=auto-safe"
        } else {
            "--hwdec=no"
        })
        .arg("--force-window=immediate")
        .arg(format!("--volume={:.0}", prefs.default_volume))
        .arg(format!("--speed={:.2}", prefs.default_speed))
        .arg(format!("--sub-scale={:.2}", prefs.subtitle_scale))
        .arg(format!("--force-media-title={}", launch.title))
        .arg(format!("--input-ipc-server={}", self.ipc_path.display()))
        .arg("--no-terminal");

        if launch.start_secs > 3.0 {
            cmd.arg(format!("--start={:.1}", launch.start_secs));
        }
        if let Some(ref lang) = launch.preferred_audio_lang
            && !lang.is_empty()
        {
            cmd.arg(format!("--alang={lang}"));
        }
        if let Some(ref lang) = launch.preferred_sub_lang
            && !lang.is_empty()
        {
            cmd.arg(format!("--slang={lang}"));
        }
        if let Some(aid) = launch.initial_aid {
            cmd.arg(format!("--aid={aid}"));
        }
        if let Some(sid) = launch.initial_sid {
            cmd.arg(format!("--sid={sid}"));
        }
        if let Some(ref header) = launch.auth_header {
            cmd.arg(format!("--http-header-fields={header}"));
        }
        cmd.arg(&launch.stream_url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to launch mpv (is mpv installed?): {e}"))?;

        let stderr_ring = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_RING_CAP)));
        if let Some(stderr) = child.stderr.take() {
            let ring = Arc::clone(&stderr_ring);
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let mut guard = ring.lock().await;
                    if guard.len() >= STDERR_RING_CAP {
                        let _ = guard.pop_front();
                    }
                    guard.push_back(line);
                }
            });
        }

        let initial = NowPlayingState {
            item_id: launch.item_id,
            title: launch.title,
            paused: false,
            position_ms: (launch.start_secs * 1000.0).max(0.0) as i64,
            duration_ms: 0,
            volume: prefs.default_volume,
            muted: false,
            speed: prefs.default_speed,
            sub_delay_secs: 0.0,
            audio_tracks: Vec::new(),
            sub_tracks: Vec::new(),
            selected_aid: None,
            selected_sid: None,
            chapters: launch.chapters,
            current_chapter: None,
            skip_segments: launch.skip_segments,
            playback_mode: launch.playback_mode,
            fallback_hls_url: launch.fallback_hls_url,
            next_item_id: launch.next_item_id,
            next_item_title: launch.next_item_title,
            auto_play_next: launch.auto_play_next,
            last_error: None,
        };

        {
            let mut guard = self.session.lock().await;
            *guard = Some(ActiveSession {
                item_id: launch.item_id,
                child,
                state: initial.clone(),
                stderr_ring,
            });
        }
        on_update(Some(initial.clone()));

        let player = self.clone();
        let item_id = launch.item_id;
        tokio::spawn(async move {
            player
                .poll_loop(client, item_id, on_update, on_auto_next)
                .await;
        });

        Ok(initial)
    }

    pub async fn toggle_pause(&self) -> Result<(), String> {
        self.send_cmd(serde_json::json!({"command": ["cycle", "pause"]}))
            .await
    }

    pub async fn seek_relative(&self, delta_secs: f64) -> Result<(), String> {
        self.send_cmd(serde_json::json!({"command": ["seek", delta_secs, "relative"]}))
            .await
    }

    pub async fn seek_absolute(&self, pos_secs: f64) -> Result<(), String> {
        self.send_cmd(serde_json::json!({"command": ["seek", pos_secs.max(0.0), "absolute"]}))
            .await
    }

    pub async fn set_audio_track(&self, aid: i64) -> Result<(), String> {
        self.send_cmd(serde_json::json!({"command": ["set_property", "aid", aid]}))
            .await
    }

    pub async fn set_subtitle_track(&self, sid: i64) -> Result<(), String> {
        if sid <= 0 {
            self.send_cmd(serde_json::json!({"command": ["set_property", "sid", "no"]}))
                .await
        } else {
            self.send_cmd(serde_json::json!({"command": ["set_property", "sid", sid]}))
                .await
        }
    }

    pub async fn set_subtitle_delay(&self, delay_secs: f64) -> Result<(), String> {
        self.send_cmd(serde_json::json!({"command": ["set_property", "sub-delay", delay_secs]}))
            .await
    }

    pub async fn set_speed(&self, speed: f64) -> Result<(), String> {
        self.send_cmd(
            serde_json::json!({"command": ["set_property", "speed", speed.clamp(0.5, 3.0)]}),
        )
        .await
    }

    pub async fn set_volume(&self, volume: f64) -> Result<(), String> {
        self.send_cmd(
            serde_json::json!({"command": ["set_property", "volume", volume.clamp(0.0, 150.0)]}),
        )
        .await
    }

    pub async fn toggle_mute(&self) -> Result<(), String> {
        self.send_cmd(serde_json::json!({"command": ["cycle", "mute"]}))
            .await
    }

    pub async fn jump_chapter(&self, chapter_idx: i64) -> Result<(), String> {
        self.send_cmd(
            serde_json::json!({"command": ["set_property", "chapter", chapter_idx.max(0)]}),
        )
        .await
    }

    pub async fn load_stream(&self, url: &str) -> Result<(), String> {
        self.send_cmd(serde_json::json!({"command": ["loadfile", url, "replace"]}))
            .await
    }

    pub async fn stop(&self) {
        let _ = self
            .send_cmd(serde_json::json!({"command": ["quit"]}))
            .await;
        *self.ipc.lock().await = None;
        let mut guard = self.session.lock().await;
        if let Some(mut sess) = guard.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), sess.child.wait()).await;
            let _ = sess.child.kill().await;
        }
        let _ = tokio::fs::remove_file(&self.ipc_path).await;
    }

    async fn send_cmd(&self, value: serde_json::Value) -> Result<(), String> {
        let line = serde_json::to_string(&value).map_err(|e| format!("encode mpv cmd: {e}"))?;
        let mut guard = self.ipc.lock().await;
        if guard.is_none() {
            *guard = Some(MpvIpcConn::connect(&self.ipc_path).await?);
        }
        if let Some(conn) = guard.as_mut()
            && conn.write_line(&line).await.is_ok()
        {
            return Ok(());
        }
        // Connection dropped — reconnect once and retry.
        *guard = None;
        let mut conn = MpvIpcConn::connect(&self.ipc_path).await?;
        conn.write_line(&line).await?;
        *guard = Some(conn);
        Ok(())
    }

    async fn query_state(&self) -> Result<PolledMpv, String> {
        let mut guard = self.ipc.lock().await;
        if guard.is_none() {
            *guard = Some(MpvIpcConn::connect(&self.ipc_path).await?);
        }
        let res = match guard.as_mut() {
            Some(conn) => query_mpv_state(conn).await,
            None => return Err("mpv ipc unavailable".to_owned()),
        };
        if res.is_err() {
            *guard = None;
        }
        res
    }

    async fn flush_progress_retries(&self, client: &VundabarClient) -> bool {
        let pending = {
            let mut queue = self.progress_retries.lock().await;
            if queue.is_empty() {
                return true;
            }
            queue.drain_all()
        };
        let mut iter = pending.into_iter();
        let mut remaining = Vec::new();
        let mut reachable = true;
        for entry in &mut iter {
            match client
                .watch_update_progress(entry.item_id, &entry.update)
                .await
            {
                Ok(_) => {}
                Err(err) => {
                    eprintln!(
                        "vundabar-desktop: failed to retry watch progress for item {}: {err}",
                        entry.item_id
                    );
                    let is_transport = matches!(err, ApiClientError::Transport(_));
                    remaining.push(entry);
                    if is_transport {
                        reachable = false;
                        remaining.extend(iter);
                        break;
                    }
                }
            }
        }
        if !remaining.is_empty() {
            self.progress_retries.lock().await.requeue_front(remaining);
        }
        reachable
    }

    async fn sync_watch_progress(
        &self,
        client: &VundabarClient,
        item_id: i64,
        pos_ms: i64,
        dur_ms: i64,
        watched: Option<bool>,
    ) {
        let update = WatchProgressUpdate {
            position_ms: pos_ms,
            duration_ms: (dur_ms > 0).then_some(dur_ms),
            watched,
            client_updated_at: None,
            force_reset: None,
        };
        if !self.flush_progress_retries(client).await {
            eprintln!(
                "vundabar-desktop: server unreachable; queuing watch progress for item {item_id} at {pos_ms}ms"
            );
            self.progress_retries.lock().await.push(item_id, update);
            return;
        }
        if let Err(err) = client.watch_update_progress(item_id, &update).await {
            eprintln!(
                "vundabar-desktop: failed to sync watch progress for item {item_id} at {pos_ms}ms: {err}"
            );
            self.progress_retries.lock().await.push(item_id, update);
        }
    }

    async fn poll_loop(
        &self,
        client: VundabarClient,
        item_id: i64,
        on_update: Arc<dyn Fn(Option<NowPlayingState>) + Send + Sync>,
        on_auto_next: Arc<dyn Fn(i64) + Send + Sync>,
    ) {
        let mut last_sync = Instant::now();
        let mut last_pos_ms: i64 = 0;
        let mut last_dur_ms: i64 = 0;
        let mut eof_hit = false;
        let mut next_candidate: Option<i64> = None;

        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let exit_status = {
                let mut guard = self.session.lock().await;
                match guard.as_mut() {
                    Some(sess) if sess.item_id == item_id => match sess.child.try_wait() {
                        Ok(Some(st)) => Some(st),
                        Ok(None) => None,
                        Err(_) => return,
                    },
                    _ => return,
                }
            };
            if let Some(status) = exit_status {
                if !status.success() && !eof_hit {
                    let msg = self.last_stderr_line(item_id).await;
                    let mut guard = self.session.lock().await;
                    if let Some(sess) = guard.as_mut().filter(|s| s.item_id == item_id) {
                        sess.state.last_error =
                            Some(msg.unwrap_or_else(|| format!("mpv exited with {status}")));
                        on_update(Some(sess.state.clone()));
                    }
                }
                break;
            }

            if let Ok(polled) = self.query_state().await {
                last_pos_ms = polled.pos_ms;
                last_dur_ms = polled.dur_ms;
                if polled.eof_reached {
                    eof_hit = true;
                }
                let updated = {
                    let mut guard = self.session.lock().await;
                    if let Some(sess) = guard.as_mut().filter(|s| s.item_id == item_id) {
                        sess.state.position_ms = polled.pos_ms;
                        sess.state.duration_ms = polled.dur_ms;
                        sess.state.paused = polled.paused;
                        sess.state.volume = polled.volume;
                        sess.state.muted = polled.muted;
                        sess.state.speed = polled.speed;
                        sess.state.sub_delay_secs = polled.sub_delay;
                        sess.state.selected_aid = polled.aid;
                        sess.state.selected_sid = polled.sid;
                        sess.state.current_chapter = polled.chapter;
                        if !polled.tracks.is_empty() {
                            sess.state.audio_tracks = polled
                                .tracks
                                .iter()
                                .filter(|t| t.kind == "audio")
                                .cloned()
                                .collect();
                            sess.state.sub_tracks = polled
                                .tracks
                                .iter()
                                .filter(|t| t.kind == "sub")
                                .cloned()
                                .collect();
                        }
                        if !polled.chapters.is_empty() && sess.state.chapters.is_empty() {
                            sess.state.chapters = polled.chapters;
                        }
                        if eof_hit && sess.state.auto_play_next {
                            next_candidate = sess.state.next_item_id;
                        }
                        Some(sess.state.clone())
                    } else {
                        None
                    }
                };
                if let Some(st) = updated {
                    on_update(Some(st));
                }
                if last_sync.elapsed() >= Duration::from_secs(10) && last_pos_ms > 0 {
                    last_sync = Instant::now();
                    self.sync_watch_progress(&client, item_id, last_pos_ms, last_dur_ms, None)
                        .await;
                }
            }
        }

        if last_pos_ms > 0 {
            let watched = if eof_hit || last_dur_ms > 0 {
                let ratio = if last_dur_ms > 0 {
                    (last_pos_ms as f64) / (last_dur_ms as f64)
                } else {
                    0.0
                };
                (eof_hit || ratio >= 0.92).then_some(true)
            } else {
                None
            };
            self.sync_watch_progress(&client, item_id, last_pos_ms, last_dur_ms, watched)
                .await;
        }

        let is_current = {
            let mut guard = self.session.lock().await;
            if guard.as_ref().is_some_and(|s| s.item_id == item_id) {
                *guard = None;
                true
            } else {
                false
            }
        };
        if is_current {
            *self.ipc.lock().await = None;
            let _ = tokio::fs::remove_file(&self.ipc_path).await;
            on_update(None);
        }

        if let Some(next_id) = next_candidate {
            on_auto_next(next_id);
        }
    }

    async fn last_stderr_line(&self, item_id: i64) -> Option<String> {
        let ring = self
            .session
            .lock()
            .await
            .as_ref()
            .filter(|s| s.item_id == item_id)
            .map(|s| Arc::clone(&s.stderr_ring))?;
        let guard = ring.lock().await;
        guard.back().cloned()
    }
}

struct PolledMpv {
    pos_ms: i64,
    dur_ms: i64,
    paused: bool,
    volume: f64,
    muted: bool,
    speed: f64,
    sub_delay: f64,
    aid: Option<i64>,
    sid: Option<i64>,
    chapter: Option<i64>,
    eof_reached: bool,
    tracks: Vec<MpvTrack>,
    chapters: Vec<MpvChapter>,
}

async fn query_mpv_state(conn: &mut MpvIpcConn) -> Result<PolledMpv, String> {
    let pos: f64 = conn.get_property("time-pos").await?.unwrap_or(0.0);
    let dur: f64 = conn.get_property("duration").await?.unwrap_or(0.0);
    let paused: bool = conn.get_property("pause").await?.unwrap_or(false);
    let volume: f64 = conn.get_property("volume").await?.unwrap_or(100.0);
    let muted: bool = conn.get_property("mute").await?.unwrap_or(false);
    let speed: f64 = conn.get_property("speed").await?.unwrap_or(1.0);
    let sub_delay: f64 = conn.get_property("sub-delay").await?.unwrap_or(0.0);
    let aid: Option<i64> = conn.get_property("aid").await?;
    let sid: Option<i64> = conn.get_property("sid").await?;
    let chapter: Option<i64> = conn.get_property("chapter").await?;
    let eof_reached: bool = conn.get_property("eof-reached").await?.unwrap_or(false);
    let raw_tracks: Option<Vec<serde_json::Value>> = conn.get_property("track-list").await?;
    let raw_chapters: Option<Vec<serde_json::Value>> = conn.get_property("chapter-list").await?;

    Ok(PolledMpv {
        pos_ms: (pos * 1000.0).max(0.0) as i64,
        dur_ms: (dur * 1000.0).max(0.0) as i64,
        paused,
        volume,
        muted,
        speed,
        sub_delay,
        aid,
        sid,
        chapter,
        eof_reached,
        tracks: raw_tracks.map(|v| parse_mpv_tracks(&v)).unwrap_or_default(),
        chapters: raw_chapters
            .map(|v| parse_mpv_chapters(&v))
            .unwrap_or_default(),
    })
}

fn parse_mpv_tracks(items: &[serde_json::Value]) -> Vec<MpvTrack> {
    items
        .iter()
        .filter_map(|v| {
            Some(MpvTrack {
                id: v.get("id")?.as_i64()?,
                kind: v.get("type")?.as_str()?.to_owned(),
                lang: v.get("lang").and_then(|x| x.as_str()).map(str::to_owned),
                title: v.get("title").and_then(|x| x.as_str()).map(str::to_owned),
                codec: v.get("codec").and_then(|x| x.as_str()).map(str::to_owned),
                selected: v.get("selected").and_then(|x| x.as_bool()).unwrap_or(false),
            })
        })
        .collect()
}

fn parse_mpv_chapters(items: &[serde_json::Value]) -> Vec<MpvChapter> {
    items
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let secs = v.get("time").and_then(|x| x.as_f64()).unwrap_or(0.0);
            MpvChapter {
                index: i as i64,
                title: v
                    .get("title")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Chapter {}", i + 1)),
                start_ms: (secs * 1000.0).max(0.0) as i64,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mpv_tracks_and_chapters() {
        let tracks = vec![serde_json::json!({
            "id": 1, "type": "audio", "lang": "jpn", "title": "Japanese", "codec": "flac", "selected": true
        })];
        let parsed = parse_mpv_tracks(&tracks);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].lang.as_deref(), Some("jpn"));
        assert!(parsed[0].selected);

        let chapters = vec![serde_json::json!({"title": "Opening", "time": 90.5})];
        let pch = parse_mpv_chapters(&chapters);
        assert_eq!(pch[0].start_ms, 90_500);
        assert_eq!(pch[0].title, "Opening");
    }

    #[test]
    fn progress_retry_queue_coalesces_and_bounds() {
        let mut q = ProgressRetryQueue::default();
        let mk = |pos_ms, watched| WatchProgressUpdate {
            position_ms: pos_ms,
            duration_ms: Some(100_000),
            watched,
            client_updated_at: None,
            force_reset: None,
        };
        q.push(1, mk(10_000, Some(true)));
        q.push(1, mk(20_000, None));
        let drained = q.drain_all();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].update.position_ms, 20_000);
        assert_eq!(drained[0].update.watched, Some(true));

        for id in 0..(PROGRESS_RETRY_CAP + 10) as i64 {
            q.push(id, mk(id, None));
        }
        let all = q.drain_all();
        assert_eq!(all.len(), PROGRESS_RETRY_CAP);
        assert_eq!(all[0].item_id, 10);
    }
}
