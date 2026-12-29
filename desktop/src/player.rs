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
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter};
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
/// Tauri event name emitted whenever native `mpv` playback state changes.
pub const MPV_STATE_EVENT: &str = "mpv-state";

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
        let buf = format!("{line}\n");
        self.writer
            .write_all(buf.as_bytes())
            .await
            .map_err(|e| format!("write mpv ipc: {e}"))?;
        self.writer
            .flush()
            .await
            .map_err(|e| format!("flush mpv ipc: {e}"))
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

#[derive(Default)]
struct ProgressRetryQueue {
    items: VecDeque<(i64, WatchProgressUpdate)>,
}

impl ProgressRetryQueue {
    fn push(&mut self, item_id: i64, update: WatchProgressUpdate) {
        if let Some((_, existing)) = self.items.iter_mut().find(|(id, _)| *id == item_id) {
            let watched = update.watched.or(existing.watched);
            *existing = WatchProgressUpdate { watched, ..update };
            return;
        }
        if self.items.len() >= PROGRESS_RETRY_CAP {
            let _ = self.items.pop_front();
        }
        self.items.push_back((item_id, update));
    }

    fn drain_all(&mut self) -> Vec<(i64, WatchProgressUpdate)> {
        self.items.drain(..).collect()
    }

    fn requeue_front(&mut self, entries: Vec<(i64, WatchProgressUpdate)>) {
        for (item_id, update) in entries.into_iter().rev() {
            if self.items.len() < PROGRESS_RETRY_CAP
                && !self.items.iter().any(|(id, _)| *id == item_id)
            {
                self.items.push_front((item_id, update));
            }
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
    app_handle: Arc<OnceLock<AppHandle>>,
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
            app_handle: Arc::new(OnceLock::new()),
        }
    }

    /// Attach the Tauri [`AppHandle`] once so state changes push via [`MPV_STATE_EVENT`].
    pub fn set_app_handle(&self, app: AppHandle) {
        let _ = self.app_handle.set(app);
    }

