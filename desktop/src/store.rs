//! Local-first SQLite WAL state store for Vundabar Desktop.
//!
//! Persists the configured server profile, cached Watch/Read home snapshots
//! for instant startup and offline resilience, and the two-tier local artifact
//! ledger (`permanent` explicit saves vs. purgeable `cache`).

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, SqlitePool};
use thiserror::Error;
use vundabar_types::{ReadHomeDto, WatchHomeDto};

use crate::protocol::DesktopSpace;
use crate::secret::SecretString;

/// Default server origin used when no profile or `VUNDABAR_SERVER_URL` is configured.
pub const DEFAULT_SERVER_URL: &str = "http://127.0.0.1:8097";

const SNAPSHOT_WATCH_HOME: &str = "watch_home";
const SNAPSHOT_READ_HOME: &str = "read_home";

/// Authentication mode persisted for the active server profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    None,
    ApiKey,
    Session,
}

impl AuthMode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::ApiKey => "api_key",
            Self::Session => "session",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "api_key" => Self::ApiKey,
            "session" => Self::Session,
            _ => Self::None,
        }
    }
}

/// Two-tier offline artifact classification (Musika behavioral spec).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactTier {
    Permanent,
    Cache,
}

impl ArtifactTier {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Permanent => "permanent",
            Self::Cache => "cache",
        }
    }
}

/// Persisted server connection settings (credentials wrapped in [`SecretString`]).
#[derive(Debug, Clone)]
pub struct ServerProfile {
    pub server_url: String,
    pub auth_mode: AuthMode,
    pub credential: SecretString,
    pub username: String,
    pub active_space: DesktopSpace,
}

impl Default for ServerProfile {
    fn default() -> Self {
        Self {
            server_url: DEFAULT_SERVER_URL.to_owned(),
            auth_mode: AuthMode::None,
            credential: SecretString::default(),
            username: String::new(),
            active_space: DesktopSpace::Watch,
        }
    }
}

/// Summary counts from the local offline artifact ledger.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OfflineLedgerSummary {
    pub permanent_count: i64,
    pub cache_bytes: i64,
}

/// Errors returned by [`DesktopStore`].
#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Handle to the local desktop SQLite WAL pool.
#[derive(Clone)]
pub struct DesktopStore {
    pool: SqlitePool,
}

impl DesktopStore {
    /// Open (or create) the SQLite WAL database at `path` and run migrations.
    pub async fn open(path: &Path) -> Result<Self, StoreError> {
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .max_connections(3)
            .min_connections(1)
            .idle_timeout(Duration::from_secs(60))
            .connect_with(opts)
            .await?;
        sqlx::migrate!("./migrations").run(&pool).await?;
        Ok(Self { pool })
    }

    /// Load the saved server profile, falling back to [`ServerProfile::default`].
    pub async fn load_profile(&self) -> Result<ServerProfile, StoreError> {
        let row = sqlx::query(
            "SELECT server_url, auth_mode, credential, username, active_space
             FROM server_profile WHERE id = 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(ServerProfile::default());
        };
        let server_url: String = row.try_get("server_url")?;
        let auth_mode: String = row.try_get("auth_mode")?;
        let credential: String = row.try_get("credential")?;
        let username: String = row.try_get("username")?;
        let active_space: String = row.try_get("active_space")?;
        Ok(ServerProfile {
            server_url,
            auth_mode: AuthMode::parse(&auth_mode),
            credential: SecretString::new(credential),
            username,
            active_space: DesktopSpace::parse(&active_space).unwrap_or(DesktopSpace::Watch),
        })
    }

