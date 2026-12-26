//! Default launcher and IPC client helpers for `vundabar-desktop`.
//!
//! Lifecycle (Musika pattern):
//! 1. Probe `ipc.sock`; if a live core daemon answers, ask it to `show`.
//! 2. Otherwise spawn a detached `vundabar-desktop --daemon` in a new session
//!    (`setsid`), wait up to 5 s for `ipc.sock` + `daemon.sock`, then send `show`.
//! 3. `vundabar-desktop --ui` replaces the current process with sibling
//!    `vundabar-desktop-ui` via `exec(2)` so GUI libraries never enter the core.

use std::env;
use std::fs::OpenOptions;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

use crate::daemon::resolve_ui_binary;
use crate::paths::DesktopPaths;

const DAEMON_START_TIMEOUT: Duration = Duration::from_secs(5);

/// Send one text line command to `ipc.sock` and read the single-line JSON reply.
pub async fn send_ipc_command(socket_path: &Path, command: &str) -> io::Result<String> {
    let mut stream = UnixStream::connect(socket_path).await?;
    stream.write_all(command.as_bytes()).await?;
    stream.write_all(b"\n").await?;
    stream.flush().await?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "ipc command timed out"))??;
    Ok(line.trim().to_owned())
}

/// Ensure the headless core daemon is running, then ask it to show/raise the UI.
pub async fn launch_or_show(paths: &DesktopPaths) -> io::Result<String> {
    if send_ipc_command(&paths.ipc_socket, "ping").await.is_ok() {
        return send_ipc_command(&paths.ipc_socket, "show").await;
    }
    spawn_detached_daemon(paths)?;
    let deadline = Instant::now() + DAEMON_START_TIMEOUT;
    while Instant::now() < deadline {
        if paths.ipc_socket.exists()
            && paths.daemon_socket.exists()
            && send_ipc_command(&paths.ipc_socket, "ping").await.is_ok()
        {
            return send_ipc_command(&paths.ipc_socket, "show").await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        format!(
            "vundabar-desktop daemon did not become ready (see {})",
            paths.daemon_log.display()
        ),
    ))
}

fn spawn_detached_daemon(paths: &DesktopPaths) -> io::Result<()> {
    paths.ensure_dirs()?;
    let exe = env::current_exe()?;
    let log_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&paths.daemon_log)?;
    let log_err = log_file.try_clone()?;

    let mut cmd = Command::new(exe);
    cmd.arg("--daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::from(log_err));
    fn detach_session() -> io::Result<()> {
        // SAFETY: `setsid(2)` is async-signal-safe and starts a new session for
        // the detached child daemon process between `fork` and `exec`.
        let rc = unsafe { libc::setsid() };
        if rc == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    // SAFETY: `detach_session` only invokes async-signal-safe `libc::setsid`
    // and reads `errno` on failure.
    unsafe {
        cmd.pre_exec(detach_session);
    }
    let _child = cmd.spawn()?;
    Ok(())
}

/// Replace the current process with the sibling `vundabar-desktop-ui` binary.
pub fn exec_ui_child(paths: &DesktopPaths) -> io::Error {
    let ui_bin = resolve_ui_binary();
    let mut cmd = Command::new(&ui_bin);
    cmd.env("VUNDABAR_DESKTOP_DAEMON_SOCKET", &paths.daemon_socket)
        .env("VUNDABAR_DESKTOP_IPC_SOCKET", &paths.ipc_socket);
    cmd.exec()
}
