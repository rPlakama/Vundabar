//! Native Linux video playback bridge powered by `mpv` JSON IPC.
//!
//! Owned by the headless desktop core daemon (`vundabar-desktop`):
//! - Launches `mpv` with hardware decoding, TrueHD/DTS/HDR10/Dolby Vision
//!   support, auth headers, optional resume position, and a private Unix IPC
//!   socket (`mpv.sock`).
//! - Polls `time-pos`, `duration`, and `pause` over `mpv.sock` to publish live
//!   [`NowPlayingState`] snapshots to the GPUI UI and sync progress back to
//!   `POST /api/v1/watch/items/{id}/progress`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use vundabar_types::{WatchProgressUpdate};

use crate::client::VundabarClient;
use crate::protocol::NowPlayingState;

/// Active `mpv` playback session state.
struct ActiveSession {
    item_id: i64,
    child: Child,
    state: NowPlayingState,
}

/// Parameters for launching one native `mpv` playback session.
pub struct PlayLaunch {
    pub item_id: i64,
    pub title: String,
    pub stream_url: String,
    pub auth_header: Option<String>,
    pub start_secs: f64,
}

/// Core-owned native `mpv` playback manager.
#[derive(Clone)]
pub struct DesktopPlayer {
    ipc_path: PathBuf,
    session: Arc<Mutex<Option<ActiveSession>>>,
}

impl DesktopPlayer {
    /// Create a player controller storing its private `mpv.sock` under `config_dir`.
    #[must_use]
    pub fn new(config_dir: &Path) -> Self {
        Self {
            ipc_path: config_dir.join("mpv.sock"),
            session: Arc::new(Mutex::new(None)),
        }
    }

    /// Snapshot the current playback state, if a video is running.
    pub async fn now_playing(&self) -> Option<NowPlayingState> {
        let guard = self.session.lock().await;
        guard.as_ref().map(|s| s.state.clone())
    }

    /// Launch `mpv` for `launch` with optional auth header and resume offset.
    pub async fn play(
        &self,
        client: VundabarClient,
        launch: PlayLaunch,
        on_update: Arc<dyn Fn(Option<NowPlayingState>) + Send + Sync>,
    ) -> Result<NowPlayingState, String> {
        let PlayLaunch {
            item_id,
            title,
            stream_url,
            auth_header,
            start_secs,
        } = launch;
        self.stop().await;
        let _ = tokio::fs::remove_file(&self.ipc_path).await;

        let mut cmd = Command::new("mpv");
        cmd.arg("--hwdec=auto-safe")
            .arg("--force-window=immediate")
            .arg(format!("--force-media-title={title}"))
            .arg(format!("--input-ipc-server={}", self.ipc_path.display()))
            .arg("--no-terminal");
        if start_secs > 3.0 {
            cmd.arg(format!("--start={start_secs:.1}"));
        }
        if let Some(ref header) = auth_header {
            cmd.arg(format!("--http-header-fields={header}"));
        }
        cmd.arg(&stream_url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let child = cmd
            .spawn()
            .map_err(|e| format!("failed to launch mpv (is mpv installed?): {e}"))?;

        let initial = NowPlayingState {
            item_id,
            title: title.clone(),
            paused: false,
            position_ms: (start_secs * 1000.0).max(0.0) as i64,
            duration_ms: 0,
        };

        {
            let mut guard = self.session.lock().await;
            *guard = Some(ActiveSession {
                item_id,
                child,
                state: initial.clone(),
            });
        }
        on_update(Some(initial.clone()));

        // Spawn background progress poller + server progress syncer.
        let player = self.clone();
        tokio::spawn(async move {
            player.poll_loop(client, item_id, on_update).await;
        });

        Ok(initial)
    }

    /// Toggle pause/resume on the active `mpv` instance.
    pub async fn toggle_pause(&self) -> Result<(), String> {
        self.send_mpv_command(r#"{"command":["cycle","pause"]}"#)
            .await
    }

    /// Seek relatively by `delta_secs` seconds.
    pub async fn seek_relative(&self, delta_secs: f64) -> Result<(), String> {
        let cmd = format!(r#"{{"command":["seek",{delta_secs:.1},"relative"]}}"#);
        self.send_mpv_command(&cmd).await
    }

    /// Stop any active `mpv` process cleanly.
    pub async fn stop(&self) {
        let _ = self.send_mpv_command(r#"{"command":["quit"]}"#).await;
        let mut guard = self.session.lock().await;
        if let Some(mut sess) = guard.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), sess.child.wait()).await;
            let _ = sess.child.kill().await;
        }
        let _ = tokio::fs::remove_file(&self.ipc_path).await;
    }

    async fn send_mpv_command(&self, json_line: &str) -> Result<(), String> {
        let mut stream = UnixStream::connect(&self.ipc_path)
            .await
            .map_err(|e| format!("connect mpv ipc: {e}"))?;
        stream
            .write_all(json_line.as_bytes())
            .await
            .map_err(|e| format!("write mpv ipc: {e}"))?;
        stream
            .write_all(b"\n")
            .await
            .map_err(|e| format!("write mpv ipc newline: {e}"))?;
        stream
            .flush()
            .await
            .map_err(|e| format!("flush mpv ipc: {e}"))?;
        Ok(())
    }

    async fn poll_loop(
        &self,
        client: VundabarClient,
        item_id: i64,
        on_update: Arc<dyn Fn(Option<NowPlayingState>) + Send + Sync>,
    ) {
        let mut last_sync = Instant::now();
        let mut last_pos_ms: i64 = 0;
        let mut last_dur_ms: i64 = 0;

        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let exited = {
                let mut guard = self.session.lock().await;
                match guard.as_mut() {
                    Some(sess) if sess.item_id == item_id => {
                        matches!(sess.child.try_wait(), Ok(Some(_)))
                    }
                    _ => true,
                }
            };
            if exited {
                break;
            }

            if let Ok((pos_ms, dur_ms, paused)) = query_mpv_state(&self.ipc_path).await {
                last_pos_ms = pos_ms;
                last_dur_ms = dur_ms;
                let updated = {
                    let mut guard = self.session.lock().await;
                    if let Some(sess) = guard.as_mut().filter(|s| s.item_id == item_id) {
                        sess.state.position_ms = pos_ms;
                        sess.state.duration_ms = dur_ms;
                        sess.state.paused = paused;
                        Some(sess.state.clone())
                    } else {
                        None
                    }
                };
                if let Some(st) = updated {
                    on_update(Some(st));
                }
                if last_sync.elapsed() >= Duration::from_secs(10) && pos_ms > 0 {
                    last_sync = Instant::now();
                    let _ = client
                        .watch_update_progress(
                            item_id,
                            &WatchProgressUpdate {
                                position_ms: pos_ms,
                                duration_ms: (dur_ms > 0).then_some(dur_ms),
                                watched: None,
                                client_updated_at: None,
                                force_reset: None,
                            },
                        )
                        .await;
                }
            }
        }

        // Final progress sync on exit.
        if last_pos_ms > 0 {
            let watched = if last_dur_ms > 0 {
                let ratio = (last_pos_ms as f64) / (last_dur_ms as f64);
                (ratio >= 0.92).then_some(true)
            } else {
                None
            };
            let _ = client
                .watch_update_progress(
                    item_id,
                    &WatchProgressUpdate {
                        position_ms: last_pos_ms,
                        duration_ms: (last_dur_ms > 0).then_some(last_dur_ms),
                        watched,
                        client_updated_at: None,
                        force_reset: None,
                    },
                )
                .await;
        }

        let mut guard = self.session.lock().await;
        if guard.as_ref().is_some_and(|s| s.item_id == item_id) {
            *guard = None;
        }
        drop(guard);
        let _ = tokio::fs::remove_file(&self.ipc_path).await;
        on_update(None);
    }
}

