//! XDG runtime, config, and cache directory resolution for Vundabar Desktop.
//!
//! Private directories (`config_dir`, `runtime_dir`) are created with mode
//! `0700` so Unix sockets and saved server credentials stay user-private.

use std::env;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Environment variable overrides (useful for isolated tests and multiple instances).
pub const ENV_CONFIG_DIR: &str = "VUNDABAR_DESKTOP_CONFIG_DIR";
pub const ENV_CACHE_DIR: &str = "VUNDABAR_DESKTOP_CACHE_DIR";
pub const ENV_IPC_SOCKET: &str = "VUNDABAR_DESKTOP_IPC_SOCKET";
pub const ENV_DAEMON_SOCKET: &str = "VUNDABAR_DESKTOP_DAEMON_SOCKET";
pub const ENV_SERVER_URL: &str = "VUNDABAR_SERVER_URL";
pub const ENV_API_KEY: &str = "VUNDABAR_API_KEY";

/// Resolved filesystem layout for one desktop user instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopPaths {
    pub config_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub state_db: PathBuf,
    pub ipc_socket: PathBuf,
    pub daemon_socket: PathBuf,
    pub daemon_log: PathBuf,
    pub permanent_media_dir: PathBuf,
    pub cache_media_dir: PathBuf,
}

impl DesktopPaths {
    /// Resolve XDG directories and optional environment overrides.
    pub fn resolve() -> io::Result<Self> {
        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;

        let config_dir = match env::var_os(ENV_CONFIG_DIR) {
            Some(v) if !v.is_empty() => PathBuf::from(v),
            _ => match env::var_os("XDG_CONFIG_HOME") {
                Some(v) if !v.is_empty() => PathBuf::from(v).join("vundabar-desktop"),
                _ => home.join(".config").join("vundabar-desktop"),
            },
        };

        let cache_dir = match env::var_os(ENV_CACHE_DIR) {
            Some(v) if !v.is_empty() => PathBuf::from(v),
            _ => match env::var_os("XDG_CACHE_HOME") {
                Some(v) if !v.is_empty() => PathBuf::from(v).join("vundabar-desktop"),
                _ => home.join(".cache").join("vundabar-desktop"),
            },
        };

        let ipc_socket = match env::var_os(ENV_IPC_SOCKET) {
            Some(v) if !v.is_empty() => PathBuf::from(v),
            _ => config_dir.join("ipc.sock"),
        };

        let daemon_socket = match env::var_os(ENV_DAEMON_SOCKET) {
            Some(v) if !v.is_empty() => PathBuf::from(v),
            _ => config_dir.join("daemon.sock"),
        };

        Ok(Self::from_dirs(
            config_dir,
            cache_dir,
            ipc_socket,
            daemon_socket,
        ))
    }

    /// Construct a layout rooted at explicit config/cache/socket paths (used in tests).
    #[must_use]
    pub fn from_dirs(
        config_dir: PathBuf,
        cache_dir: PathBuf,
        ipc_socket: PathBuf,
        daemon_socket: PathBuf,
    ) -> Self {
        let state_db = config_dir.join("state.db");
        let daemon_log = config_dir.join("daemon.log");
        let permanent_media_dir = config_dir.join("media");
        let cache_media_dir = cache_dir.join("media");
        Self {
            config_dir,
            cache_dir,
            state_db,
            ipc_socket,
            daemon_socket,
            daemon_log,
            permanent_media_dir,
            cache_media_dir,
        }
    }

    /// Ensure all directories exist with strict `0700` permissions on private dirs.
    pub fn ensure_dirs(&self) -> io::Result<()> {
        ensure_private_dir(&self.config_dir)?;
        ensure_private_dir(&self.permanent_media_dir)?;
        ensure_private_dir(&self.cache_dir)?;
        ensure_private_dir(&self.cache_media_dir)?;
        if let Some(parent) = self.ipc_socket.parent() {
            ensure_private_dir(parent)?;
        }
        if let Some(parent) = self.daemon_socket.parent() {
            ensure_private_dir(parent)?;
        }
        Ok(())
    }
}

/// Create `dir` (and parents) and enforce mode `0700` on `dir`.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let perms = fs::Permissions::from_mode(0o700);
    fs::set_permissions(dir, perms)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn private_dirs_use_0700_mode() {
        let base = env::temp_dir().join(format!(
            "vundabar-desktop-paths-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let paths = DesktopPaths::from_dirs(
            base.join("cfg"),
            base.join("cache"),
            base.join("cfg/ipc.sock"),
            base.join("cfg/daemon.sock"),
        );
        assert!(paths.ensure_dirs().is_ok());
        let mode = fs::metadata(&paths.config_dir)
            .map(|m| m.mode() & 0o777)
            .unwrap_or(0);
        assert_eq!(mode, 0o700);
        let _ = fs::remove_dir_all(&base);
    }
}
