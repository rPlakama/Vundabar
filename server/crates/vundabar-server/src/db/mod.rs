//! Unified SQLite WAL layer: `library.db` (authoritative user/catalog state)
//! and `media.db` (rebuildable caches), migration runner, write-epoch tracking
//! and graceful shutdown checkpointing.
//!
//! Migrations are embedded at compile time and applied in order inside a
//! transaction each, tracked in `_migrations`. No `sqlx::migrate!` macro is
//! used so the migration directory stays a plain SQL source of truth that the
//! Nix allowlist ships.

pub mod fsync_batcher;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, SqlitePool};

use crate::config::Config;
use fsync_batcher::FsyncBatcher;

/// Embedded `library.db` migrations (in order).
pub const LIBRARY_MIGRATIONS: &[(&str, &str)] = &[
    (
        "0001_init",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_library/0001_init.sql"
        )),
    ),
    (
        "0002_watch_domain",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_library/0002_watch_domain.sql"
        )),
    ),
    (
        "0003_read_domain",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_library/0003_read_domain.sql"
        )),
    ),
    (
        "0004_ao3_session_scheme",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_library/0004_ao3_session_scheme.sql"
        )),
    ),
    (
        "0005_provider_secrets",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_library/0005_provider_secrets.sql"
        )),
    ),
    (
        "0006_auto_library_scan",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_library/0006_auto_library_scan.sql"
        )),
    ),
    (
        "0007_watch_media_tech_meta",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_library/0007_watch_media_tech_meta.sql"
        )),
    ),
    (
        "0008_external_api_keys",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_library/0008_external_api_keys.sql"
        )),
    ),
    (
        "0009_direct_play_indexes",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_library/0009_direct_play_indexes.sql"
        )),
    ),
    (
        "0010_translation_language_routes",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_library/0010_translation_language_routes.sql"
        )),
    ),
    (
        "0011_listen_domain",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_library/0011_listen_domain.sql"
        )),
    ),
    (
        "0012_listen_album_likes",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_library/0012_listen_album_likes.sql"
        )),
    ),
];

/// Embedded `media.db` migrations (in order).
pub const MEDIA_MIGRATIONS: &[(&str, &str)] = &[
    (
        "0001_init",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_media/0001_init.sql"
        )),
    ),
    (
        "0002_ao3_tag_cache",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_media/0002_ao3_tag_cache.sql"
        )),
    ),
    (
        "0003_listen_cache",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations_media/0003_listen_cache.sql"
        )),
    ),
];

/// Database layer errors.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("io error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("sqlite error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration {migration} failed: {source}")]
    Migration {
        migration: String,
        #[source]
        source: sqlx::Error,
    },
    #[error("migration {migration} left foreign key violations")]
    ForeignKeyCheck { migration: String },
    #[error("database {db} is not in WAL mode (got {mode})")]
    NotWal { db: &'static str, mode: String },
    #[error("invalid database path: {0}")]
    InvalidPath(String),
}

/// Both SQLite pools plus fsync/epoch bookkeeping.
pub struct Db {
    library: SqlitePool,
    library_ro: SqlitePool,
    media: SqlitePool,
    library_path: PathBuf,
    media_path: PathBuf,
    fsync: Arc<FsyncBatcher>,
    acl_epoch: AtomicU64,
    checkpoint_task: parking_lot::Mutex<Option<fsync_batcher::FsyncTaskHandle>>,
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db")
            .field("library_path", &self.library_path)
            .field("media_path", &self.media_path)
            .field("write_epoch", &self.fsync.write_epoch())
            .field("acl_epoch", &self.acl_epoch())
            .finish_non_exhaustive()
    }
}

impl Db {
    /// Open both databases under `config.data_dir`, apply migrations, verify
    /// WAL mode and spawn the 20s fsync batcher.
    pub async fn open(config: &Config) -> Result<Arc<Self>, DbError> {
        config.ensure_storage_dirs().map_err(|source| DbError::Io {
            path: config.data_dir.clone(),
            source,
        })?;
        let library_path = config.data_dir.join("library.db");
        let media_path = config.data_dir.join("media.db");
        Self::open_paths(&library_path, &media_path, config.fsync_interval_secs).await
    }

