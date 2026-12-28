//! Headless core daemon (`vundabar-desktop --daemon`).
//!
//! Architecture (Musika lineage):
//! - Owns local SQLite WAL storage, server health probing, Watch/Read snapshot
//!   caching, and both private Unix domain sockets (`ipc.sock` and `daemon.sock`).
//! - Never loads Wayland/X11/Vulkan libraries; spawns the sibling
//!   `vundabar-desktop-ui` process on demand when `show` is requested and stays
//!   alive after the UI window closes.
//! - Shuts down cleanly on `quit`, `SIGTERM`, or `SIGINT`: broadcasts `Bye`,
//!   runs a SQLite `TRUNCATE` checkpoint, and unlinks both sockets.

use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::Command;
use tokio::sync::{Mutex, RwLock, broadcast, watch};

use crate::client::{ApiClientError, VundabarClient, normalize_origin};
use crate::covers::CoverCache;
use crate::daemon_rpc::handle_rpc;
use crate::paths::{DesktopPaths, ENV_API_KEY, ENV_SERVER_URL};
use crate::peercred::{bind_private_socket, verify_same_uid};
use crate::player::DesktopPlayer;
use crate::protocol::{
    ClientRole, DaemonFrame, DesktopSpace, DesktopStateSnapshot, MAX_IPC_LINE_BYTES, PROTO_VERSION,
    ServerConnectivity, UiRequest, read_frame, write_frame,
};
use crate::secret::SecretString;
use crate::store::{AuthMode, DesktopStore, ServerProfile};
use crate::trace;

const HEALTH_PROBE_INTERVAL: Duration = Duration::from_secs(5);
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
const UI_BINARY_NAME: &str = "vundabar-desktop-ui";

/// Shared live core state guarded for multi-client daemon access.
pub(crate) struct CoreInner {
    pub(crate) paths: DesktopPaths,
    pub(crate) store: DesktopStore,
    pub(crate) covers: CoverCache,
    pub(crate) player: DesktopPlayer,
    pub(crate) profile: RwLock<ServerProfile>,
    pub(crate) snapshot: RwLock<DesktopStateSnapshot>,
    pub(crate) events: broadcast::Sender<DaemonFrame>,
    pub(crate) shutdown_tx: watch::Sender<bool>,
    ui_child: Mutex<Option<tokio::process::Child>>,
    auto_spawn_ui: bool,
}

impl CoreInner {
    pub(crate) async fn client(&self) -> Result<VundabarClient, String> {
        let profile = self.profile.read().await.clone();
        VundabarClient::from_profile(&profile).map_err(|e| e.to_string())
    }

    pub(crate) async fn next_snapshot(&self, mutate: impl FnOnce(&mut DesktopStateSnapshot)) {
        let frame = {
            let mut snap = self.snapshot.write().await;
            snap.seq = snap.seq.saturating_add(1);
            mutate(&mut snap);
            DaemonFrame::StateSnapshot(Box::new(snap.clone()))
        };
        let _ = self.events.send(frame);
    }

