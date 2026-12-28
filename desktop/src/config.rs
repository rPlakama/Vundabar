//! Minimal user-private JSON configuration store (`$XDG_CONFIG_HOME/vundabar-desktop/config.json`).

use std::env;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::paths::{ENV_API_KEY, ENV_SERVER_URL};
use crate::prefs::MpvPrefs;
use crate::secret::SecretString;

/// Authentication strategy for HTTP requests to `vundabar-server`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthMode {
    #[default]
    None,
    ApiKey,
    Session,
}

/// Runtime server connection profile passed to [`crate::client::VundabarClient`].
#[derive(Clone, Default)]
pub struct ServerProfile {
    pub server_url: String,
    pub auth_mode: AuthMode,
    pub credential: SecretString,
}

/// Persisted desktop configuration on disk (mode `0600`).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DesktopConfig {
    pub server_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    pub mpv_prefs: MpvPrefs,
}

impl DesktopConfig {
    /// Load config from disk, applying `VUNDABAR_SERVER_URL` / `VUNDABAR_API_KEY` overrides.
    pub fn load(path: &Path) -> Self {
        let mut cfg = fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .unwrap_or_default();
        if let Ok(url) = env::var(ENV_SERVER_URL) {
            let trimmed = url.trim();
            if !trimmed.is_empty() {
                cfg.server_url = trimmed.trim_end_matches('/').to_owned();
            }
        }
        if let Ok(key) = env::var(ENV_API_KEY) {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                cfg.api_key = Some(trimmed.to_owned());
            }
        }
        cfg.mpv_prefs = cfg.mpv_prefs.clamped();
        cfg
    }

    /// Persist config atomically with mode `0600`.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            crate::paths::ensure_private_dir(parent)?;
        }
        let body = serde_json::to_string_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, body)?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Build a [`ServerProfile`] using the configured API key (if any).
    #[must_use]
    pub fn profile_api_key(&self) -> ServerProfile {
        match self
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(key) => ServerProfile {
                server_url: self.server_url.clone(),
                auth_mode: AuthMode::ApiKey,
                credential: SecretString::new(key),
            },
            None => ServerProfile {
                server_url: self.server_url.clone(),
                auth_mode: AuthMode::None,
                credential: SecretString::default(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrips_with_0600_mode() {
        let dir = env::temp_dir().join(format!("vundabar-cfg-test-{}", std::process::id()));
        let path = dir.join("config.json");
        let _ = fs::remove_dir_all(&dir);
        let cfg = DesktopConfig {
            server_url: "http://127.0.0.1:8097".to_owned(),
            api_key: Some("vnd_test".to_owned()),
            mpv_prefs: MpvPrefs::default(),
        };
        assert!(cfg.save(&path).is_ok());
        let mode = fs::metadata(&path)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0);
        assert_eq!(mode, 0o600);
        let loaded: DesktopConfig = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        assert_eq!(loaded.server_url, "http://127.0.0.1:8097");
        assert_eq!(loaded.api_key.as_deref(), Some("vnd_test"));
        let _ = fs::remove_dir_all(&dir);
    }
}