    /// Open explicit database paths (used by tests and tooling).
    pub async fn open_paths(
        library_path: &Path,
        media_path: &Path,
        fsync_interval_secs: u64,
    ) -> Result<Arc<Self>, DbError> {
        if let Some(parent) = library_path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| DbError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        if let Some(parent) = media_path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| DbError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let disable_autocheckpoint = fsync_interval_secs > 0;
        let library = connect(library_path, disable_autocheckpoint).await?;
        let media = connect(media_path, disable_autocheckpoint).await?;
        run_migrations(&library, "library.db", LIBRARY_MIGRATIONS).await?;
        run_migrations(&media, "media.db", MEDIA_MIGRATIONS).await?;
        ensure_wal(&library, "library.db").await?;
        ensure_wal(&media, "media.db").await?;
        let library_ro = connect_ro(library_path).await?;
        let fsync = Arc::new(FsyncBatcher::new(fsync_interval_secs));
        let db = Arc::new(Self {
            library,
            library_ro,
            media,
            library_path: library_path.to_path_buf(),
            media_path: media_path.to_path_buf(),
            fsync,
            acl_epoch: AtomicU64::new(1),
            checkpoint_task: parking_lot::Mutex::new(None),
        });
        let handle = db.fsync.spawn(Arc::clone(&db));
        *db.checkpoint_task.lock() = Some(handle);
        Ok(db)
    }

    /// Authoritative user/catalog database pool.
    #[must_use]
    pub fn library(&self) -> &SqlitePool {
        &self.library
    }

    /// Read-only pool for `library.db` hot-path lookups.
    #[must_use]
    pub fn library_ro(&self) -> &SqlitePool {
        &self.library_ro
    }

    /// Current ACL/credential invalidation epoch (starts at 1).
    #[must_use]
    pub fn acl_epoch(&self) -> u64 {
        self.acl_epoch.load(Ordering::Acquire)
    }

    /// Advance the ACL/credential invalidation epoch so cached direct-play
    /// tickets are rejected immediately.
    pub fn bump_acl_epoch(&self) -> u64 {
        self.acl_epoch
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1)
    }

    /// Rebuildable cache database pool.
    #[must_use]
    pub fn media(&self) -> &SqlitePool {
        &self.media
    }

    #[must_use]
    pub fn library_path(&self) -> &Path {
        &self.library_path
    }

    #[must_use]
    pub fn media_path(&self) -> &Path {
        &self.media_path
    }

    /// Fsync batcher handle.
    #[must_use]
    pub fn fsync(&self) -> &Arc<FsyncBatcher> {
        &self.fsync
    }

    /// Record a catalog/user write; the next batcher tick checkpoints the WAL.
    /// Returns the new write epoch.
    pub fn bump_write_epoch(&self) -> u64 {
        self.fsync.bump()
    }

    /// Increment an integer counter in `meta` and return the new value
    /// (`library_rev`, `search_rev`). Bumps the write epoch as well.
    pub async fn bump_meta_counter(&self, key: &str) -> Result<i64, sqlx::Error> {
        self.bump_write_epoch();
        let row = sqlx::query(
            "INSERT INTO meta (key, value) VALUES (?1, '1')
             ON CONFLICT(key) DO UPDATE SET value = CAST(value AS INTEGER) + 1
             RETURNING CAST(value AS INTEGER) AS value",
        )
        .bind(key)
        .fetch_one(&self.library)
        .await?;
        row.try_get::<i64, _>("value")
    }

    /// Read an integer counter from `meta` (0 when absent).
    pub async fn meta_counter(&self, key: &str) -> Result<i64, sqlx::Error> {
        let row = sqlx::query("SELECT value FROM meta WHERE key = ?1")
            .bind(key)
            .fetch_optional(&self.library)
            .await?;
        match row {
            Some(row) => {
                let raw: String = row.try_get("value")?;
                Ok(raw.parse::<i64>().unwrap_or(0))
            }
            None => Ok(0),
        }
    }

    /// Combined byte size of `library.db-wal` and `media.db-wal` (0 if absent).
    #[must_use]
    pub fn wal_size_bytes(&self) -> u64 {
        let wal_len = |base: &Path| -> u64 {
            let mut s = base.as_os_str().to_os_string();
            s.push("-wal");
            std::fs::metadata(PathBuf::from(s))
                .map(|m| m.len())
                .unwrap_or(0)
        };
        wal_len(&self.library_path).saturating_add(wal_len(&self.media_path))
    }

    /// Trigger a `PASSIVE` checkpoint early if the combined WAL exceeds
    /// `threshold_bytes` (keeps WAL bounded during bulk scans when
    /// `wal_autocheckpoint = 0`).
    pub async fn maybe_checkpoint_large_wal(&self, threshold_bytes: u64) {
        self.fsync
            .checkpoint_if_wal_exceeds(self, threshold_bytes)
            .await;
    }

    /// Run `PRAGMA wal_checkpoint(PASSIVE)` on both databases.
    pub async fn checkpoint_passive(&self) -> Result<(), sqlx::Error> {
        sqlx::query("PRAGMA wal_checkpoint(PASSIVE)")
            .execute(&self.library)
            .await?;
        sqlx::query("PRAGMA wal_checkpoint(PASSIVE)")
            .execute(&self.media)
            .await?;
        Ok(())
    }

    /// Run `PRAGMA wal_checkpoint(TRUNCATE)` on both databases (clean shutdown).
    pub async fn checkpoint_truncate(&self) -> Result<(), sqlx::Error> {
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&self.library)
            .await?;
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&self.media)
            .await?;
        Ok(())
    }

    /// Graceful shutdown: stop the fsync task, TRUNCATE-checkpoint both WALs
    /// and close the pools. Safe to call once per process; tests call it on
    /// temp instances to assert the WAL is empty afterwards.
    pub async fn shutdown(&self) {
        let handle = self.checkpoint_task.lock().take();
        if let Some(handle) = handle {
            handle.shutdown().await;
        }
        self.library_ro.close().await;
        let _ = self.checkpoint_truncate().await;
        self.library.close().await;
        self.media.close().await;
    }
}

