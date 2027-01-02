//! `GET /api/v1/admin/overview` — server identity, catalog counts, storage and
//! database health for the Admin dashboard.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use vundabar_types::admin::{AdminOverview, DatabaseStats, StorageStats};

use crate::auth::extractors::AdminUser;
use crate::config::Config;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::paths::dir_size_bytes;
use crate::state::AppState;

/// Path of the SQLite WAL sidecar (`<db>-wal`).
fn wal_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push("-wal");
    PathBuf::from(os)
}

/// File length in bytes (0 when missing).
fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0)
}

/// Blocking filesystem probe: directory sizes + DB/WAL file sizes.
fn collect_fs_stats(
    config: &Config,
    library_path: &Path,
    media_path: &Path,
) -> (StorageStats, DatabaseStats) {
    let storage = StorageStats {
        data_dir: config.data_dir.to_string_lossy().into_owned(),
        cache_dir: config.cache_dir.to_string_lossy().into_owned(),
        transcode_dir: config.transcode_dir.to_string_lossy().into_owned(),
        data_dir_bytes: dir_size_bytes(&config.data_dir),
        cache_dir_bytes: dir_size_bytes(&config.cache_dir),
        transcode_dir_bytes: dir_size_bytes(&config.transcode_dir),
    };
    let database = DatabaseStats {
        library_db_bytes: file_len(library_path),
        media_db_bytes: file_len(media_path),
        library_wal_bytes: file_len(&wal_path(library_path)),
        media_wal_bytes: file_len(&wal_path(media_path)),
        write_epoch: 0,
    };
    (storage, database)
}

/// GET /api/v1/admin/overview
pub async fn overview(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
) -> AppResult<Json<AdminOverview>> {
    let now = now_ms();
    let write_epoch = state.db.fsync().write_epoch();

    // One round-trip for all catalog/account counters (no per-row queries).
    let counts: (i64, i64, i64, i64, i64, i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT
            (SELECT count(*) FROM accounts),
            (SELECT count(*) FROM accounts WHERE role = 'admin'),
            (SELECT count(*) FROM libraries WHERE space = 'watch'),
            (SELECT count(*) FROM libraries WHERE space = 'read'),
            (SELECT count(*) FROM libraries WHERE space = 'listen'),
            (SELECT count(*) FROM watch_items),
            (SELECT count(*) FROM read_works),
            (SELECT count(*) FROM listen_albums),
            (SELECT count(*) FROM listen_tracks),
            (SELECT count(*) FROM sessions WHERE expires_at > ?1),
            (SELECT count(*) FROM api_keys)",
    )
    .bind(now)
    .fetch_one(state.db.library())
    .await?;

    let config = Arc::clone(&state.config);
    let library_path = state.db.library_path().to_path_buf();
    let media_path = state.db.media_path().to_path_buf();
    let (storage, mut database) =
        tokio::task::spawn_blocking(move || collect_fs_stats(&config, &library_path, &media_path))
            .await
            .map_err(|_| AppError::internal("overview stats task failed"))?;
    database.write_epoch = write_epoch;

    Ok(Json(AdminOverview {
        version: state.version.clone(),
        git_rev: state.git_rev.clone(),
        server_time_ms: now,
        uptime_secs: state.uptime_secs(),
        bind_addr: state.config.bind_addr.to_string(),
        accounts: counts.0,
        admins: counts.1,
        watch_libraries: counts.2,
        read_libraries: counts.3,
        listen_libraries: counts.4,
        watch_items: counts.5,
        read_works: counts.6,
        listen_albums: counts.7,
        listen_tracks: counts.8,
        active_sessions: counts.9,
        active_api_keys: counts.10,
        storage,
        scans: state.jobs.scans(),
        jobs: state.jobs.jobs(),
        database,
    }))
}

/// Admin overview routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/api/v1/admin/overview", get(overview))
}
