//! Shared application state: configuration, databases, event bus, job
//! registry, SSRF-safe HTTP client, search index and transcode manager.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use vundabar_ao3::{RateGovernor, SharedGovernor};
use vundabar_metadata::SafeHttpClient;

use crate::auth::qr_auth::QrPairingStore;
use crate::config::Config;
use crate::db::{Db, now_ms};
use crate::events::{EVENT_CHANNEL_CAPACITY, EventBus};
use crate::jobs::JobRegistry;
use crate::search::SearchService;
use crate::startup_trace::StartupTrace;
use crate::watch::playback::TranscodeManager;
use crate::watch::playback::ticket::DirectPlayTickets;

/// Build identity version string.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Build identity git revision (set by `build.rs`).
pub const GIT_REV: &str = env!("VUNDABAR_GIT_REV");

/// Shared state handed to every Axum handler via `State<Arc<AppState>>`.
pub struct AppState {
    pub config: Arc<Config>,
    pub db: Arc<Db>,
    pub events: Arc<EventBus>,
    pub jobs: Arc<JobRegistry>,
    pub http: Arc<SafeHttpClient>,
    pub ao3_governor: SharedGovernor,
    pub search: Arc<SearchService>,
    pub transcode: Arc<TranscodeManager>,
    pub playback_tickets: Arc<DirectPlayTickets>,
    pub qr_pairings: Arc<QrPairingStore>,
    pub started_at: Instant,
    pub git_rev: String,
    pub version: String,
    pub instance_id: String,
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("version", &self.version)
            .field("git_rev", &self.git_rev)
            .field("bind_addr", &self.config.bind_addr.to_string())
            .field("db", &self.db)
            .finish_non_exhaustive()
    }
}

impl AppState {
    /// Uptime in whole seconds.
    #[must_use]
    pub fn uptime_secs(&self) -> i64 {
        i64::try_from(self.started_at.elapsed().as_secs()).unwrap_or(i64::MAX)
    }

    /// Server time in Unix milliseconds.
    #[must_use]
    pub fn now_ms(&self) -> i64 {
        now_ms()
    }
}

/// Open databases, seed defaults/declarative libraries and construct services.
pub async fn build_state(config: Config, trace: &StartupTrace) -> anyhow::Result<Arc<AppState>> {
    config
        .ensure_storage_dirs()
        .context("create storage directories")?;
    let db = Db::open(&config)
        .await
        .context("open library/media databases")?;
    trace.mark("db_open");

    crate::settings::ensure_defaults(&db, &config)
        .await
        .map_err(|e| anyhow::anyhow!("seed default settings: {e}"))?;
    let instance_id = ensure_instance_id(&db)
        .await
        .context("ensure server instance_id")?;
    upsert_declarative_libraries(&db, &config).await?;
    trace.mark("settings_libraries");

    let events = Arc::new(EventBus::new(EVENT_CHANNEL_CAPACITY).with_identity(VERSION, GIT_REV));
    let jobs = Arc::new(JobRegistry::new());
    let http = Arc::new(SafeHttpClient::strict(config.user_agent.clone()));
    let ao3_governor = Arc::new(RateGovernor::new(20));
    let config = Arc::new(config);
    let search = Arc::new(SearchService::with_shared_config(
        Arc::clone(&config),
        Arc::clone(&db),
        Arc::clone(&events),
    ));
    let transcode = Arc::new(TranscodeManager::with_shared_config(
        Arc::clone(&config),
        Arc::clone(&db),
        Arc::clone(&events),
        Arc::clone(&jobs),
    ));
    trace.mark("services_built");

    Ok(Arc::new(AppState {
        config,
        db,
        events,
        jobs,
        http,
        ao3_governor,
        search,
        transcode,
        playback_tickets: Arc::new(DirectPlayTickets::new()),
        qr_pairings: Arc::new(QrPairingStore::new()),
        started_at: Instant::now(),
        git_rev: GIT_REV.to_owned(),
        version: VERSION.to_owned(),
        instance_id,
    }))
}

/// Persist and return a stable server UUID v7 in `library.db`'s `meta` table
/// so clients can strictly verify that mirror/secondary URLs point to the exact
/// same Vundabar instance before sharing credentials.
async fn ensure_instance_id(db: &Db) -> anyhow::Result<String> {
    let generated = uuid::Uuid::now_v7().to_string();
    sqlx::query("INSERT OR IGNORE INTO meta (key, value) VALUES ('instance_id', ?1)")
        .bind(&generated)
        .execute(db.library())
        .await?;
    let stored: String = sqlx::query_scalar("SELECT value FROM meta WHERE key = 'instance_id'")
        .fetch_one(db.library())
        .await?;
    if stored.trim().is_empty() {
        sqlx::query("UPDATE meta SET value = ?1 WHERE key = 'instance_id'")
            .bind(&generated)
            .execute(db.library())
            .await?;
        db.bump_write_epoch();
        return Ok(generated);
    }
    if stored == generated {
        db.bump_write_epoch();
    }
    Ok(stored)
}