async fn connect_ro(path: &Path) -> Result<SqlitePool, DbError> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .busy_timeout(Duration::from_secs(10))
        .pragma("query_only", "ON")
        .pragma("cache_size", "-4000")
        .pragma("mmap_size", "67108864")
        .pragma("temp_store", "FILE");
    SqlitePoolOptions::new()
        .max_connections(6)
        .idle_timeout(Duration::from_secs(60))
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options)
        .await
        .map_err(DbError::Sqlx)
}

async fn connect(path: &Path, disable_autocheckpoint: bool) -> Result<SqlitePool, DbError> {
    let mut options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(10))
        .pragma("cache_size", "-4000")
        .pragma("journal_size_limit", "67108864")
        .pragma("temp_store", "FILE");
    if disable_autocheckpoint {
        options = options.pragma("wal_autocheckpoint", "0");
    }
    SqlitePoolOptions::new()
        .max_connections(8)
        .idle_timeout(Duration::from_secs(60))
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options)
        .await
        .map_err(DbError::Sqlx)
}

async fn ensure_wal(pool: &SqlitePool, db: &'static str) -> Result<(), DbError> {
    let row = sqlx::query("PRAGMA journal_mode")
        .fetch_one(pool)
        .await
        .map_err(DbError::Sqlx)?;
    let mode: String = row.try_get(0).map_err(DbError::Sqlx)?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(DbError::NotWal {
            db,
            mode: mode.to_ascii_lowercase(),
        });
    }
    Ok(())
}

