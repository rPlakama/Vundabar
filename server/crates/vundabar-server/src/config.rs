//! Configuration loader: YAML file (`VUNDABAR_CONFIG`) + environment overrides.
//!
//! Precedence: built-in defaults < YAML file < `VUNDABAR_*` environment
//! variables. Validation rejects unsafe configurations (missing/unreadable
//! library roots, storage directories inside a read-only library root, bad
//! bind addresses, duplicate library names/roots) before any DB is opened.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vundabar_types::{LibraryKind, MediaSpace};

/// Default bind address shared with the docs and local test app.
pub const DEFAULT_BIND_ADDR: &str = "127.0.0.1:8097";
/// Default fsync batching interval in seconds.
pub const DEFAULT_FSYNC_INTERVAL_SECS: u64 = 20;
/// Default in-memory fuzzy search index budget.
pub const DEFAULT_SEARCH_BUDGET_MIB: u64 = 64;
/// Default AO3 base URL.
pub const DEFAULT_AO3_BASE_URL: &str = "https://archiveofourown.org";

/// A declarative library entry from `env.yaml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeclarativeLibrary {
    pub name: String,
    pub space: MediaSpace,
    pub kind: LibraryKind,
    pub root_path: String,
    #[serde(default)]
    pub options: serde_json::Value,
}

/// Fully validated runtime configuration.
#[derive(Debug, Clone)]
pub struct Config {
    pub bind_addr: SocketAddr,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub transcode_dir: PathBuf,
    pub fsync_interval_secs: u64,
    pub secure_cookies: bool,
    pub search_index_budget_mib: u64,
    pub hw_transcode: String,
    pub imperative_libraries: bool,
    pub declarative_libraries: Vec<DeclarativeLibrary>,
    pub ao3_base_url: String,
    pub ao3_rate_limit_rpm: u32,
    pub ao3_flaresolverr_url: Option<String>,
    /// Test/operator escape hatch for explicitly configured local provider
    /// endpoints (e.g. Ollama on loopback). Untrusted metadata URLs are always
    /// fetched through the strict SSRF-safe client regardless of this flag.
    pub allow_private_provider_endpoints: bool,
    /// Optional Unix domain socket path for `vundabar-internal` RPC.
    pub internal_rpc_socket: Option<PathBuf>,
    /// Required peer UID allowed to connect to `internal_rpc_socket` (`SO_PEERCRED`).
    pub internal_rpc_peer_uid: Option<u32>,
    /// Whether internal RPC calls may spawn external subprocesses (`ffmpeg`,
    /// `unrar`, `mutool`, `ddjvu`). Defaults to `false` (cache/direct-play only).
    pub internal_rpc_allow_subprocesses: bool,
    /// Opt-in flag allowing opted-in admin API keys (`allow_external = true` +
    /// `admin` scope) to invoke `/api/v1/admin/*` over the external bridge.
    /// Defaults to `false`.
    pub internal_rpc_allow_admin: bool,
    pub user_agent: String,
}

