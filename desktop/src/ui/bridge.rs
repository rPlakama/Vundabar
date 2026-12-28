//! Background `daemon.sock` client bridge for the disposable GPUI child.
//!
//! Runs a dedicated lightweight single-thread Tokio worker that owns the
//! framed Unix socket connection (`Hello` -> `Welcome`, `Ping` -> `Pong`,
//! `StateSnapshot`, `Activate`, `Bye`, and typed request/reply RPCs + cached
//! local artwork paths) so the GPUI render loop never blocks.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::de::DeserializeOwned;
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};

use crate::protocol::{
    ClientRole, DaemonFrame, DesktopStateSnapshot, PROTO_VERSION, UiRequest, read_frame,
    write_frame,
};

/// Result of a single request/reply RPC over `daemon.sock`.
#[derive(Debug, Clone)]
pub struct RpcResult {
    pub ok: bool,
    pub message: Option<String>,
    pub payload: Option<serde_json::Value>,
}

/// Latest state mirrored from the headless core daemon into the GPUI view.
#[derive(Debug, Clone, Default)]
pub struct BridgeState {
    pub connected: bool,
    pub should_exit: bool,
    pub activate_seq: u64,
    pub cover_seq: u64,
    pub core_version: Option<String>,
    pub toast: Option<String>,
    pub toast_at: Option<std::time::Instant>,
    pub event_seq: u64,
    pub last_event_kind: Option<String>,
    pub snapshot: DesktopStateSnapshot,
}

struct OutboundReq {
    request: UiRequest,
    reply_tx: Option<oneshot::Sender<RpcResult>>,
}

/// Handle held by the GPUI root view to read live snapshots, request RPCs, and
/// resolve server artwork paths into cached local files.
#[derive(Clone)]
pub struct DaemonBridge {
    shared: Arc<Mutex<BridgeState>>,
    covers: Arc<Mutex<HashMap<String, PathBuf>>>,
    covers_pending: Arc<Mutex<HashSet<String>>>,
    tx: mpsc::UnboundedSender<OutboundReq>,
}

impl DaemonBridge {
    /// Connect to `daemon_socket` on a background thread and return a live handle.
    #[must_use]
    pub fn connect(daemon_socket: PathBuf) -> Self {
        let shared = Arc::new(Mutex::new(BridgeState::default()));
        let covers = Arc::new(Mutex::new(HashMap::new()));
        let covers_pending = Arc::new(Mutex::new(HashSet::new()));
        let (tx, rx) = mpsc::unbounded_channel();
        let bg_shared = Arc::clone(&shared);
        let _ = thread::Builder::new()
            .name("vundabar-ui-bridge".to_owned())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                if let Ok(rt) = rt {
                    rt.block_on(run_bridge_loop(daemon_socket, bg_shared, rx));
                }
            });
        Self {
            shared,
            covers,
            covers_pending,
            tx,
        }
    }

    /// Copy the current mirrored state for one GPUI paint pass.
    #[must_use]
    pub fn state(&self) -> BridgeState {
        self.shared
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// Fire-and-forget intent to the core daemon.
    pub fn send(&self, request: UiRequest) {
        let _ = self.tx.send(OutboundReq {
            request,
            reply_tx: None,
        });
    }

    /// Send an RPC and receive its typed [`RpcResult`] asynchronously.
    pub fn call_raw(&self, request: UiRequest) -> oneshot::Receiver<RpcResult> {
        let (reply_tx, reply_rx) = oneshot::channel();
        let _ = self.tx.send(OutboundReq {
            request,
            reply_tx: Some(reply_tx),
        });
        reply_rx
    }

    /// Send an RPC and decode its JSON payload into `T`.
    pub async fn call<T: DeserializeOwned>(&self, request: UiRequest) -> Result<T, String> {
        let res = self
            .call_raw(request)
            .await
            .map_err(|_| "core daemon disconnected".to_owned())?;
        if !res.ok {
            return Err(res.message.unwrap_or_else(|| "request failed".to_owned()));
        }
        let payload = res
            .payload
            .ok_or_else(|| "empty response payload".to_owned())?;
        serde_json::from_value(payload).map_err(|e| format!("decode reply: {e}"))
    }

    /// Return the cached local file path for a server-relative cover/page URL,
    /// or kick off an async fetch through the core daemon if not yet cached.
    #[must_use]
    pub fn cover_path(&self, asset_url: Option<&str>) -> Option<PathBuf> {
        let raw = asset_url?.trim();
        if raw.is_empty() {
            return None;
        }
        if let Ok(map) = self.covers.lock()
            && let Some(found) = map.get(raw)
        {
            return Some(found.clone());
        }
        let should_fetch = self
            .covers_pending
            .lock()
            .map(|mut set| set.insert(raw.to_owned()))
            .unwrap_or(false);
        if should_fetch {
            let key = raw.to_owned();
            let covers = Arc::clone(&self.covers);
            let pending = Arc::clone(&self.covers_pending);
            let shared = Arc::clone(&self.shared);
            let rx = self.call_raw(UiRequest::FetchAsset { path: key.clone() });
            let _ = thread::Builder::new()
                .name("vundabar-cover-wait".to_owned())
                .spawn(move || {
                    if let Ok(res) = rx.blocking_recv()
                        && res.ok
                        && let Some(path_str) = res
                            .payload
                            .as_ref()
                            .and_then(|v| v.get("path"))
                            .and_then(|v| v.as_str())
                    {
                        if let Ok(mut map) = covers.lock() {
                            map.insert(key.clone(), PathBuf::from(path_str));
                        }
                        update_shared(&shared, |s| {
                            s.cover_seq = s.cover_seq.saturating_add(1);
                        });
                    }
                    if let Ok(mut set) = pending.lock() {
                        set.remove(&key);
                    }
                });
        }
        None
    }

    /// Clear transient toast banner.
    pub fn clear_toast(&self) {
        update_shared(&self.shared, |s| {
            s.toast = None;
            s.toast_at = None;
        });
    }

    /// Auto-dismiss toast banner after 4 seconds.
    pub fn expire_toast_if_stale(&self) -> bool {
        let mut expired = false;
        update_shared(&self.shared, |s| {
            if s.toast.is_some()
                && s.toast_at
                    .is_some_and(|at| at.elapsed() >= std::time::Duration::from_secs(4))
            {
                s.toast = None;
                s.toast_at = None;
                expired = true;
            }
        });
        expired
    }

    /// Show a local UI toast banner.
    pub fn set_toast(&self, msg: impl Into<String>) {
        let text = msg.into();
        update_shared(&self.shared, |s| {
            s.toast = Some(text);
            s.toast_at = Some(std::time::Instant::now());
        });
    }
}

