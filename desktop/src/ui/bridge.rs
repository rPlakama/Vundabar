//! Background `daemon.sock` client bridge for the disposable GPUI child.
//!
//! Runs a dedicated lightweight single-thread Tokio worker that owns the
//! framed Unix socket connection (`Hello` -> `Welcome`, `Ping` -> `Pong`,
//! `StateSnapshot`, `Activate`, `Bye`) so the GPUI render loop never blocks.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use tokio::net::UnixStream;
use tokio::sync::mpsc;

use crate::protocol::{
    ClientRole, DaemonFrame, DesktopStateSnapshot, PROTO_VERSION, UiRequest, read_frame,
    write_frame,
};

/// Latest state mirrored from the headless core daemon into the GPUI view.
#[derive(Debug, Clone, Default)]
pub struct BridgeState {
    pub connected: bool,
    pub should_exit: bool,
    pub activate_seq: u64,
    pub core_version: Option<String>,
    pub toast: Option<String>,
    pub snapshot: DesktopStateSnapshot,
}

/// Handle held by the GPUI root view to read live snapshots and send intents.
#[derive(Clone)]
pub struct DaemonBridge {
    shared: Arc<Mutex<BridgeState>>,
    tx: mpsc::UnboundedSender<UiRequest>,
}

impl DaemonBridge {
    /// Connect to `daemon_socket` on a background thread and return a live handle.
    #[must_use]
    pub fn connect(daemon_socket: PathBuf) -> Self {
        let shared = Arc::new(Mutex::new(BridgeState::default()));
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
        Self { shared, tx }
    }

    /// Copy the current mirrored state for one GPUI paint pass.
    #[must_use]
    pub fn state(&self) -> BridgeState {
        self.shared
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// Dispatch a typed intent to the core daemon.
    pub fn send(&self, request: UiRequest) {
        let _ = self.tx.send(request);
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
    mut rx: mpsc::UnboundedReceiver<UiRequest>,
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

    loop {
        tokio::select! {
            incoming = read_frame(&mut reader) => {
                match incoming {
                    Ok(DaemonFrame::StateSnapshot(snap)) => {
                        update_shared(&shared, |s| {
                            s.snapshot = *snap;
                        });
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
                    Ok(DaemonFrame::Event { message, .. }) => {
                        update_shared(&shared, |s| {
                            s.toast = Some(message);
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
                        | DaemonFrame::Request { .. }
                        | DaemonFrame::Reply { .. },
                    ) => {}
                }
            }
            outgoing = rx.recv() => {
                let Some(request) = outgoing else {
                    let _ = write_frame(&mut writer, &DaemonFrame::Bye { reason: "window_closed".to_owned() }).await;
                    break;
                };
                let id = req_seq.fetch_add(1, Ordering::Relaxed);
                if write_frame(&mut writer, &DaemonFrame::Request { id, request }).await.is_err() {
                    break;
                }
            }
        }
    }
}