/// Raw YAML shape (all fields optional; defaults fill the rest).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawConfig {
    server: RawServer,
    storage: RawStorage,
    security: RawSecurity,
    search_index_budget_mib: Option<u64>,
    hw_transcode: Option<String>,
    imperative_libraries: Option<bool>,
    declarative_libraries: Vec<RawLibrary>,
    ao3: RawAo3,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawServer {
    bind_addr: Option<String>,
    internal_rpc_socket: Option<String>,
    internal_rpc_peer_uid: Option<u32>,
    internal_rpc_allow_subprocesses: Option<bool>,
    internal_rpc_allow_admin: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawStorage {
    data_dir: Option<String>,
    cache_dir: Option<String>,
    transcode_dir: Option<String>,
    fsync_interval_secs: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawSecurity {
    secure_cookies: Option<bool>,
    /// Allow explicitly configured provider endpoints (local LLM / translation /
    /// AO3 mock servers in tests) to resolve to private/loopback addresses.
    /// Untrusted URLs (cover art, provider search by arbitrary URL) stay strict.
    allow_private_provider_endpoints: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawAo3 {
    base_url: Option<String>,
    rate_limit_rpm: Option<u32>,
    flaresolverr_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawLibrary {
    name: String,
    space: String,
    kind: String,
    root_path: String,
    #[serde(default)]
    options: Option<serde_json::Value>,
}

/// Config load/validation error.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("configuration file {path} could not be read: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("configuration YAML is invalid: {0}")]
    Yaml(String),
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

/// Raw env accessor used by [`Config::load`] and injectable in tests.
pub type EnvFn<'a> = &'a dyn Fn(&str) -> Option<String>;

impl Config {
    /// Load configuration from `VUNDABAR_CONFIG` (and env overrides).
    pub fn load() -> Result<Self, ConfigError> {
        let env = |key: &str| std::env::var(key).ok();
        let path = env("VUNDABAR_CONFIG").filter(|v| !v.trim().is_empty());
        let yaml = match path {
            Some(path) => Some((
                PathBuf::from(&path),
                std::fs::read_to_string(&path).map_err(|source| ConfigError::Read {
                    path: PathBuf::from(path),
                    source,
                })?,
            )),
            None => None,
        };
        let yaml_ref = yaml.as_ref().map(|(_, text)| text.as_str());
        Self::from_yaml_and_env(yaml_ref, &env)
    }

    /// Parse YAML (optional) and apply env overrides, then validate.
    pub fn from_yaml_and_env(yaml: Option<&str>, env: EnvFn<'_>) -> Result<Self, ConfigError> {
        let raw: RawConfig = match yaml {
            Some(text) if !text.trim().is_empty() => {
                serde_yaml_ng::from_str(text).map_err(|e| ConfigError::Yaml(e.to_string()))?
            }
            _ => RawConfig::default(),
        };

        let get = |key: &str| env(key).filter(|v| !v.trim().is_empty());

        let bind_str = get("VUNDABAR_BIND_ADDR")
            .or(raw.server.bind_addr)
            .unwrap_or_else(|| DEFAULT_BIND_ADDR.to_owned());
        let bind_addr: SocketAddr = bind_str
            .parse()
            .map_err(|_| ConfigError::Invalid(format!("invalid server.bind_addr: {bind_str}")))?;

        let data_dir = resolve_dir(
            get("VUNDABAR_DATA_DIR")
                .or(raw.storage.data_dir)
                .unwrap_or_else(|| "vundabar-data".to_owned()),
            "storage.data_dir",
        )?;
        let cache_dir = resolve_dir(
            get("VUNDABAR_CACHE_DIR")
                .or(raw.storage.cache_dir)
                .unwrap_or_else(|| "vundabar-cache".to_owned()),
            "storage.cache_dir",
        )?;
        let transcode_dir = resolve_dir(
            get("VUNDABAR_TRANSCODE_DIR")
                .or(raw.storage.transcode_dir)
                .unwrap_or_else(|| "vundabar-transcode".to_owned()),
            "storage.transcode_dir",
        )?;

        let fsync_interval_secs = match get("VUNDABAR_FSYNC_INTERVAL_SECS") {
            Some(value) => value.parse().map_err(|_| {
                ConfigError::Invalid(format!("invalid VUNDABAR_FSYNC_INTERVAL_SECS: {value}"))
            })?,
            None => raw
                .storage
                .fsync_interval_secs
                .unwrap_or(DEFAULT_FSYNC_INTERVAL_SECS),
        };
        if fsync_interval_secs > 3600 {
            return Err(ConfigError::Invalid(
                "storage.fsync_interval_secs must be <= 3600".into(),
            ));
        }

        let secure_cookies = match get("VUNDABAR_SECURE_COOKIES") {
            Some(value) => parse_bool(&value, "VUNDABAR_SECURE_COOKIES")?,
            None => raw.security.secure_cookies.unwrap_or(false),
        };

        let search_index_budget_mib = match get("VUNDABAR_SEARCH_BUDGET_MIB") {
            Some(value) => value.parse().map_err(|_| {
                ConfigError::Invalid(format!("invalid VUNDABAR_SEARCH_BUDGET_MIB: {value}"))
            })?,
            None => raw
                .search_index_budget_mib
                .unwrap_or(DEFAULT_SEARCH_BUDGET_MIB),
        };
        if !(8..=1024).contains(&search_index_budget_mib) {
            return Err(ConfigError::Invalid(
                "search_index_budget_mib must be between 8 and 1024".into(),
            ));
        }

        let hw_transcode = get("VUNDABAR_HW_TRANSCODE")
            .or(raw.hw_transcode)
            .unwrap_or_else(|| "none".to_owned());
        if !matches!(
            hw_transcode.as_str(),
            "auto" | "none" | "vaapi" | "qsv" | "nvenc"
        ) {
            return Err(ConfigError::Invalid(format!(
                "hw_transcode must be auto|none|vaapi|qsv|nvenc, got {hw_transcode}"
            )));
        }

        let imperative_libraries = match get("VUNDABAR_IMPERATIVE_LIBRARIES") {
            Some(value) => parse_bool(&value, "VUNDABAR_IMPERATIVE_LIBRARIES")?,
            None => raw.imperative_libraries.unwrap_or(true),
        };

        let ao3_base_url = get("VUNDABAR_AO3_BASE_URL")
            .or(raw.ao3.base_url)
            .unwrap_or_else(|| DEFAULT_AO3_BASE_URL.to_owned());
        if !ao3_base_url.starts_with("http://") && !ao3_base_url.starts_with("https://") {
            return Err(ConfigError::Invalid(format!(
                "ao3.base_url must be http(s), got {ao3_base_url}"
            )));
        }
        let ao3_rate_limit_rpm = raw.ao3.rate_limit_rpm.unwrap_or(20).clamp(1, 120);
        let ao3_flaresolverr_url =
            get("VUNDABAR_AO3_FLARESOLVERR_URL").or(raw.ao3.flaresolverr_url);
        let allow_private_provider_endpoints =
            match get("VUNDABAR_ALLOW_PRIVATE_PROVIDER_ENDPOINTS") {
                Some(value) => parse_bool(&value, "VUNDABAR_ALLOW_PRIVATE_PROVIDER_ENDPOINTS")?,
                None => raw
                    .security
                    .allow_private_provider_endpoints
                    .unwrap_or(false),
            };

        let mut declarative_libraries = Vec::with_capacity(raw.declarative_libraries.len());
        for lib in raw.declarative_libraries {
            let space = MediaSpace::parse(&lib.space).ok_or_else(|| {
                ConfigError::Invalid(format!(
                    "library '{}' has invalid space '{}' (watch|read)",
                    lib.name, lib.space
                ))
            })?;
            let kind = LibraryKind::parse(&lib.kind).ok_or_else(|| {
                ConfigError::Invalid(format!(
                    "library '{}' has invalid kind '{}'",
                    lib.name, lib.kind
                ))
            })?;
            if kind.space() != space {
                return Err(ConfigError::Invalid(format!(
                    "library '{}': kind '{}' does not belong to space '{}'",
                    lib.name,
                    kind.as_str(),
                    space.as_str()
                )));
            }
            let root = resolve_dir(lib.root_path, &format!("library '{}' root_path", lib.name))?;
            declarative_libraries.push(DeclarativeLibrary {
                name: lib.name,
                space,
                kind,
                root_path: root.to_string_lossy().into_owned(),
                options: lib.options.unwrap_or_else(|| serde_json::json!({})),
            });
        }

        let internal_rpc_socket = get("VUNDABAR_INTERNAL_RPC_SOCKET")
            .or(raw.server.internal_rpc_socket)
            .map(PathBuf::from);
        let internal_rpc_peer_uid = match get("VUNDABAR_INTERNAL_RPC_PEER_UID") {
            Some(value) => Some(value.parse::<u32>().map_err(|_| {
                ConfigError::Invalid(format!("invalid VUNDABAR_INTERNAL_RPC_PEER_UID: {value}"))
            })?),
            None => raw.server.internal_rpc_peer_uid,
        };
        let internal_rpc_allow_subprocesses = match get("VUNDABAR_INTERNAL_RPC_ALLOW_SUBPROCESSES")
        {
            Some(value) => parse_bool(&value, "VUNDABAR_INTERNAL_RPC_ALLOW_SUBPROCESSES")?,
            None => raw.server.internal_rpc_allow_subprocesses.unwrap_or(false),
        };
        let internal_rpc_allow_admin = match get("VUNDABAR_INTERNAL_RPC_ALLOW_ADMIN") {
            Some(value) => parse_bool(&value, "VUNDABAR_INTERNAL_RPC_ALLOW_ADMIN")?,
            None => raw.server.internal_rpc_allow_admin.unwrap_or(false),
        };

        let config = Self {
            bind_addr,
            data_dir,
            cache_dir,
            transcode_dir,
            fsync_interval_secs,
            secure_cookies,
            search_index_budget_mib,
            hw_transcode,
            imperative_libraries,
            declarative_libraries,
            ao3_base_url,
            ao3_rate_limit_rpm,
            ao3_flaresolverr_url,
            allow_private_provider_endpoints,
            internal_rpc_socket,
            internal_rpc_peer_uid,
            internal_rpc_allow_subprocesses,
            internal_rpc_allow_admin,
            user_agent: format!("Vundabar/{}", env!("CARGO_PKG_VERSION")),
        };
        config.validate()?;
        Ok(config)
    }

    /// Validate library roots and directory isolation.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let mut seen_names = std::collections::HashSet::new();
        let mut seen_roots = std::collections::HashSet::new();
        let storage_dirs = [
            ("data_dir", &self.data_dir),
            ("cache_dir", &self.cache_dir),
            ("transcode_dir", &self.transcode_dir),
        ];
        for (label, dir) in storage_dirs {
            for lib in &self.declarative_libraries {
                let root = Path::new(&lib.root_path);
                if dir.starts_with(root) {
                    return Err(ConfigError::Invalid(format!(
                        "{label} ({}) must not be inside library '{}' root ({}) — library roots are strictly read-only",
                        dir.display(),
                        lib.name,
                        root.display()
                    )));
                }
            }
        }
        for lib in &self.declarative_libraries {
            if !seen_names.insert(lib.name.to_ascii_lowercase()) {
                return Err(ConfigError::Invalid(format!(
                    "duplicate declarative library name '{}'",
                    lib.name
                )));
            }
            let root = Path::new(&lib.root_path);
            if !seen_roots.insert(root.to_path_buf()) {
                return Err(ConfigError::Invalid(format!(
                    "duplicate declarative library root '{}'",
                    root.display()
                )));
            }
            let meta = std::fs::metadata(root).map_err(|e| {
                ConfigError::Invalid(format!(
                    "library '{}' root_path {} is not accessible: {e}",
                    lib.name,
                    root.display()
                ))
            })?;
            if !meta.is_dir() {
                return Err(ConfigError::Invalid(format!(
                    "library '{}' root_path {} is not a directory",
                    lib.name,
                    root.display()
                )));
            }
            std::fs::read_dir(root).map_err(|e| {
                ConfigError::Invalid(format!(
                    "library '{}' root_path {} is not readable: {e}",
                    lib.name,
                    root.display()
                ))
            })?;
        }
        if self.internal_rpc_socket.is_some() && self.internal_rpc_peer_uid.is_none() {
            return Err(ConfigError::Invalid(
                "server.internal_rpc_peer_uid is required when server.internal_rpc_socket is set"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Whether startup tracing is enabled (`VUNDABAR_STARTUP_TRACE=1`).
    #[must_use]
    pub fn startup_trace_enabled() -> bool {
        std::env::var("VUNDABAR_STARTUP_TRACE")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    }

    /// Convenience test configuration rooted at `root` (no declarative
    /// libraries, fsync batching disabled, ephemeral bind address). Integration
    /// tests use this so every instance is isolated in a temp directory.
    pub fn for_test_root(root: &Path) -> Result<Self, ConfigError> {
        let root = if root.is_absolute() {
            root.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|e| ConfigError::Invalid(format!("cwd unavailable: {e}")))?
                .join(root)
        };
        std::fs::create_dir_all(&root).map_err(|source| ConfigError::Read {
            path: root.clone(),
            source,
        })?;
        Ok(Self {
            bind_addr: "127.0.0.1:0"
                .parse()
                .map_err(|_| ConfigError::Invalid("invalid test bind address".into()))?,
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
            transcode_dir: root.join("transcode"),
            fsync_interval_secs: 0,
            secure_cookies: false,
            search_index_budget_mib: DEFAULT_SEARCH_BUDGET_MIB,
            hw_transcode: "none".to_owned(),
            imperative_libraries: true,
            declarative_libraries: Vec::new(),
            ao3_base_url: DEFAULT_AO3_BASE_URL.to_owned(),
            ao3_rate_limit_rpm: 20,
            ao3_flaresolverr_url: None,
            allow_private_provider_endpoints: false,
            internal_rpc_socket: None,
            internal_rpc_peer_uid: None,
            internal_rpc_allow_subprocesses: false,
            internal_rpc_allow_admin: false,
            user_agent: "Vundabar/test".to_owned(),
        })
    }

    /// Library directory helper: ensure storage dirs exist.
    pub fn ensure_storage_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        std::fs::create_dir_all(&self.cache_dir)?;
        std::fs::create_dir_all(&self.transcode_dir)?;
        Ok(())
    }
}

fn parse_bool(value: &str, key: &str) -> Result<bool, ConfigError> {
    vundabar_bridge_proto::parse_env_bool(value, key).map_err(ConfigError::Invalid)
}

fn resolve_dir(value: String, field: &str) -> Result<PathBuf, ConfigError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(ConfigError::Invalid(format!("{field} must not be empty")));
    }
    let path = PathBuf::from(trimmed);
    if path.is_absolute() {
        Ok(path)
    } else {
        let cwd = std::env::current_dir()
            .map_err(|e| ConfigError::Invalid(format!("cannot resolve {field}: {e}")))?;
        Ok(cwd.join(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_env() -> impl Fn(&str) -> Option<String> {
        |_| None
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vundabar-config-test-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn defaults_load_without_yaml() {
        let env = base_env();
        let cfg = Config::from_yaml_and_env(None, &env);
        assert!(
            cfg.is_ok(),
            "default config should validate: {:?}",
            cfg.err()
        );
        if let Ok(cfg) = cfg {
            assert_eq!(cfg.bind_addr.to_string(), DEFAULT_BIND_ADDR);
            assert_eq!(cfg.fsync_interval_secs, DEFAULT_FSYNC_INTERVAL_SECS);
            assert_eq!(cfg.search_index_budget_mib, DEFAULT_SEARCH_BUDGET_MIB);
            assert!(cfg.imperative_libraries);
            assert_eq!(cfg.hw_transcode, "none");
        }
    }

    #[test]
    fn yaml_values_parse_and_env_overrides() {
        let lib_root = temp_dir("root");
        let yaml = format!(
            r#"
server:
  bind_addr: "127.0.0.1:9100"
storage:
  data_dir: "/tmp/vundabar-test-data"
  cache_dir: "/tmp/vundabar-test-cache"
  transcode_dir: "/tmp/vundabar-test-transcode"
  fsync_interval_secs: 5
security:
  secure_cookies: true
search_index_budget_mib: 16
hw_transcode: auto
imperative_libraries: false
declarative_libraries:
  - name: "Films"
    space: watch
    kind: films
    root_path: "{}"
"#,
            lib_root.display()
        );
        let env = |key: &str| match key {
            "VUNDABAR_BIND_ADDR" => Some("127.0.0.1:9300".to_owned()),
            "VUNDABAR_SEARCH_BUDGET_MIB" => Some("32".to_owned()),
            _ => None,
        };
        let cfg = Config::from_yaml_and_env(Some(&yaml), &env);
        assert!(cfg.is_ok(), "config should validate: {:?}", cfg.err());
        if let Ok(cfg) = cfg {
            // env wins over YAML
            assert_eq!(cfg.bind_addr.to_string(), "127.0.0.1:9300");
            assert_eq!(cfg.search_index_budget_mib, 32);
            // yaml wins over defaults
            assert!(cfg.secure_cookies);
            assert_eq!(cfg.fsync_interval_secs, 5);
            assert_eq!(cfg.hw_transcode, "auto");
            assert!(!cfg.imperative_libraries);
            assert_eq!(cfg.declarative_libraries.len(), 1);
        }
        let _ = std::fs::remove_dir_all(&lib_root);
    }

    #[test]
    fn missing_library_root_is_rejected() {
        let yaml = r#"
declarative_libraries:
  - name: "Missing"
    space: watch
    kind: films
    root_path: "/definitely/not/a/real/vundabar/library/path"
"#;
        let env = base_env();
        let err = Config::from_yaml_and_env(Some(yaml), &env);
        assert!(matches!(err, Err(ConfigError::Invalid(_))));
    }

    #[test]
    fn storage_inside_library_root_is_rejected() {
        let root = temp_dir("inside");
        let yaml = format!(
            r#"
storage:
  data_dir: "{}/data"
  cache_dir: "/tmp/vundabar-cache-outside"
  transcode_dir: "/tmp/vundabar-transcode-outside"
declarative_libraries:
  - name: "Read"
    space: read
    kind: manga
    root_path: "{}"
"#,
            root.display(),
            root.display()
        );
        let env = base_env();
        let err = Config::from_yaml_and_env(Some(&yaml), &env);
        assert!(matches!(err, Err(ConfigError::Invalid(_))));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn kind_space_mismatch_is_rejected() {
        let root = temp_dir("mismatch");
        let yaml = format!(
            r#"
declarative_libraries:
  - name: "Wrong"
    space: read
    kind: films
    root_path: "{}"
"#,
            root.display()
        );
        let env = base_env();
        let err = Config::from_yaml_and_env(Some(&yaml), &env);
        assert!(matches!(err, Err(ConfigError::Invalid(_))));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn relative_storage_dirs_are_resolved_absolute() {
        let env = base_env();
        let cfg = Config::from_yaml_and_env(None, &env);
        assert!(cfg.is_ok());
        if let Ok(cfg) = cfg {
            assert!(cfg.data_dir.is_absolute());
            assert!(cfg.cache_dir.is_absolute());
            assert!(cfg.transcode_dir.is_absolute());
        }
    }
}