    pub(crate) async fn refresh_from_server(&self) {
        let profile = self.profile.read().await.clone();
        let ledger = self.store.ledger_summary().await.unwrap_or_default();
        let client = match VundabarClient::from_profile(&profile) {
            Ok(c) => c,
            Err(err) => {
                self.next_snapshot(|s| {
                    s.connectivity = ServerConnectivity::Offline;
                    s.offline_permanent_count = ledger.permanent_count;
                    s.offline_cache_bytes = ledger.cache_bytes;
                    s.last_error = Some(err.to_string());
                })
                .await;
                return;
            }
        };

        let health = match client.health().await {
            Ok(h) => h,
            Err(err) => {
                self.next_snapshot(|s| {
                    s.server_url = client.origin().to_owned();
                    s.connectivity = ServerConnectivity::Offline;
                    s.offline_permanent_count = ledger.permanent_count;
                    s.offline_cache_bytes = ledger.cache_bytes;
                    s.last_error = Some(err.to_string());
                })
                .await;
                return;
            }
        };

        let me_res = client.me().await;
        match me_res {
            Ok(me) => {
                let watch_home = client.watch_home().await.ok();
                let read_home = client.read_home().await.ok();
                if let Some(ref wh) = watch_home {
                    let _ = self.store.save_watch_home(wh).await;
                }
                if let Some(ref rh) = read_home {
                    let _ = self.store.save_read_home(rh).await;
                }
                let caps = &health.capabilities;
                let ao3_avail = caps.iter().any(|c| c == "ao3");
                let tr_avail = caps.iter().any(|c| c == "translation");
                self.next_snapshot(|s| {
                    s.server_url = client.origin().to_owned();
                    s.server_version = Some(health.version.clone());
                    s.connectivity = ServerConnectivity::Online;
                    s.authenticated = true;
                    s.needs_setup = false;
                    s.ao3_available = ao3_avail;
                    s.translations_available = tr_avail;
                    s.username = Some(me.account.username.clone());
                    s.role = Some(me.account.role);
                    s.offline_permanent_count = ledger.permanent_count;
                    s.offline_cache_bytes = ledger.cache_bytes;
                    if let Some(ref wh) = watch_home {
                        s.watch_home = Some(wh.clone());
                    }
                    if let Some(ref rh) = read_home {
                        s.read_home = Some(rh.clone());
                    }
                    s.last_error = None;
                })
                .await;
            }
            Err(ApiClientError::Unauthorized(_)) => {
                let needs_setup = client
                    .auth_status()
                    .await
                    .map(|st| st.needs_setup)
                    .unwrap_or(false);
                self.next_snapshot(|s| {
                    s.server_url = client.origin().to_owned();
                    s.server_version = Some(health.version.clone());
                    s.connectivity = ServerConnectivity::AuthRequired;
                    s.authenticated = false;
                    s.needs_setup = needs_setup;
                    s.offline_permanent_count = ledger.permanent_count;
                    s.offline_cache_bytes = ledger.cache_bytes;
                    s.last_error = Some(if needs_setup {
                        "First-run setup required — create the admin account.".to_owned()
                    } else {
                        "Sign in or set VUNDABAR_API_KEY to load your library.".to_owned()
                    });
                })
                .await;
            }
            Err(err) => {
                self.next_snapshot(|s| {
                    s.server_url = client.origin().to_owned();
                    s.server_version = Some(health.version.clone());
                    s.connectivity = ServerConnectivity::Offline;
                    s.offline_permanent_count = ledger.permanent_count;
                    s.offline_cache_bytes = ledger.cache_bytes;
                    s.last_error = Some(err.to_string());
                })
                .await;
            }
        }
    }

