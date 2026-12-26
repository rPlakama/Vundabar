//! Linux `SO_PEERCRED` peer-UID verification and private `0600` Unix socket binding.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use tokio::net::{UnixListener, UnixStream};

/// Bind a Unix domain listener at `path`, replacing any stale socket file and
/// locking permissions to `0600` (owner read/write only).
pub fn bind_private_socket(path: &Path) -> io::Result<UnixListener> {
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Verify that the connected Unix domain peer runs under the current effective UID.
pub fn verify_same_uid(stream: &UnixStream) -> io::Result<()> {
    let cred = stream.peer_cred()?;
    // SAFETY: `geteuid(2)` is always safe to call and has no preconditions.
    let expected_uid = unsafe { libc::geteuid() };
    if cred.uid() != expected_uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "peer uid {} does not match daemon uid {expected_uid}",
                cred.uid()
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::os::unix::fs::MetadataExt;

    #[tokio::test]
    async fn private_socket_enforces_0600_and_same_uid() {
        let base =
            env::temp_dir().join(format!("vundabar-desktop-sock-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        assert!(fs::create_dir_all(&base).is_ok());
        let sock_path = base.join("test.sock");
        let listener = bind_private_socket(&sock_path);
        assert!(listener.is_ok());
        let Ok(listener) = listener else {
            return;
        };
        let mode = fs::metadata(&sock_path)
            .map(|m| m.mode() & 0o777)
            .unwrap_or(0);
        assert_eq!(mode, 0o600);

        let connect_fut = UnixStream::connect(&sock_path);
        let accept_fut = listener.accept();
        let (client_res, server_res) = tokio::join!(connect_fut, accept_fut);
        assert!(client_res.is_ok());
        assert!(server_res.is_ok());
        if let Ok((server_stream, _)) = server_res {
            assert!(verify_same_uid(&server_stream).is_ok());
        }
        let _ = fs::remove_dir_all(&base);
    }
}