fn update_shared(shared: &Arc<Mutex<BridgeState>>, mutate: impl FnOnce(&mut BridgeState)) {
    if let Ok(mut guard) = shared.lock() {
        mutate(&mut guard);
    }
}

async fn run_bridge_loop(
    daemon_socket: PathBuf,
    shared: Arc<Mutex<BridgeState>>,
    mut rx: mpsc::UnboundedReceiver<OutboundReq>,
) {
    let stream = match UnixStream::connect(&daemon_socket).await {
        Ok(s) => s,
        Err(err) => {
            update_shared(&shared, |s| {
                s.connected = false;
                s.toast = Some(format!("Core daemon unavailable: {err}"));
            });
            return;
        }
    };
    let (mut reader, mut writer) = stream.into_split();

    let hello = DaemonFrame::Hello {
        proto: PROTO_VERSION,
        role: ClientRole::Ui,
        client_version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    if write_frame(&mut writer, &hello).await.is_err() {
        return;
    }

    match read_frame(&mut reader).await {
        Ok(DaemonFrame::Welcome {
            proto,
            core_version,
        }) if proto == PROTO_VERSION => {
            update_shared(&shared, |s| {
                s.connected = true;
                s.core_version = Some(core_version);
                s.toast = None;
            });
        }
        Ok(DaemonFrame::Reject { message, .. }) => {
            update_shared(&shared, |s| {
                s.connected = false;
                s.should_exit = true;
                s.toast = Some(format!("Protocol rejected: {message}"));
            });
            return;
        }
        _ => {
            update_shared(&shared, |s| {
                s.connected = false;
                s.should_exit = true;
            });
            return;
        }
    }

    let req_seq = AtomicU64::new(1);
    let mut pending: HashMap<u64, oneshot::Sender<RpcResult>> = HashMap::new();

    loop {
        tokio::select! {
            incoming = read_frame(&mut reader) => {
                match incoming {
                    Ok(DaemonFrame::StateSnapshot(snap)) => {
                        update_shared(&shared, |s| {
                            s.snapshot = *snap;
                        });
                    }
                    Ok(DaemonFrame::Reply { id, ok, message, payload }) => {
                        if let Some(tx) = pending.remove(&id) {
                            let _ = tx.send(RpcResult { ok, message, payload });
                        }
                    }
                    Ok(DaemonFrame::Ping { nonce }) => {
                        if write_frame(&mut writer, &DaemonFrame::Pong { nonce }).await.is_err() {
                            break;
                        }
                    }
                    Ok(DaemonFrame::Activate) => {
                        update_shared(&shared, |s| {
                            s.activate_seq = s.activate_seq.saturating_add(1);
                        });
                    }
                    Ok(DaemonFrame::Event { kind, message }) => {
                        update_shared(&shared, |s| {
                            s.event_seq = s.event_seq.saturating_add(1);
                            s.last_event_kind = Some(kind);
                            if !message.is_empty() {
                                s.toast = Some(message);
                                s.toast_at = Some(std::time::Instant::now());
                            }
                        });
                    }
                    Ok(DaemonFrame::Bye { .. }) | Err(_) => {
                        update_shared(&shared, |s| {
                            s.connected = false;
                            s.should_exit = true;
                        });
                        break;
                    }
                    Ok(
                        DaemonFrame::Hello { .. }
                        | DaemonFrame::Welcome { .. }
                        | DaemonFrame::Reject { .. }
                        | DaemonFrame::Pong { .. }
                        | DaemonFrame::Request { .. },
                    ) => {}
                }
            }
            outgoing = rx.recv() => {
                let Some(item) = outgoing else {
                    let _ = write_frame(&mut writer, &DaemonFrame::Bye { reason: "window_closed".to_owned() }).await;
                    break;
                };
                let id = req_seq.fetch_add(1, Ordering::Relaxed);
                if let Some(reply_tx) = item.reply_tx {
                    pending.insert(id, reply_tx);
                }
                if write_frame(&mut writer, &DaemonFrame::Request { id, request: Box::new(item.request) }).await.is_err() {
                    pending.remove(&id);
                    break;
                }
            }
        }
    }
}
