//! Safe Linux `SO_PEERCRED` peer-UID verification, single-instance lock-guarded
//! group-readable (`0660`) Unix domain socket binding, and `accept()` backoff.

use std::fs::{self, File, OpenOptions};
use std::future::Future;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Semaphore;

const ACCEPT_BACKOFF_INITIAL: Duration = Duration::from_millis(50);
const ACCEPT_BACKOFF_MAX: Duration = Duration::from_secs(1);

/// Exclusive single-instance lock file guarding a Unix domain socket path.
/// Dropping the guard releases the advisory OS lock automatically.
#[derive(Debug)]
pub struct SocketLock {
    _file: File,
    path: PathBuf,
}

impl SocketLock {
    /// Lock file path corresponding to `socket_path` (`<socket>.lock`).
    #[must_use]
    pub fn lock_path_for(socket_path: &Path) -> PathBuf {
        let mut os = socket_path.as_os_str().to_os_string();
        os.push(".lock");
        PathBuf::from(os)
    }

    /// Acquire a non-blocking exclusive advisory lock for `socket_path` using
    /// safe `std::fs::File::try_lock()` (zero `unsafe`).
    pub fn acquire(socket_path: &Path) -> io::Result<Self> {
        let path = Self::lock_path_for(socket_path);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        file.try_lock().map_err(|err| match err {
            std::fs::TryLockError::WouldBlock => io::Error::new(
                io::ErrorKind::AddrInUse,
                format!(
                    "socket {} is already owned by a live process",
                    socket_path.display()
                ),
            ),
            std::fs::TryLockError::Error(io_err) => io_err,
        })?;
        Ok(Self { _file: file, path })
    }

    /// Path of the lock file held by this guard.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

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

/// Acquire a single-instance [`SocketLock`] before removing any stale socket
/// file and binding `path` with `mode`. Callers must hold the returned lock for
/// the lifetime of the listener.
pub fn bind_group_socket_locked(path: &Path, mode: u32) -> io::Result<(UnixListener, SocketLock)> {
    let lock = SocketLock::acquire(path)?;
    let listener = bind_group_socket(path, mode)?;
    Ok((listener, lock))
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

/// Bind a lock-guarded group-mode Unix listener, enforce `SO_PEERCRED` on every
/// accepted connection, back off on `accept()` errors (avoiding `EMFILE` spins),
/// cap concurrency with a `Semaphore`, and remove the socket file on shutdown.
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
    let (listener, _lock) = bind_group_socket_locked(socket_path, mode)?;
    let semaphore = Arc::new(Semaphore::new(max_connections.max(1)));
    let handler = Arc::new(handler);
    let mut accept_backoff = ACCEPT_BACKOFF_INITIAL;
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            _ = &mut shutdown => {
                break;
            }
            accepted = listener.accept() => {
                let (stream, _addr) = match accepted {
                    Ok(pair) => {
                        accept_backoff = ACCEPT_BACKOFF_INITIAL;
                        pair
                    }
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        tokio::select! {
                            _ = &mut shutdown => break,
                            _ = tokio::time::sleep(accept_backoff) => {}
                        }
                        accept_backoff = (accept_backoff * 2).min(ACCEPT_BACKOFF_MAX);
                        continue;
                    }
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
        let dir = env::temp_dir().join(format!("vundabar-proto-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let sock_path = dir.join("test.sock");
        let bound = bind_group_socket_locked(&sock_path, 0o660);
        assert!(bound.is_ok());
        if let Ok((listener, lock)) = bound {
            let meta = fs::metadata(&sock_path);
            assert_eq!(meta.ok().map(|m| m.mode() & 0o777), Some(0o660));
            // Second lock acquisition fails with AddrInUse while guard is live.
            let dup = SocketLock::acquire(&sock_path);
            assert_eq!(dup.err().map(|e| e.kind()), Some(io::ErrorKind::AddrInUse));
            let connect_fut = UnixStream::connect(&sock_path);
            let accept_fut = listener.accept();
            let (client_res, server_res) = tokio::join!(connect_fut, accept_fut);
            assert!(client_res.is_ok());
            assert!(server_res.is_ok());
            if let Ok((server_stream, _)) = server_res {
                let my_uid = fs::metadata(&sock_path).ok().map(|m| m.uid()).unwrap_or(0);
                assert!(verify_peer_uid(&server_stream, my_uid).is_ok());
                assert!(verify_peer_uid(&server_stream, my_uid.wrapping_add(1)).is_err());
            }
            drop(lock);
            // Re-acquiring succeeds once the previous lock guard is dropped.
            assert!(SocketLock::acquire(&sock_path).is_ok());
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
