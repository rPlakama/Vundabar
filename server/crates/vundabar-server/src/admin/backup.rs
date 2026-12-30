//! Online backup export/list/download/restore for `library.db` + settings.
//!
//! * `POST /api/v1/admin/backup/export` → `BackupExportResponse` — consistent
//!   online snapshot via SQLite `VACUUM INTO '<data_dir>/backups/library-<UTC>.db'`,
//!   SHA-256 + size, retention pruning per `settings.backup_retention`.
//! * `GET  /api/v1/admin/backup` → `Vec<BackupInfoDto>` (newest first).
//! * `GET  /api/v1/admin/backup/download/{file_name}` → raw SQLite bytes.
//! * `POST /api/v1/admin/backup/restore` → validated dry-run / transactional
//!   import (see [`super::backup_restore`]).
//!
//! File names are strictly `[A-Za-z0-9._-]+` ending in `.db`, must resolve
//! inside the backups directory (no traversal, symlinks or absolute paths) and
//! are never interpolated into SQL (the export path is server-generated under
//! `data_dir` and single-quote escaped for `VACUUM INTO`).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as PathParam, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;
use sha2::{Digest, Sha256};
use vundabar_types::admin::{
    BackupExportResponse, BackupInfoDto, BackupRestoreRequest, BackupRestoreResponse,
};

use crate::activity::log_admin;
use crate::auth::extractors::AdminUser;
use crate::config::Config;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiJson;
use crate::state::AppState;

/// Retention in days when settings cannot be read.
const FALLBACK_RETENTION_DAYS: i64 = 7;
const DAY_MS: i64 = 86_400_000;
const BACKUP_DIR_NAME: &str = "backups";
const BACKUP_PREFIX: &str = "library-";
const BACKUP_SUFFIX: &str = ".db";

/// Default backups directory (`<data_dir>/backups`).
#[must_use]
pub(crate) fn backups_dir(config: &Config) -> PathBuf {
    config.data_dir.join(BACKUP_DIR_NAME)
}

/// Strict backup file-name policy: non-empty, <= 128 chars, a `.db` file,
/// no leading dot and only ASCII alphanumerics plus `.`, `_`, `-`.
#[must_use]
pub(crate) fn valid_backup_file_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 || name.starts_with('.') {
        return false;
    }
    if !name.ends_with(BACKUP_SUFFIX) {
        return false;
    }
    name.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Create the backups directory with mode `0700`.
fn ensure_backups_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// UTC timestamp `YYYYMMDD-HHMMSS` used in backup file names.
fn backup_timestamp() -> String {
    let now = time::OffsetDateTime::now_utc();
    let format = time::macros::format_description!("[year][month][day]-[hour][minute][second]");
    now.format(format)
        .unwrap_or_else(|_| "00000000-000000".to_owned())
}

/// Pick a fresh `library-<UTC>.db` path under `dir` (adding `-N` on collision).
fn choose_backup_path(dir: &Path) -> std::io::Result<(PathBuf, String)> {
    ensure_backups_dir(dir)?;
    let stamp = backup_timestamp();
    let mut candidate = dir.join(format!("{BACKUP_PREFIX}{stamp}{BACKUP_SUFFIX}"));
    let mut index: u32 = 1;
    while candidate.exists() {
        candidate = dir.join(format!("{BACKUP_PREFIX}{stamp}-{index}{BACKUP_SUFFIX}"));
        index = index.saturating_add(1);
    }
    let file_name = candidate
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned();
    Ok((candidate, file_name))
}

fn mtime_ms(meta: &std::fs::Metadata) -> Option<i64> {
    crate::db::file_mtime_ms(meta)
}

/// SHA-256 hex digest of a file (streamed in 64 KiB chunks).
fn sha256_file_hex(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    Ok(out)
}

/// Build a [`BackupInfoDto`] from a file on disk (size, mtime, SHA-256).
fn build_backup_info(path: &Path, file_name: &str) -> std::io::Result<BackupInfoDto> {
    let meta = std::fs::metadata(path)?;
    let sha256 = sha256_file_hex(path)?;
    Ok(BackupInfoDto {
        file_name: file_name.to_owned(),
        path: path.to_string_lossy().into_owned(),
        bytes: meta.len(),
        created_at: mtime_ms(&meta).unwrap_or_else(now_ms),
        sha256,
    })
}

/// List backup files in `dir`, newest first. Missing directory → empty list;
/// individual unreadable files are skipped.
fn list_backups(dir: &Path) -> AppResult<Vec<BackupInfoDto>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let entries = std::fs::read_dir(dir).map_err(AppError::from)?;
    let mut out: Vec<BackupInfoDto> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !valid_backup_file_name(name) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if let Ok(info) = build_backup_info(&entry.path(), name) {
            out.push(info);
        }
    }
    out.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    Ok(out)
}

/// Remove `library-*.db` backups older than `retention_days`; `keep` is never
/// removed. Returns the number of files deleted. Errors are tolerated per file.
pub(crate) fn prune_old_backups(dir: &Path, retention_days: i64, keep: Option<&str>) -> u64 {
    let cutoff = now_ms().saturating_sub(retention_days.max(1).saturating_mul(DAY_MS));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0u64;
    for entry in entries.flatten() {
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if Some(name) == keep || !name.starts_with(BACKUP_PREFIX) || !valid_backup_file_name(name) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let created = mtime_ms(&meta).unwrap_or_else(now_ms);
        if created < cutoff && std::fs::remove_file(&path).is_ok() {
            removed = removed.saturating_add(1);
        }
    }
    removed
}