    /// Upsert the active server profile.
    pub async fn save_profile(&self, profile: &ServerProfile) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO server_profile (id, server_url, auth_mode, credential, username, active_space, updated_at)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
               server_url = excluded.server_url,
               auth_mode = excluded.auth_mode,
               credential = excluded.credential,
               username = excluded.username,
               active_space = excluded.active_space,
               updated_at = excluded.updated_at",
        )
        .bind(&profile.server_url)
        .bind(profile.auth_mode.as_str())
        .bind(profile.credential.expose())
        .bind(&profile.username)
        .bind(profile.active_space.as_str())
        .bind(now_ms())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Save the last Watch home snapshot for offline/instant startup.
    pub async fn save_watch_home(&self, home: &WatchHomeDto) -> Result<(), StoreError> {
        self.save_snapshot(SNAPSHOT_WATCH_HOME, home).await
    }

    /// Load the cached Watch home snapshot, if any.
    pub async fn load_watch_home(&self) -> Result<Option<WatchHomeDto>, StoreError> {
        self.load_snapshot(SNAPSHOT_WATCH_HOME).await
    }

    /// Save the last Read home snapshot for offline/instant startup.
    pub async fn save_read_home(&self, home: &ReadHomeDto) -> Result<(), StoreError> {
        self.save_snapshot(SNAPSHOT_READ_HOME, home).await
    }

    /// Load the cached Read home snapshot, if any.
    pub async fn load_read_home(&self) -> Result<Option<ReadHomeDto>, StoreError> {
        self.load_snapshot(SNAPSHOT_READ_HOME).await
    }

    /// Record or update an entry in the two-tier local offline artifact ledger.
    pub async fn upsert_artifact(
        &self,
        key: &str,
        space: DesktopSpace,
        tier: ArtifactTier,
        local_path: &str,
        byte_size: i64,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO offline_artifacts (artifact_key, space, tier, local_path, byte_size, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(artifact_key) DO UPDATE SET
               space = excluded.space,
               tier = excluded.tier,
               local_path = excluded.local_path,
               byte_size = excluded.byte_size,
               updated_at = excluded.updated_at",
        )
        .bind(key)
        .bind(space.as_str())
        .bind(tier.as_str())
        .bind(local_path)
        .bind(byte_size.max(0))
        .bind(now_ms())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Read aggregate permanent-item count and purgeable cache size.
    pub async fn ledger_summary(&self) -> Result<OfflineLedgerSummary, StoreError> {
        let row = sqlx::query(
            "SELECT
               COALESCE(SUM(CASE WHEN tier = 'permanent' THEN 1 ELSE 0 END), 0) AS permanent_count,
               COALESCE(SUM(CASE WHEN tier = 'cache' THEN byte_size ELSE 0 END), 0) AS cache_bytes
             FROM offline_artifacts",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(OfflineLedgerSummary {
            permanent_count: row.try_get("permanent_count")?,
            cache_bytes: row.try_get("cache_bytes")?,
        })
    }

    /// Run a WAL `TRUNCATE` checkpoint before clean daemon exit.
    pub async fn checkpoint_truncate(&self) {
        let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&self.pool)
            .await;
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    async fn save_snapshot<T: serde::Serialize>(
        &self,
        key: &str,
        value: &T,
    ) -> Result<(), StoreError> {
        let json = serde_json::to_string(value)?;
        sqlx::query(
            "INSERT INTO snapshot_cache (cache_key, payload_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(cache_key) DO UPDATE SET
               payload_json = excluded.payload_json,
               updated_at = excluded.updated_at",
        )
        .bind(key)
        .bind(json)
        .bind(now_ms())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn load_snapshot<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, StoreError> {
        let row = sqlx::query("SELECT payload_json FROM snapshot_cache WHERE cache_key = ?1")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let json: String = row.try_get("payload_json")?;
        Ok(Some(serde_json::from_str(&json)?))
    }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs};

    #[tokio::test]
    async fn profile_snapshots_and_two_tier_ledger_roundtrip() {
        let dir = env::temp_dir().join(format!(
            "vundabar-desktop-store-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        assert!(fs::create_dir_all(&dir).is_ok());
        let db = dir.join("state.db");
        let store = DesktopStore::open(&db).await;
        assert!(store.is_ok());
        let Ok(store) = store else {
            return;
        };

        let profile = ServerProfile {
            server_url: "http://127.0.0.1:8097".to_owned(),
            auth_mode: AuthMode::ApiKey,
            credential: SecretString::new("vnd_test_key"),
            username: "reader".to_owned(),
            active_space: DesktopSpace::Read,
        };
        assert!(store.save_profile(&profile).await.is_ok());
        let loaded = store.load_profile().await;
        assert!(loaded.is_ok());
        if let Ok(loaded) = loaded {
            assert_eq!(loaded.server_url, "http://127.0.0.1:8097");
            assert_eq!(loaded.auth_mode, AuthMode::ApiKey);
            assert_eq!(loaded.credential.expose(), "vnd_test_key");
            assert_eq!(loaded.active_space, DesktopSpace::Read);
        }

        assert!(
            store
                .upsert_artifact(
                    "read:work:42",
                    DesktopSpace::Read,
                    ArtifactTier::Permanent,
                    "/tmp/work42.cbz",
                    2048,
                )
                .await
                .is_ok()
        );
        assert!(
            store
                .upsert_artifact(
                    "watch:thumb:9",
                    DesktopSpace::Watch,
                    ArtifactTier::Cache,
                    "/tmp/thumb9.webp",
                    4096,
                )
                .await
                .is_ok()
        );
        let summary = store.ledger_summary().await;
        assert!(summary.is_ok());
        if let Ok(summary) = summary {
            assert_eq!(summary.permanent_count, 1);
            assert_eq!(summary.cache_bytes, 4096);
        }
        store.checkpoint_truncate().await;
        let _ = fs::remove_dir_all(&dir);
    }
}