/// Apply embedded migrations in order, each in its own transaction.
pub async fn run_migrations(
    pool: &SqlitePool,
    db: &'static str,
    migrations: &[(&str, &str)],
) -> Result<(), DbError> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS _migrations (
            version TEXT PRIMARY KEY NOT NULL,
            applied_at INTEGER NOT NULL
        )",
    )
    .execute(pool)
    .await
    .map_err(DbError::Sqlx)?;

    let applied: std::collections::HashSet<String> = sqlx::query("SELECT version FROM _migrations")
        .fetch_all(pool)
        .await
        .map_err(DbError::Sqlx)?
        .into_iter()
        .filter_map(|row| row.try_get::<String, _>("version").ok())
        .collect();

    for (version, sql) in migrations {
        if applied.contains(*version) {
            continue;
        }
        let needs_fk_off = sql.lines().any(|line| {
            let trimmed = line.trim();
            !trimmed.starts_with("--") && trimmed.eq_ignore_ascii_case("PRAGMA foreign_keys = OFF;")
        });
        if needs_fk_off {
            // SQLite treats `PRAGMA foreign_keys = OFF` as a no-op inside a
            // transaction, so toggle it on the acquired connection before BEGIN,
            // verify integrity with `PRAGMA foreign_key_check` before COMMIT,
            // and unconditionally restore defaults afterwards.
            let mut conn = pool.acquire().await.map_err(DbError::Sqlx)?;
            sqlx::query("PRAGMA foreign_keys = OFF")
                .execute(&mut *conn)
                .await
                .map_err(DbError::Sqlx)?;
            let res: Result<(), DbError> = async {
                sqlx::query("BEGIN IMMEDIATE")
                    .execute(&mut *conn)
                    .await
                    .map_err(DbError::Sqlx)?;
                let inner: Result<(), DbError> = async {
                    sqlx::raw_sql(sqlx::AssertSqlSafe((*sql).to_owned()))
                        .execute(&mut *conn)
                        .await
                        .map_err(|source| DbError::Migration {
                            migration: format!("{db}:{version}"),
                            source,
                        })?;
                    let fk_violation = sqlx::query("PRAGMA foreign_key_check")
                        .fetch_optional(&mut *conn)
                        .await
                        .map_err(DbError::Sqlx)?;
                    if fk_violation.is_some() {
                        return Err(DbError::ForeignKeyCheck {
                            migration: format!("{db}:{version}"),
                        });
                    }
                    let now = now_ms();
                    sqlx::query("INSERT INTO _migrations (version, applied_at) VALUES (?1, ?2)")
                        .bind(*version)
                        .bind(now)
                        .execute(&mut *conn)
                        .await
                        .map_err(DbError::Sqlx)?;
                    Ok(())
                }
                .await;
                if let Err(err) = inner {
                    let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                    return Err(err);
                }
                sqlx::query("COMMIT")
                    .execute(&mut *conn)
                    .await
                    .map_err(DbError::Sqlx)?;
                Ok(())
            }
            .await;
            let _ = sqlx::query("PRAGMA legacy_alter_table = OFF")
                .execute(&mut *conn)
                .await;
            let _ = sqlx::query("PRAGMA foreign_keys = ON")
                .execute(&mut *conn)
                .await;
            res?;
            continue;
        }
        let mut tx = pool.begin().await.map_err(DbError::Sqlx)?;
        sqlx::raw_sql(sqlx::AssertSqlSafe((*sql).to_owned()))
            .execute(&mut *tx)
            .await
            .map_err(|source| DbError::Migration {
                migration: format!("{db}:{version}"),
                source,
            })?;
        let now = now_ms();
        sqlx::query("INSERT INTO _migrations (version, applied_at) VALUES (?1, ?2)")
            .bind(*version)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(DbError::Sqlx)?;
        tx.commit().await.map_err(DbError::Sqlx)?;
    }
    Ok(())
}

/// Unix seconds helper shared by the server modules.
#[must_use]
pub fn now_secs() -> i64 {
    now_ms().div_euclid(1000)
}

/// File modification time in Unix milliseconds when available.
#[must_use]
pub fn file_mtime_ms(meta: &std::fs::Metadata) -> Option<i64> {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|dur| i64::try_from(dur.as_millis()).unwrap_or(i64::MAX))
}

