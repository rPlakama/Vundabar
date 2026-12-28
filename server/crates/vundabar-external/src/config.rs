//! Configuration for `vundabar-external` (YAML + `VUNDABAR_*` env overrides).

use std::net::SocketAddr;
use std::path::PathBuf;

use serde::Deserialize;

/// Ingress listener mode for `vundabar-external`.
#[derive(Debug, Clone)]
pub enum ListenMode {
    Unix { socket: PathBuf, mode: u32 },
    Tcp { bind_addr: SocketAddr },
}

/// Validated runtime configuration for the edge HTTP bridge.
#[derive(Debug, Clone)]
pub struct ExternalConfig {
    pub listen: ListenMode,
    pub ext_socket: PathBuf,
    pub trust_x_real_ip: bool,
    pub rate_limit_rpm: u32,
    pub rate_limit_burst: u32,
    pub rpc_timeout_secs: u64,
    /// Opt-in flag mounting `/api/v1/admin/*` routes on the edge router.
    /// Defaults to `false` (returns 404 locally without touching IPC).
    pub allow_admin: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawConfig {
    listen_mode: Option<String>,
    http_socket: Option<String>,
    bind_addr: Option<String>,
    ext_socket: Option<String>,
    trust_x_real_ip: Option<bool>,
    rate_limit_rpm: Option<u32>,
    rate_limit_burst: Option<u32>,
    rpc_timeout_secs: Option<u64>,
    allow_admin: Option<bool>,
}

/// Config load/validation error.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("configuration read error: {0}")]
    Read(#[from] std::io::Error),
    #[error("configuration YAML error: {0}")]
    Yaml(String),
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

impl ExternalConfig {
    pub fn load() -> Result<Self, ConfigError> {
        let env = |k: &str| std::env::var(k).ok();
        let yaml = match env("VUNDABAR_EXTERNAL_CONFIG").filter(|v| !v.trim().is_empty()) {
            Some(path) => Some(std::fs::read_to_string(path)?),
            None => None,
        };
        Self::from_yaml_and_env(yaml.as_deref(), &env)
    }

    pub fn from_yaml_and_env(
        yaml: Option<&str>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self, ConfigError> {
        let raw: RawConfig = match yaml {
            Some(text) if !text.trim().is_empty() => {
                serde_yaml_ng::from_str(text).map_err(|e| ConfigError::Yaml(e.to_string()))?
            }
            _ => RawConfig::default(),
        };
        let get = |k: &str| env(k).filter(|v| !v.trim().is_empty());

        let mode_str = get("VUNDABAR_LISTEN_MODE")
            .or(raw.listen_mode)
            .unwrap_or_else(|| "unix".to_owned())
            .to_ascii_lowercase();

        let (listen, default_trust_real_ip) = match mode_str.as_str() {
            "unix" => {
                let socket = PathBuf::from(
                    get("VUNDABAR_HTTP_SOCKET")
                        .or(raw.http_socket)
                        .unwrap_or_else(|| "/run/vundabar-external/http.sock".to_owned()),
                );
                (
                    ListenMode::Unix {
                        socket,
                        mode: 0o660,
                    },
                    true,
                )
            }
            "tcp" => {
                let addr_str = get("VUNDABAR_BIND_ADDR")
                    .or(raw.bind_addr)
                    .unwrap_or_else(|| "127.0.0.1:8098".to_owned());
                let bind_addr: SocketAddr = addr_str
                    .parse()
                    .map_err(|_| ConfigError::Invalid(format!("invalid bind_addr: {addr_str}")))?;
                (ListenMode::Tcp { bind_addr }, false)
            }
            other => {
                return Err(ConfigError::Invalid(format!(
                    "listen_mode must be 'unix' or 'tcp', got '{other}'"
                )));
            }
        };

        let ext_socket = PathBuf::from(
            get("VUNDABAR_EXT_SOCKET")
                .or(raw.ext_socket)
                .unwrap_or_else(|| "/run/vundabar-bridge/ext.sock".to_owned()),
        );
        let trust_x_real_ip = match get("VUNDABAR_TRUST_X_REAL_IP") {
            Some(v) => vundabar_bridge_proto::parse_env_bool(&v, "VUNDABAR_TRUST_X_REAL_IP")
                .map_err(ConfigError::Invalid)?,
            None => raw.trust_x_real_ip.unwrap_or(default_trust_real_ip),
        };
        let rate_limit_rpm = raw.rate_limit_rpm.unwrap_or(180).clamp(1, 20_000);
        let rate_limit_burst = raw.rate_limit_burst.unwrap_or(60).clamp(1, 2_000);
        let rpc_timeout_secs = raw.rpc_timeout_secs.unwrap_or(30).clamp(5, 120);
        let allow_admin = match get("VUNDABAR_ALLOW_ADMIN") {
            Some(v) => vundabar_bridge_proto::parse_env_bool(&v, "VUNDABAR_ALLOW_ADMIN")
                .map_err(ConfigError::Invalid)?,
            None => raw.allow_admin.unwrap_or(false),
        };

        Ok(Self {
            listen,
            ext_socket,
            trust_x_real_ip,
            rate_limit_rpm,
            rate_limit_burst,
            rpc_timeout_secs,
            allow_admin,
        })
    }
}