async fn query_mpv_state(ipc_path: &Path) -> Result<(i64, i64, bool), String> {
    let stream = UnixStream::connect(ipc_path)
        .await
        .map_err(|e| format!("connect mpv: {e}"))?;
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    let pos = mpv_get_f64(&mut write_half, &mut reader, "time-pos", 1)
        .await
        .unwrap_or(0.0);
    let dur = mpv_get_f64(&mut write_half, &mut reader, "duration", 2)
        .await
        .unwrap_or(0.0);
    let paused = mpv_get_bool(&mut write_half, &mut reader, "pause", 3)
        .await
        .unwrap_or(false);
    Ok(((pos * 1000.0).max(0.0) as i64, (dur * 1000.0).max(0.0) as i64, paused))
}

async fn mpv_get_f64<W: AsyncWriteExt + Unpin, R: AsyncBufReadExt + Unpin>(
    w: &mut W,
    r: &mut R,
    prop: &str,
    req_id: u32,
) -> Option<f64> {
    let msg = format!(r#"{{"command":["get_property","{prop}"],"request_id":{req_id}}}"#);
    w.write_all(msg.as_bytes()).await.ok()?;
    w.write_all(b"\n").await.ok()?;
    w.flush().await.ok()?;
    for _ in 0..8 {
        let mut line = String::new();
        let n = tokio::time::timeout(Duration::from_millis(400), r.read_line(&mut line))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            return None;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&line)
            && val.get("request_id").and_then(|v| v.as_u64()) == Some(u64::from(req_id))
        {
            return val.get("data").and_then(|v| v.as_f64());
        }
    }
    None
}

async fn mpv_get_bool<W: AsyncWriteExt + Unpin, R: AsyncBufReadExt + Unpin>(
    w: &mut W,
    r: &mut R,
    prop: &str,
    req_id: u32,
) -> Option<bool> {
    let msg = format!(r#"{{"command":["get_property","{prop}"],"request_id":{req_id}}}"#);
    w.write_all(msg.as_bytes()).await.ok()?;
    w.write_all(b"\n").await.ok()?;
    w.flush().await.ok()?;
    for _ in 0..8 {
        let mut line = String::new();
        let n = tokio::time::timeout(Duration::from_millis(400), r.read_line(&mut line))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            return None;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&line)
            && val.get("request_id").and_then(|v| v.as_u64()) == Some(u64::from(req_id))
        {
            return val.get("data").and_then(|v| v.as_bool());
        }
    }
    None
}