    async fn show_or_spawn_ui(&self) -> Result<String, String> {
        // If a UI client is already connected to `daemon.sock`, ask it to raise.
        if self.events.receiver_count() > 0 {
            let _ = self.events.send(DaemonFrame::Activate);
            return Ok("activated".to_owned());
        }
        if !self.auto_spawn_ui {
            return Ok("headless".to_owned());
        }
        let mut slot = self.ui_child.lock().await;
        if let Some(child) = slot.as_mut()
            && matches!(child.try_wait(), Ok(None))
        {
            let _ = self.events.send(DaemonFrame::Activate);
            return Ok("running".to_owned());
        }
        let ui_bin = resolve_ui_binary();
        let mut cmd = Command::new(&ui_bin);
        cmd.env("VUNDABAR_DESKTOP_DAEMON_SOCKET", &self.paths.daemon_socket)
            .env("VUNDABAR_DESKTOP_IPC_SOCKET", &self.paths.ipc_socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match cmd.spawn() {
            Ok(child) => {
                *slot = Some(child);
                Ok("spawned".to_owned())
            }
            Err(err) => Err(format!("failed to spawn {}: {err}", ui_bin.display())),
        }
    }
}

/// Resolve sibling `vundabar-desktop-ui` next to the current executable, falling back to `PATH`.
#[must_use]
pub fn resolve_ui_binary() -> PathBuf {
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(UI_BINARY_NAME);
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from(UI_BINARY_NAME)
}

/// Run the headless core daemon until `quit`, `SIGTERM`, or `SIGINT`.
pub async fn run_daemon(paths: DesktopPaths, auto_spawn_ui: bool) -> io::Result<()> {
    paths.ensure_dirs()?;
    trace::mark("paths.ready");

    let store = DesktopStore::open(&paths.state_db)
        .await
        .map_err(|e| io::Error::other(format!("open desktop state db: {e}")))?;
    trace::mark("db.ready");

    let mut profile = store.load_profile().await.unwrap_or_default();
    if let Ok(env_url) = env::var(ENV_SERVER_URL)
        && let Ok(normalized) = normalize_origin(&env_url)
    {
        profile.server_url = normalized;
    }
    if let Ok(env_key) = env::var(ENV_API_KEY)
        && !env_key.trim().is_empty()
    {
        profile.auth_mode = AuthMode::ApiKey;
        profile.credential = SecretString::new(env_key.trim());
    }
    let _ = store.save_profile(&profile).await;

    let cached_watch = store.load_watch_home().await.ok().flatten();
    let cached_read = store.load_read_home().await.ok().flatten();
    let ledger = store.ledger_summary().await.unwrap_or_default();
    let prefs = store.load_prefs().await.unwrap_or_default();

    let initial_snapshot = DesktopStateSnapshot {
        seq: 1,
        server_url: profile.server_url.clone(),
        server_version: None,
        connectivity: ServerConnectivity::Connecting,
        active_space: profile.active_space,
        authenticated: profile.auth_mode != AuthMode::None,
        needs_setup: false,
        external_bridge_limited: false,
        ao3_available: true,
        translations_available: true,
        username: (!profile.username.is_empty()).then(|| profile.username.clone()),
        role: None,
        offline_permanent_count: ledger.permanent_count,
        offline_cache_bytes: ledger.cache_bytes,
        active_scans: Vec::new(),
        active_jobs: Vec::new(),
        prefs,
        watch_home: cached_watch,
        read_home: cached_read,
        now_playing: None,
        last_error: None,
    };

    let ipc_listener = bind_private_socket(&paths.ipc_socket)?;
    trace::mark("ipc.socket");
    let daemon_listener = bind_private_socket(&paths.daemon_socket)?;
    trace::mark("daemon.socket");

    let (events, _) = broadcast::channel::<DaemonFrame>(64);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let core = Arc::new(CoreInner {
        covers: CoverCache::new(&paths.cache_dir),
        player: DesktopPlayer::new(&paths.config_dir),
        paths: paths.clone(),
        store,
        profile: RwLock::new(profile),
        snapshot: RwLock::new(initial_snapshot),
        events,
        shutdown_tx,
        ui_child: Mutex::new(None),
        auto_spawn_ui,
    });

    // Spawn initial + periodic 5 s silent health probe (Musika resilience).
    let probe_core = Arc::clone(&core);
    let mut probe_stop = shutdown_rx.clone();
    let probe_task = tokio::spawn(async move {
        probe_core.refresh_from_server().await;
        let mut ticker = tokio::time::interval(HEALTH_PROBE_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let _ = ticker.tick().await;
        loop {
            tokio::select! {
                _ = ticker.tick() => probe_core.refresh_from_server().await,
                changed = probe_stop.changed() => {
                    if changed.is_err() || *probe_stop.borrow() {
                        break;
                    }
                }
            }
        }
    });

    let ipc_task = tokio::spawn(serve_ipc(
        ipc_listener,
        Arc::clone(&core),
        shutdown_rx.clone(),
    ));
    let daemon_task = tokio::spawn(serve_daemon_clients(
        daemon_listener,
        Arc::clone(&core),
        shutdown_rx.clone(),
    ));
    let sse_task = tokio::spawn(crate::sse::run_sse_loop(
        Arc::clone(&core),
        shutdown_rx.clone(),
    ));

    trace::mark("daemon.ready");

    wait_for_shutdown(shutdown_rx).await;

    let _ = core.events.send(DaemonFrame::Bye {
        reason: "shutdown".to_owned(),
    });
    probe_task.abort();
    sse_task.abort();
    ipc_task.abort();
    daemon_task.abort();

    if let Some(mut child) = core.ui_child.lock().await.take() {
        let _ = child.kill().await;
    }
    core.store.checkpoint_truncate().await;
    let _ = fs::remove_file(&paths.ipc_socket);
    let _ = fs::remove_file(&paths.daemon_socket);
    Ok(())
}

async fn wait_for_shutdown(mut shutdown_rx: watch::Receiver<bool>) {
    let mut sigterm =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = async {
            if let Some(ref mut s) = sigterm {
                let _ = s.recv().await;
            } else {
                std::future::pending::<()>().await;
            }
        } => {}
        _ = async {
            while !*shutdown_rx.borrow() {
                if shutdown_rx.changed().await.is_err() {
                    break;
                }
            }
        } => {}
    }
}

async fn serve_ipc(listener: UnixListener, core: Arc<CoreInner>, mut stop: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let core = Arc::clone(&core);
                        tokio::spawn(async move {
                            handle_ipc_connection(stream, core).await;
                        });
                    }
                    Err(_) => break,
                }
            }
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    break;
                }
            }
        }
    }
}