/// Upsert declarative libraries from config without ever auto-scanning them;
/// remove declarative rows that disappeared from the config. Imperative
/// (admin-created) libraries are untouched.
pub async fn upsert_declarative_libraries(db: &Db, config: &Config) -> anyhow::Result<()> {
    let now = now_ms();
    let mut kept_names: Vec<String> = Vec::new();
    for lib in &config.declarative_libraries {
        let options_json = lib.options.to_string();
        sqlx::query(
            "INSERT INTO libraries (name, space, kind, root_path, options_json, declarative, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)
             ON CONFLICT(name) DO UPDATE SET
                space = excluded.space,
                kind = excluded.kind,
                root_path = excluded.root_path,
                options_json = excluded.options_json,
                declarative = 1",
        )
        .bind(&lib.name)
        .bind(lib.space.as_str())
        .bind(lib.kind.as_str())
        .bind(&lib.root_path)
        .bind(&options_json)
        .bind(now)
        .execute(db.library())
        .await
        .with_context(|| format!("upsert declarative library '{}'", lib.name))?;
        kept_names.push(lib.name.clone());
    }

    let existing: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, name FROM libraries WHERE declarative = 1")
            .fetch_all(db.library())
            .await
            .context("list declarative libraries")?;
    for (id, name) in existing {
        if !kept_names
            .iter()
            .any(|kept| kept.eq_ignore_ascii_case(&name))
        {
            sqlx::query("DELETE FROM libraries WHERE id = ?1 AND declarative = 1")
                .bind(id)
                .execute(db.library())
                .await
                .with_context(|| format!("remove stale declarative library '{name}'"))?;
        }
    }
    db.bump_acl_epoch();
    db.bump_write_epoch();
    Ok(())
}

/// Helper used by tests and admin backup/restore: length of a write epoch
/// window in milliseconds.
#[must_use]
pub fn fsync_window(secs: u64) -> Duration {
    Duration::from_secs(secs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vundabar-state-test-{tag}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[tokio::test]
    async fn declarative_libraries_are_upserted_and_pruned() {
        let root = temp_root("decl");
        let lib_dir = root.join("lib");
        let _ = std::fs::create_dir_all(&lib_dir);
        let yaml = format!(
            r#"
storage:
  data_dir: "{}/data"
  cache_dir: "{}/cache"
  transcode_dir: "{}/transcode"
declarative_libraries:
  - name: "Decl Lib"
    space: read
    kind: manga
    root_path: "{}"
"#,
            root.display(),
            root.display(),
            root.display(),
            lib_dir.display()
        );
        let env = |_: &str| None;
        let cfg = Config::from_yaml_and_env(Some(&yaml), &env);
        assert!(cfg.is_ok(), "config: {:?}", cfg.err());
        let Ok(cfg) = cfg else { return };
        let trace = StartupTrace::new(false);
        let state = build_state(cfg.clone(), &trace).await;
        assert!(state.is_ok(), "state: {:?}", state.err());
        let Ok(state) = state else { return };
        let rows: Vec<(String, String, i64)> =
            sqlx::query_as("SELECT name, space, declarative FROM libraries ORDER BY name")
                .fetch_all(state.db.library())
                .await
                .unwrap_or_default();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "Decl Lib");
        assert_eq!(rows[0].1, "read");
        assert_eq!(rows[0].2, 1);

        // Rebuild without the declarative entry: it must be pruned.
        let yaml2 = format!(
            r#"
storage:
  data_dir: "{}/data"
  cache_dir: "{}/cache"
  transcode_dir: "{}/transcode"
"#,
            root.display(),
            root.display(),
            root.display()
        );
        let cfg2 = Config::from_yaml_and_env(Some(&yaml2), &env);
        if let Ok(cfg2) = cfg2 {
            state.db.shutdown().await;
            let state2 = build_state(cfg2, &trace).await;
            if let Ok(state2) = state2 {
                let count: i64 =
                    sqlx::query_scalar("SELECT count(*) FROM libraries WHERE declarative = 1")
                        .fetch_one(state2.db.library())
                        .await
                        .unwrap_or(-1);
                assert_eq!(count, 0, "stale declarative library must be pruned");
                state2.db.shutdown().await;
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