/// Validate a backup file name and resolve it inside `<data_dir>/backups`.
/// Invalid names → 400; missing/escaping paths → 404.
pub(crate) fn resolve_backup_path(config: &Config, file_name: &str) -> AppResult<PathBuf> {
    if !valid_backup_file_name(file_name) {
        return Err(
            AppError::bad_request("invalid backup file name").with_details(json!({
                "reason": "invalid_file_name",
                "field": "file_name",
            })),
        );
    }
    let dir = backups_dir(config);
    match crate::paths::safe_join_within(&dir, file_name) {
        Some(path) if path.is_file() => Ok(path),
        _ => Err(AppError::not_found("backup not found")),
    }
}

/// POST /api/v1/admin/backup/export
pub async fn export_backup(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
) -> AppResult<Json<BackupExportResponse>> {
    auth.require_csrf(&headers)?;
    let dir = backups_dir(&state.config);
    let choose_dir = dir.clone();
    let (path, file_name) = tokio::task::spawn_blocking(move || choose_backup_path(&choose_dir))
        .await
        .map_err(|_| AppError::internal("backup task failed"))?
        .map_err(AppError::from)?;

    // `VACUUM INTO` cannot take a bind parameter in every SQLite build; the
    // path is server-generated under data_dir and single-quote escaped.
    let escaped = path.to_string_lossy().replace('\'', "''");
    let sql = format!("VACUUM INTO '{escaped}'");
    if let Err(err) = sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(state.db.library())
        .await
    {
        tracing::error!(error = %err, "backup export VACUUM INTO failed");
        let _ = tokio::fs::remove_file(&path).await;
        return Err(AppError::internal("backup export failed"));
    }

    let info_path = path.clone();
    let info_name = file_name.clone();
    let backup = tokio::task::spawn_blocking(move || build_backup_info(&info_path, &info_name))
        .await
        .map_err(|_| AppError::internal("backup task failed"))?
        .map_err(|err| {
            tracing::error!(error = %err, "backup checksum failed");
            AppError::internal("backup export failed")
        })?;

    // Retention: prune backups older than `settings.backup_retention` days.
    let retention_days = crate::settings::load_settings(&state.db, &state.config)
        .await
        .map(|settings| settings.backup_retention.clamp(1, 3650))
        .unwrap_or(FALLBACK_RETENTION_DAYS);
    let prune_dir = dir;
    let keep = file_name.clone();
    if let Ok(pruned) = tokio::task::spawn_blocking(move || {
        prune_old_backups(&prune_dir, retention_days, Some(&keep))
    })
    .await
        && pruned > 0
    {
        tracing::info!(pruned, "pruned old backups after export");
    }

    log_admin(
        &state.db,
        "admin.backup_exported",
        &format!(
            "backup '{file_name}' exported ({} bytes, sha256 {})",
            backup.bytes,
            &backup.sha256[..16.min(backup.sha256.len())]
        ),
        &auth.account,
        None,
    )
    .await?;

    let download_url = format!("/api/v1/admin/backup/download/{file_name}");
    Ok(Json(BackupExportResponse {
        backup,
        download_url,
    }))
}

/// GET /api/v1/admin/backup
pub async fn list_backups_handler(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
) -> AppResult<Json<Vec<BackupInfoDto>>> {
    let dir = backups_dir(&state.config);
    let backups = tokio::task::spawn_blocking(move || list_backups(&dir))
        .await
        .map_err(|_| AppError::internal("backup task failed"))??;
    Ok(Json(backups))
}

/// GET /api/v1/admin/backup/download/{file_name}
pub async fn download_backup(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
    PathParam(file_name): PathParam<String>,
) -> AppResult<Response> {
    let path = resolve_backup_path(&state.config, &file_name)?;
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => AppError::not_found("backup not found"),
            _ => {
                tracing::error!(error = %err, "backup open failed");
                AppError::internal("backup download failed")
            }
        })?;
    let meta = file.metadata().await.map_err(|err| {
        tracing::error!(error = %err, "backup metadata failed");
        AppError::internal("backup download failed")
    })?;
    if !meta.is_file() {
        return Err(AppError::not_found("backup not found"));
    }
    let len = meta.len();
    let body = crate::watch::playback::stream_io::stream_file_body(
        file,
        len,
        crate::watch::playback::stream_io::DEFAULT_STREAM_CHUNK_BYTES,
    );
    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/vnd.sqlite3"),
    );
    headers.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&len.to_string())
            .map_err(|_| AppError::internal("invalid content length"))?,
    );
    let disposition = format!("attachment; filename=\"{file_name}\"");
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition)
            .map_err(|_| AppError::internal("invalid content disposition"))?,
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// POST /api/v1/admin/backup/restore
pub async fn restore_backup_handler(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    ApiJson(req): ApiJson<BackupRestoreRequest>,
) -> AppResult<Json<BackupRestoreResponse>> {
    auth.require_csrf(&headers)?;
    let response = super::backup_restore::restore_backup(&state, &auth.account, req).await?;
    Ok(Json(response))
}

/// Admin backup routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/admin/backup", get(list_backups_handler))
        .route("/api/v1/admin/backup/export", post(export_backup))
        .route(
            "/api/v1/admin/backup/download/{file_name}",
            get(download_backup),
        )
        .route("/api/v1/admin/backup/restore", post(restore_backup_handler))
}