async fn handle_ipc_connection(mut stream: UnixStream, core: Arc<CoreInner>) {
    if verify_same_uid(&stream).is_err() {
        return;
    }
    let (reader_half, mut writer_half) = stream.split();
    let mut reader = BufReader::new(reader_half);
    let mut line = String::new();
    let read_res = tokio::time::timeout(Duration::from_secs(5), async {
        let n = reader.read_line(&mut line).await?;
        if n > MAX_IPC_LINE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ipc line too large",
            ));
        }
        Ok(n)
    })
    .await;
    let Ok(Ok(n)) = read_res else {
        return;
    };
    if n == 0 {
        return;
    }
    let reply = dispatch_ipc_command(line.trim(), &core).await;
    let _ = writer_half.write_all(reply.as_bytes()).await;
    let _ = writer_half.write_all(b"\n").await;
    let _ = writer_half.flush().await;
}

async fn dispatch_ipc_command(raw: &str, core: &Arc<CoreInner>) -> String {
    let mut parts = raw.split_whitespace();
    let Some(verb) = parts.next() else {
        return r#"{"ok":false,"error":"empty command"}"#.to_owned();
    };
    let arg = parts.next().unwrap_or("");
    let canonical = if arg.is_empty() {
        verb.to_ascii_lowercase()
    } else {
        format!("{} {}", verb.to_ascii_lowercase(), arg.to_ascii_lowercase())
    };
    let reply = match verb.to_ascii_lowercase().as_str() {
        "ping" => r#"{"ok":true,"pong":true}"#.to_owned(),
        "status" => {
            let snap = core.snapshot.read().await.clone();
            serde_json::to_string(&snap).unwrap_or_else(|_| r#"{"ok":false}"#.to_owned())
        }
        "show" => match core.show_or_spawn_ui().await {
            Ok(state) => serde_json::json!({ "ok": true, "ui": state }).to_string(),
            Err(err) => serde_json::json!({ "ok": false, "error": err }).to_string(),
        },
        "refresh" | "health" => {
            core.refresh_from_server().await;
            let snap = core.snapshot.read().await;
            serde_json::json!({
                "ok": true,
                "connectivity": snap.connectivity,
                "server_url": snap.server_url,
            })
            .to_string()
        }
        "space" => match DesktopSpace::parse(arg) {
            Some(space) => {
                let rep = handle_rpc(core, UiRequest::SetSpace { space }).await;
                serde_json::json!({ "ok": rep.ok, "message": rep.message }).to_string()
            }
            None => r#"{"ok":false,"error":"usage: space watch|read"}"#.to_owned(),
        },
        "quit" => {
            let _ = handle_rpc(core, UiRequest::QuitCore).await;
            r#"{"ok":true,"quitting":true}"#.to_owned()
        }
        _ => serde_json::json!({ "ok": false, "error": format!("unknown command: {verb}") })
            .to_string(),
    };
    if verb != "status" && verb != "ping" {
        let kind = if verb == "space" {
            "space_changed"
        } else {
            "ipc_ran"
        };
        let _ = core.events.send(DaemonFrame::Event {
            kind: kind.to_owned(),
            message: format!("IPC · {canonical}"),
        });
    }
    reply
}

async fn serve_daemon_clients(
    listener: UnixListener,
    core: Arc<CoreInner>,
    mut stop: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let core = Arc::clone(&core);
                        tokio::spawn(async move {
                            handle_daemon_client(stream, core).await;
                        });
                    }
                    Err(_) => break,
                }
            }
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    break;
                }
            }
        }
    }
}

