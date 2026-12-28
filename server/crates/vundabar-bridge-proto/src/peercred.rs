//! Safe Linux `SO_PEERCRED` peer-UID verification and group-readable (`0660`)
//! Unix domain socket binding.

use std::fs;
use std::future::Future;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Semaphore;

/// Bind a Unix domain listener at `path`, removing any stale socket file first,
/// and set its file mode (typically `0o660` for dedicated socket groups).
pub fn bind_group_socket(path: &Path, mode: u32) -> io::Result<UnixListener> {
    if path.exists() {
        fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(listener)
}

/// Verify that the connected Unix domain peer runs under `expected_uid`.
///
/// Uses `tokio::net::UnixStream::peer_cred()`, which wraps `SO_PEERCRED` in
/// safe Rust with no `unsafe` blocks required.
pub fn verify_peer_uid(stream: &UnixStream, expected_uid: u32) -> io::Result<()> {
    let cred = stream.peer_cred()?;
    if cred.uid() != expected_uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "peer uid {} does not match expected uid {expected_uid}",
                cred.uid()
            ),
        ));
    }
    Ok(())
}

/// Bind a group-mode Unix listener, enforce `SO_PEERCRED` on every accepted
/// connection, cap concurrency with a `Semaphore`, and remove the socket file
/// on clean shutdown.
pub async fn serve_unix_listener<Shutdown, Handler, HandlerFut>(
    socket_path: &Path,
    mode: u32,
    expected_peer_uid: u32,
    max_connections: usize,
    shutdown: Shutdown,
    handler: Handler,
) -> io::Result<()>
where
    Shutdown: Future<Output = ()>,
    Handler: Fn(UnixStream) -> HandlerFut + Send + Sync + 'static,
    HandlerFut: Future<Output = ()> + Send + 'static,
{
    let listener = bind_group_socket(socket_path, mode)?;
    let semaphore = Arc::new(Semaphore::new(max_connections.max(1)));
    let handler = Arc::new(handler);
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            _ = &mut shutdown => {
                break;
            }
            accepted = listener.accept() => {
                let (stream, _addr) = match accepted {
                    Ok(pair) => pair,
                    Err(_) => continue,
                };
                if verify_peer_uid(&stream, expected_peer_uid).is_err() {
                    continue;
                }
                let Ok(permit) = Arc::clone(&semaphore).try_acquire_owned() else {
                    continue;
                };
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    let _permit = permit;
                    handler(stream).await;
                });
            }
        }
    }

    let _ = fs::remove_file(socket_path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::os::unix::fs::MetadataExt;

    #[tokio::test]
    async fn group_socket_sets_mode_and_checks_uid() {
        let base =
            env::temp_dir().join(format!("vundabar-bridge-sock-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        assert!(fs::create_dir_all(&base).is_ok());
        let sock_path = base.join("bridge.sock");
        let listener = bind_group_socket(&sock_path, 0o660);
        assert!(listener.is_ok());
        let Ok(listener) = listener else {
            return;
        };
        let mode = fs::metadata(&sock_path)
            .map(|m| m.mode() & 0o777)
            .unwrap_or(0);
        assert_eq!(mode, 0o660);

        let (client_res, server_res) =
            tokio::join!(UnixStream::connect(&sock_path), listener.accept());
        assert!(client_res.is_ok());
        assert!(server_res.is_ok());
        if let Ok((server_stream, _)) = server_res {
            let actual_uid = server_stream
                .peer_cred()
                .map(|c| c.uid())
                .unwrap_or(u32::MAX);
            assert!(verify_peer_uid(&server_stream, actual_uid).is_ok());
            let wrong_uid = actual_uid.wrapping_add(1);
            let err = verify_peer_uid(&server_stream, wrong_uid);
            assert!(matches!(err, Err(e) if e.kind() == io::ErrorKind::PermissionDenied));
        }
        let _ = fs::remove_dir_all(&base);
    }
}