/// Build `?N, ?N+1, ...` SQLite placeholders for a dynamic `IN (...)` list.
#[must_use]
pub fn placeholders(start: usize, count: usize) -> String {
    (start..start + count)
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Build `?, ?, ...` unnumbered SQLite placeholders.
#[must_use]
pub fn qmarks(count: usize) -> String {
    std::iter::repeat_n("?", count)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Unix milliseconds helper shared by the server modules.
#[must_use]
pub fn now_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0),
    )
    .unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vundabar-db-test-{tag}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[tokio::test]
    async fn migrations_apply_wal_foreign_keys_and_clean_shutdown() {
        let root = temp_root("open");
        let lib = root.join("library.db");
        let media = root.join("media.db");
        let db = Db::open_paths(&lib, &media, 0).await;
        assert!(db.is_ok(), "open failed: {:?}", db.err());
        let db = match db {
            Ok(db) => db,
            Err(_) => return,
        };

        // WAL mode on both DBs.
        for (pool, name) in [(db.library(), "library"), (db.media(), "media")] {
            let row = sqlx::query("PRAGMA journal_mode").fetch_one(pool).await;
            assert!(row.is_ok(), "pragma journal_mode on {name}");
            if let Ok(row) = row {
                let mode: Result<String, _> = row.try_get(0);
                assert_eq!(
                    mode.ok().as_deref().map(str::to_ascii_lowercase).as_deref(),
                    Some("wal")
                );
            }
        }

        // Foreign keys enforced.
        let bad = sqlx::query(
            "INSERT INTO account_library_access (account_id, library_id) VALUES (9999, 9999)",
        )
        .execute(db.library())
        .await;
        assert!(bad.is_err(), "FK violation must be rejected");

        // Tables from all library migrations exist.
        for table in [
            "accounts",
            "sessions",
            "libraries",
            "watch_items",
            "watch_media_files",
            "read_works",
            "read_progress",
            "translation_jobs",
            "metadata_review_queue",
            "listen_artists",
            "listen_albums",
            "listen_tracks",
            "listen_audio_files",
            "listen_progress",
            "listen_play_history",
        ] {
            let exists: Result<i64, _> = sqlx::query_scalar(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
            )
            .bind(table)
            .fetch_one(db.library())
            .await;
            assert_eq!(exists.ok(), Some(1), "missing table {table}");
        }
        // FTS virtual tables + triggers exist.
        let fts: Result<i64, _> = sqlx::query_scalar(
            "SELECT count(*) FROM sqlite_master WHERE name IN ('watch_items_fts','read_works_fts','listen_tracks_fts')",
        )
        .fetch_one(db.library())
        .await;
        assert_eq!(fts.ok(), Some(3));

        // Write epoch bump + meta counter.
        assert_eq!(db.bump_write_epoch(), 1);
        let rev = db.bump_meta_counter("library_rev").await;
        assert_eq!(rev.ok(), Some(1));

        // Clean shutdown truncates the WAL: only the main DB files remain.
        db.shutdown().await;
        let wal_lib = lib.with_extension("db-wal");
        let wal_media = media.with_extension("db-wal");
        let lib_wal = PathBuf::from(format!("{}-wal", lib.display()));
        let media_wal = PathBuf::from(format!("{}-wal", media.display()));
        assert!(
            !wal_lib.exists() || std::fs::metadata(&wal_lib).map(|m| m.len()).unwrap_or(0) <= 64
        );
        assert!(
            !wal_media.exists()
                || std::fs::metadata(&wal_media).map(|m| m.len()).unwrap_or(0) <= 64
        );
        assert!(
            !lib_wal.exists() || std::fs::metadata(&lib_wal).map(|m| m.len()).unwrap_or(0) <= 64
        );
        assert!(
            !media_wal.exists()
                || std::fs::metadata(&media_wal).map(|m| m.len()).unwrap_or(0) <= 64
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn migrations_are_idempotent_on_reopen() {
        let root = temp_root("reopen");
        let lib = root.join("library.db");
        let media = root.join("media.db");
        {
            let db = Db::open_paths(&lib, &media, 0).await;
            assert!(db.is_ok());
            if let Ok(db) = db {
                db.shutdown().await;
            }
        }
        let db = Db::open_paths(&lib, &media, 0).await;
        assert!(db.is_ok(), "reopen failed: {:?}", db.err());
        if let Ok(db) = db {
            db.shutdown().await;
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn fsync_tick_runs_when_epoch_advanced() {
        let root = temp_root("fsync");
        let lib = root.join("library.db");
        let media = root.join("media.db");
        let db = match Db::open_paths(&lib, &media, 0).await {
            Ok(db) => db,
            Err(_) => return,
        };
        assert_eq!(db.fsync().tick(&db).await, 0);
        db.bump_write_epoch();
        let n = db.fsync().tick(&db).await;
        assert!(n >= 1, "expected at least one checkpoint, got {n}");
        db.shutdown().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