    /// Push a playback state snapshot to WebView listeners when an `AppHandle` is attached.
    pub fn emit_state(&self, state: Option<&NowPlayingState>) {
        if let Some(app) = self.app_handle.get() {
            let _ = app.emit(MPV_STATE_EVENT, state);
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
        for (flag, val) in [
            ("--alang", launch.preferred_audio_lang.as_deref()),
            ("--slang", launch.preferred_sub_lang.as_deref()),
        ] {
            if let Some(v) = val.filter(|s| !s.is_empty()) {
                cmd.arg(format!("{flag}={v}"));
            }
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
        self.emit_state(Some(&initial));

        let item_id = launch.item_id;
        let player = self.clone();
        tokio::spawn(async move {
            player
                .poll_loop(client, item_id, on_update, on_auto_next)
                .await;
        });

        Ok(initial)
    }

    async fn cmd(&self, args: Value) -> Result<(), String> {
        self.send_cmd(json!({ "command": args })).await
    }

    pub async fn toggle_pause(&self) -> Result<(), String> {
        self.cmd(json!(["cycle", "pause"])).await
    }

    pub async fn seek_relative(&self, delta_secs: f64) -> Result<(), String> {
        self.cmd(json!(["seek", delta_secs, "relative"])).await
    }

    pub async fn seek_absolute(&self, pos_secs: f64) -> Result<(), String> {
        self.cmd(json!(["seek", pos_secs.max(0.0), "absolute"]))
            .await
    }

    pub async fn set_audio_track(&self, aid: i64) -> Result<(), String> {
        self.cmd(json!(["set_property", "aid", aid])).await
    }

    pub async fn set_subtitle_track(&self, sid: i64) -> Result<(), String> {
        let val = if sid <= 0 { json!("no") } else { json!(sid) };
        self.cmd(json!(["set_property", "sid", val])).await
    }

    pub async fn set_subtitle_delay(&self, delay_secs: f64) -> Result<(), String> {
        self.cmd(json!(["set_property", "sub-delay", delay_secs]))
            .await
    }

    pub async fn set_speed(&self, speed: f64) -> Result<(), String> {
        self.cmd(json!(["set_property", "speed", speed.clamp(0.5, 3.0)]))
            .await
    }

    pub async fn set_volume(&self, volume: f64) -> Result<(), String> {
        self.cmd(json!(["set_property", "volume", volume.clamp(0.0, 150.0)]))
            .await
    }

    pub async fn toggle_mute(&self) -> Result<(), String> {
        self.cmd(json!(["cycle", "mute"])).await
    }

    pub async fn jump_chapter(&self, chapter_idx: i64) -> Result<(), String> {
        self.cmd(json!(["set_property", "chapter", chapter_idx.max(0)]))
            .await
    }

    pub async fn load_stream(&self, url: &str) -> Result<(), String> {
        self.cmd(json!(["loadfile", url, "replace"])).await
    }

    pub async fn stop(&self) {
        let _ = self.cmd(json!(["quit"])).await;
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
            match client.watch_update_progress(entry.0, &entry.1).await {
                Ok(_) => {}
                Err(err) => {
                    eprintln!("vundabar-desktop: retry progress {} failed: {err}", entry.0);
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
            eprintln!("vundabar-desktop: server unreachable; queued progress {item_id}@{pos_ms}");
            self.progress_retries.lock().await.push(item_id, update);
            return;
        }
        if let Err(err) = client.watch_update_progress(item_id, &update).await {
            eprintln!("vundabar-desktop: progress sync {item_id}@{pos_ms} failed: {err}");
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
                    let err_state = {
                        let mut guard = self.session.lock().await;
                        guard.as_mut().filter(|s| s.item_id == item_id).map(|sess| {
                            sess.state.last_error =
                                Some(msg.unwrap_or_else(|| format!("mpv exited with {status}")));
                            sess.state.clone()
                        })
                    };
                    if let Some(st) = err_state {
                        on_update(Some(st.clone()));
                        self.emit_state(Some(&st));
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
                    guard
                        .as_mut()
                        .filter(|s| s.item_id == item_id)
                        .and_then(|s| {
                            let changed = apply_polled(&mut s.state, polled);
                            if eof_hit && s.state.auto_play_next {
                                next_candidate = s.state.next_item_id;
                            }
                            changed.then(|| s.state.clone())
                        })
                };
                if let Some(st) = updated {
                    on_update(Some(st.clone()));
                    self.emit_state(Some(&st));
                }
                if last_sync.elapsed() >= Duration::from_secs(10) && last_pos_ms > 0 {
                    last_sync = Instant::now();
                    self.sync_watch_progress(&client, item_id, last_pos_ms, last_dur_ms, None)
                        .await;
                }
            }
        }

        if last_pos_ms > 0 {
            let ratio = if last_dur_ms > 0 {
                last_pos_ms as f64 / last_dur_ms as f64
            } else {
                0.0
            };
            let watched = (eof_hit || ratio >= 0.92).then_some(true);
            self.sync_watch_progress(&client, item_id, last_pos_ms, last_dur_ms, watched)
                .await;
        }

        let is_current = {
            let mut guard = self.session.lock().await;
            let hit = guard.as_ref().is_some_and(|s| s.item_id == item_id);
            if hit {
                *guard = None;
            }
            hit
        };
        if is_current {
            *self.ipc.lock().await = None;
            let _ = tokio::fs::remove_file(&self.ipc_path).await;
            on_update(None);
            self.emit_state(None);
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

#[cfg_attr(test, derive(Default))]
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

fn apply_polled(state: &mut NowPlayingState, polled: PolledMpv) -> bool {
    let mut changed = state.position_ms != polled.pos_ms
        || state.duration_ms != polled.dur_ms
        || state.paused != polled.paused
        || (state.volume - polled.volume).abs() > 0.01
        || state.muted != polled.muted
        || (state.speed - polled.speed).abs() > 0.001
        || (state.sub_delay_secs - polled.sub_delay).abs() > 0.001
        || state.selected_aid != polled.aid
        || state.selected_sid != polled.sid
        || state.current_chapter != polled.chapter;
    state.position_ms = polled.pos_ms;
    state.duration_ms = polled.dur_ms;
    state.paused = polled.paused;
    state.volume = polled.volume;
    state.muted = polled.muted;
    state.speed = polled.speed;
    state.sub_delay_secs = polled.sub_delay;
    state.selected_aid = polled.aid;
    state.selected_sid = polled.sid;
    state.current_chapter = polled.chapter;
    if !polled.tracks.is_empty() {
        let (audio, rest): (Vec<_>, Vec<_>) =
            polled.tracks.into_iter().partition(|t| t.kind == "audio");
        let subs: Vec<_> = rest.into_iter().filter(|t| t.kind == "sub").collect();
        if state.audio_tracks != audio {
            state.audio_tracks = audio;
            changed = true;
        }
        if state.sub_tracks != subs {
            state.sub_tracks = subs;
            changed = true;
        }
    }
    if !polled.chapters.is_empty() && state.chapters.is_empty() {
        state.chapters = polled.chapters;
        changed = true;
    }
    changed
}

async fn query_mpv_state(conn: &mut MpvIpcConn) -> Result<PolledMpv, String> {
    let ms = |secs: f64| (secs * 1000.0).max(0.0) as i64;
    Ok(PolledMpv {
        pos_ms: ms(conn.get_property("time-pos").await?.unwrap_or(0.0)),
        dur_ms: ms(conn.get_property("duration").await?.unwrap_or(0.0)),
        paused: conn.get_property("pause").await?.unwrap_or(false),
        volume: conn.get_property("volume").await?.unwrap_or(100.0),
        muted: conn.get_property("mute").await?.unwrap_or(false),
        speed: conn.get_property("speed").await?.unwrap_or(1.0),
        sub_delay: conn.get_property("sub-delay").await?.unwrap_or(0.0),
        aid: conn.get_property("aid").await?,
        sid: conn.get_property("sid").await?,
        chapter: conn.get_property("chapter").await?,
        eof_reached: conn.get_property("eof-reached").await?.unwrap_or(false),
        tracks: conn
            .get_property::<Vec<Value>>("track-list")
            .await?
            .map(|v| parse_mpv_tracks(&v))
            .unwrap_or_default(),
        chapters: conn
            .get_property::<Vec<Value>>("chapter-list")
            .await?
            .map(|v| parse_mpv_chapters(&v))
            .unwrap_or_default(),
    })
}

fn parse_mpv_tracks(items: &[Value]) -> Vec<MpvTrack> {
    items
        .iter()
        .filter_map(|v| {
            let s = |k| v.get(k).and_then(Value::as_str).map(str::to_owned);
            Some(MpvTrack {
                id: v.get("id")?.as_i64()?,
                kind: v.get("type")?.as_str()?.to_owned(),
                lang: s("lang"),
                title: s("title"),
                codec: s("codec"),
                selected: v.get("selected").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

fn parse_mpv_chapters(items: &[Value]) -> Vec<MpvChapter> {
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
        assert_eq!(drained[0].1.position_ms, 20_000);
        assert_eq!(drained[0].1.watched, Some(true));

        for id in 0..(PROGRESS_RETRY_CAP + 10) as i64 {
            q.push(id, mk(id, None));
        }
        let all = q.drain_all();
        assert_eq!(all.len(), PROGRESS_RETRY_CAP);
        assert_eq!(all[0].0, 10);
    }

    #[test]
    fn apply_polled_reports_only_real_changes() {
        let raw = json!({
            "item_id": 1, "title": "Demo", "paused": false,
            "position_ms": 1000, "duration_ms": 5000
        });
        let res = serde_json::from_value::<NowPlayingState>(raw);
        assert!(res.is_ok());
        if let Ok(mut state) = res {
            let mk = |pos_ms, volume| PolledMpv {
                pos_ms,
                dur_ms: 5000,
                volume,
                speed: 1.0,
                ..PolledMpv::default()
            };
            assert!(!apply_polled(&mut state, mk(1000, 100.001)));
            assert!(apply_polled(&mut state, mk(3000, 100.0)));
            assert_eq!(state.position_ms, 3000);
        }
    }
}
