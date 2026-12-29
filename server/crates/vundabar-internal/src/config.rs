//! Configuration for `vundabar-internal` (YAML + `VUNDABAR_*` env overrides).

use std::path::PathBuf;

use serde::Deserialize;

/// Fully validated runtime configuration for the policy airlock daemon.
#[derive(Debug, Clone)]
pub struct InternalConfig {
    pub ext_socket: PathBuf,
    pub external_peer_uid: u32,
    pub internal_rpc_socket: PathBuf,
    pub allow_writes: bool,
    pub allow_subprocesses: bool,
    pub allow_admin: bool,
    pub json_rpm: u32,
    pub media_rpm: u32,
    pub rate_burst: u32,
    pub max_streams_per_account: usize,
    pub max_streams_global: usize,
    pub auth_cache_ttl_secs: u64,
    pub auth_cache_max_entries: usize,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawConfig {
    ext_socket: Option<String>,
    external_peer_uid: Option<u32>,
    internal_rpc_socket: Option<String>,
    allow_writes: Option<bool>,
    allow_subprocesses: Option<bool>,
    allow_admin: Option<bool>,
    json_rpm: Option<u32>,
    media_rpm: Option<u32>,
    rate_burst: Option<u32>,
    max_streams_per_account: Option<usize>,
    max_streams_global: Option<usize>,
    auth_cache_ttl_secs: Option<u64>,
    auth_cache_max_entries: Option<usize>,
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

impl InternalConfig {
    /// Load from `VUNDABAR_INTERNAL_CONFIG` (optional) and environment overrides.
    pub fn load() -> Result<Self, ConfigError> {
        let env = |k: &str| std::env::var(k).ok();
        let yaml = match env("VUNDABAR_INTERNAL_CONFIG").filter(|v| !v.trim().is_empty()) {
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

        let ext_socket = PathBuf::from(
            get("VUNDABAR_EXT_SOCKET")
                .or(raw.ext_socket)
                .unwrap_or_else(|| "/run/vundabar-bridge/ext.sock".to_owned()),
        );
        let external_peer_uid = match get("VUNDABAR_EXTERNAL_PEER_UID") {
            Some(v) => v.parse::<u32>().map_err(|_| {
                ConfigError::Invalid(format!("invalid VUNDABAR_EXTERNAL_PEER_UID: {v}"))
            })?,
            None => raw
                .external_peer_uid
                .ok_or_else(|| ConfigError::Invalid("external_peer_uid is required".to_owned()))?,
        };
        let internal_rpc_socket = PathBuf::from(
            get("VUNDABAR_INTERNAL_RPC_SOCKET")
                .or(raw.internal_rpc_socket)
                .unwrap_or_else(|| "/run/vundabar-server/internal.sock".to_owned()),
        );
        let allow_writes = match get("VUNDABAR_ALLOW_WRITES") {
            Some(v) => vundabar_bridge_proto::parse_env_bool(&v, "VUNDABAR_ALLOW_WRITES")
                .map_err(ConfigError::Invalid)?,
            None => raw.allow_writes.unwrap_or(false),
        };
        let allow_subprocesses = match get("VUNDABAR_ALLOW_SUBPROCESSES") {
            Some(v) => vundabar_bridge_proto::parse_env_bool(&v, "VUNDABAR_ALLOW_SUBPROCESSES")
                .map_err(ConfigError::Invalid)?,
            None => raw.allow_subprocesses.unwrap_or(false),
        };
        let allow_admin = match get("VUNDABAR_ALLOW_ADMIN") {
            Some(v) => vundabar_bridge_proto::parse_env_bool(&v, "VUNDABAR_ALLOW_ADMIN")
                .map_err(ConfigError::Invalid)?,
            None => raw.allow_admin.unwrap_or(false),
        };
        let json_rpm = vundabar_bridge_proto::parse_env_u32(
            get("VUNDABAR_JSON_RPM"),
            raw.json_rpm,
            120,
            "json_rpm",
        )
        .map_err(ConfigError::Invalid)?;
        let media_rpm = vundabar_bridge_proto::parse_env_u32(
            get("VUNDABAR_MEDIA_RPM"),
            raw.media_rpm,
            300,
            "media_rpm",
        )
        .map_err(ConfigError::Invalid)?;
        let rate_burst = vundabar_bridge_proto::parse_env_u32(
            get("VUNDABAR_RATE_BURST"),
            raw.rate_burst,
            30,
            "rate_burst",
        )
        .map_err(ConfigError::Invalid)?;
        let max_streams_per_account = raw.max_streams_per_account.unwrap_or(4).clamp(1, 64);
        let max_streams_global = raw.max_streams_global.unwrap_or(16).clamp(1, 256);
        let auth_cache_ttl_secs = raw.auth_cache_ttl_secs.unwrap_or(15).clamp(1, 300);
        let auth_cache_max_entries = raw.auth_cache_max_entries.unwrap_or(256).clamp(16, 4096);

        Ok(Self {
            ext_socket,
            external_peer_uid,
            internal_rpc_socket,
            allow_writes,
            allow_subprocesses,
            allow_admin,
            json_rpm: json_rpm.clamp(1, 10_000),
            media_rpm: media_rpm.clamp(1, 20_000),
            rate_burst: rate_burst.clamp(1, 500),
            max_streams_per_account,
            max_streams_global,
            auth_cache_ttl_secs,
            auth_cache_max_entries,
        })
    }
}