async fn handle_daemon_client(stream: UnixStream, core: Arc<CoreInner>) {
    if verify_same_uid(&stream).is_err() {
        return;
    }
    let (mut reader, mut writer) = stream.into_split();

    let hello = match tokio::time::timeout(Duration::from_secs(5), read_frame(&mut reader)).await {
        Ok(Ok(frame)) => frame,
        _ => return,
    };
    match hello {
        DaemonFrame::Hello { proto, role, .. } if proto == PROTO_VERSION => {
            let _ = role;
            if write_frame(
                &mut writer,
                &DaemonFrame::Welcome {
                    proto: PROTO_VERSION,
                    core_version: env!("CARGO_PKG_VERSION").to_owned(),
                },
            )
            .await
            .is_err()
            {
                return;
            }
        }
        DaemonFrame::Hello { proto, .. } => {
            let _ = write_frame(
                &mut writer,
                &DaemonFrame::Reject {
                    code: "version_mismatch".to_owned(),
                    message: format!("expected protocol v{PROTO_VERSION}, got v{proto}"),
                },
            )
            .await;
            return;
        }
        _ => {
            let _ = write_frame(
                &mut writer,
                &DaemonFrame::Reject {
                    code: "expected_hello".to_owned(),
                    message: "first frame must be hello".to_owned(),
                },
            )
            .await;
            return;
        }
    }

    // Subscribe before sending the initial snapshot so updates are never missed.
    let mut rx = core.events.subscribe();
    let initial = core.snapshot.read().await.clone();
    if write_frame(&mut writer, &DaemonFrame::StateSnapshot(Box::new(initial)))
        .await
        .is_err()
    {
        return;
    }

    let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let _ = heartbeat.tick().await;
    let mut ping_nonce = 1u64;

    loop {
        tokio::select! {
            incoming = read_frame(&mut reader) => {
                match incoming {
                    Ok(DaemonFrame::Request { id, request }) => {
                        let rep = handle_rpc(&core, *request).await;
                        if write_frame(
                            &mut writer,
                            &DaemonFrame::Reply {
                                id,
                                ok: rep.ok,
                                message: rep.message,
                                payload: rep.payload,
                            },
                        )
                        .await
                        .is_err()
                        {
                            break;
                        }
                    }
                    Ok(DaemonFrame::Ping { nonce }) => {
                        if write_frame(&mut writer, &DaemonFrame::Pong { nonce }).await.is_err() {
                            break;
                        }
                    }
                    Ok(DaemonFrame::Pong { .. }) => {}
                    Ok(DaemonFrame::Bye { .. }) => break,
                    Ok(
                        DaemonFrame::Hello { .. }
                        | DaemonFrame::Welcome { .. }
                        | DaemonFrame::Reject { .. }
                        | DaemonFrame::Activate
                        | DaemonFrame::StateSnapshot(_)
                        | DaemonFrame::Reply { .. }
                        | DaemonFrame::Event { .. },
                    ) => {}
                    Err(_) => break,
                }
            }
            ev = rx.recv() => {
                match ev {
                    Ok(frame) => {
                        let is_bye = matches!(frame, DaemonFrame::Bye { .. });
                        if write_frame(&mut writer, &frame).await.is_err() || is_bye {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let snap = core.snapshot.read().await.clone();
                        if write_frame(&mut writer, &DaemonFrame::StateSnapshot(Box::new(snap))).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = heartbeat.tick() => {
                let nonce = ping_nonce;
                ping_nonce = ping_nonce.saturating_add(1);
                if write_frame(&mut writer, &DaemonFrame::Ping { nonce }).await.is_err() {
                    break;
                }
            }
        }
    }
    let _ = ClientRole::Ui;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::send_ipc_command;

    #[tokio::test]
    async fn daemon_handshake_rejects_mismatch_and_serves_ipc_commands() {
        let base = env::temp_dir().join(format!(
            "vundabar-desktop-daemon-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let paths = DesktopPaths::from_dirs(
            base.join("cfg"),
            base.join("cache"),
            base.join("cfg/ipc.sock"),
            base.join("cfg/daemon.sock"),
        );

        let daemon_paths = paths.clone();
        let handle = tokio::spawn(async move {
            let _ = run_daemon(daemon_paths, false).await;
        });

        // Wait up to 2 s for sockets to appear.
        for _ in 0..40 {
            if paths.ipc_socket.exists() && paths.daemon_socket.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(paths.ipc_socket.exists());
        assert!(paths.daemon_socket.exists());

        // 1. Version mismatch over daemon.sock is rejected loudly.
        let bad_conn = UnixStream::connect(&paths.daemon_socket).await;
        assert!(bad_conn.is_ok());
        if let Ok(mut stream) = bad_conn {
            assert!(
                write_frame(
                    &mut stream,
                    &DaemonFrame::Hello {
                        proto: 999,
                        role: ClientRole::Ui,
                        client_version: "test".to_owned(),
                    },
                )
                .await
                .is_ok()
            );
            let resp = read_frame(&mut stream).await;
            assert!(matches!(
                resp,
                Ok(DaemonFrame::Reject { ref code, .. }) if code == "version_mismatch"
            ));
        }

        // 2. Valid handshake receives Welcome + initial StateSnapshot.
        let good_conn = UnixStream::connect(&paths.daemon_socket).await;
        assert!(good_conn.is_ok());
        if let Ok(mut stream) = good_conn {
            assert!(
                write_frame(
                    &mut stream,
                    &DaemonFrame::Hello {
                        proto: PROTO_VERSION,
                        role: ClientRole::Ui,
                        client_version: "0.1.2".to_owned(),
                    },
                )
                .await
                .is_ok()
            );
            let welcome = read_frame(&mut stream).await;
            assert!(matches!(
                welcome,
                Ok(DaemonFrame::Welcome {
                    proto: PROTO_VERSION,
                    ..
                })
            ));
            let snap = read_frame(&mut stream).await;
            assert!(matches!(snap, Ok(DaemonFrame::StateSnapshot(_))));
        }

        // 3. IPC space toggle + status + clean quit.
        let space_reply = send_ipc_command(&paths.ipc_socket, "space read").await;
        assert!(space_reply.is_ok());
        if let Ok(text) = space_reply {
            assert!(text.contains("\"ok\":true"));
        }
        let status_reply = send_ipc_command(&paths.ipc_socket, "status").await;
        assert!(status_reply.is_ok());
        if let Ok(text) = status_reply {
            assert!(text.contains("\"active_space\":\"read\""));
        }
        let quit_reply = send_ipc_command(&paths.ipc_socket, "quit").await;
        assert!(quit_reply.is_ok());

        let _ = tokio::time::timeout(Duration::from_secs(3), handle).await;
        let _ = fs::remove_dir_all(&base);
    }
}
