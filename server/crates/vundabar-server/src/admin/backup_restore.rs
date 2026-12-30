//! Validated restore of a `library.db` backup produced by
//! `POST /api/v1/admin/backup/export`.
//!
//! Validation (always, dry-run and confirm):
//! * file name must pass the strict policy and resolve inside `<data_dir>/backups`;
//! * first 16 bytes must be the SQLite header (`SQLite format 3\0`);
//! * the file is opened read-only + immutable and must contain the required
//!   tables (`accounts`, `libraries`, `account_library_access`, `server_settings`)
//!   and required columns; every row is validated (roles, spaces/kinds, JSON,
//!   access references) before any write.
//!
//! Confirm import (single transaction on `library.db`):
//! * accounts: upsert by username (insert missing; update password_hash / role /
//!   disabled on existing — `created_at` is preserved for existing accounts);
//! * libraries: match by name first, then by root_path; update
//!   space/kind/root_path/options/declarative; root-path collisions with a
//!   differently-named library are skipped and reported in the message;
//! * `account_library_access`: replaced for every imported account (mapped via
//!   the account/library id maps);
//! * `server_settings`: upsert by key (branding, providers, retention, ...).
//!
//! Accounts, sessions, API keys and libraries that exist in the current state
//! but are absent from the backup are left untouched, so the acting admin's
//! session stays valid. A restore that would leave zero active admins is
//! rejected before commit. Errors never leak SQL details or filesystem paths
//! beyond the validated file name.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use vundabar_types::admin::{BackupRestoreRequest, BackupRestoreResponse};
use vundabar_types::{AccountDto, AccountRole, LibraryKind, MediaSpace};

use crate::activity::log_admin;
use crate::state::AppState;

use super::backup::resolve_backup_path;

/// Expected SQLite file header (16 bytes including the trailing NUL).
const SQLITE_HEADER: &[u8] = b"SQLite format 3\0";
/// Required tables in a restorable backup.
const REQUIRED_TABLES: [&str; 4] = [
    "accounts",
    "libraries",
    "account_library_access",
    "server_settings",
];
/// Required columns per table (anything else in the backup is ignored).
const REQUIRED_COLUMNS: [(&str, &[&str]); 4] = [
    (
        "accounts",
        &[
            "id",
            "username",
            "password_hash",
            "role",
            "disabled",
            "created_at",
        ],
    ),
    (
        "libraries",
        &[
            "id",
            "name",
            "space",
            "kind",
            "root_path",
            "options_json",
            "declarative",
            "created_at",
        ],
    ),
    ("account_library_access", &["account_id", "library_id"]),
    ("server_settings", &["key", "value", "updated_at"]),
];

/// Raw `accounts` row tuple selected from the backup database.
type AccountRecord = (i64, String, String, String, i64, i64);
/// Raw `libraries` row tuple selected from the backup database.
type LibraryRecord = (i64, String, String, String, String, String, i64, i64);

/// One validated account row from the backup.
struct BackupAccount {
    id: i64,
    username: String,
    password_hash: String,
    role: AccountRole,
    disabled: bool,
    created_at: i64,
}

/// One validated library row from the backup.
struct BackupLibrary {
    id: i64,
    name: String,
    space: MediaSpace,
    kind: LibraryKind,
    root_path: String,
    options_json: String,
    declarative: bool,
    created_at: i64,
}

/// One validated `server_settings` row from the backup.
struct BackupSetting {
    key: String,
    value: String,
    updated_at: i64,
}

/// Fully validated backup contents.
struct BackupSnapshot {
    accounts: Vec<BackupAccount>,
    libraries: Vec<BackupLibrary>,
    access: Vec<(i64, i64)>,
    settings: Vec<BackupSetting>,
    grant_map: HashMap<i64, Vec<i64>>,
}

/// Counts applied by the transactional import.
struct ImportResult {
    accounts: i64,
    libraries: i64,
    access_grants: i64,
    settings: i64,
    skipped_libraries: Vec<String>,
}

fn as_i64(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Typed 422 validation error for a broken/invalid backup; `details` carries
/// only the backup file name + a machine-readable reason (never SQL text).
fn invalid_backup(
    file_name: &str,
    reason: &str,
    message: impl Into<String>,
    extra: Value,
) -> crate::error::AppError {
    let mut details = json!({ "reason": reason, "file_name": file_name });
    if let Some(map) = details.as_object_mut()
        && let Some(extra_map) = extra.as_object()
    {
        for (key, value) in extra_map {
            map.insert(key.clone(), value.clone());
        }
    }
    crate::error::AppError::validation(message.into()).with_details(details)
}

fn corrupt(file_name: &str, err: sqlx::Error) -> crate::error::AppError {
    tracing::warn!(error = %err, file = %file_name, "backup inspection failed");
    invalid_backup(
        file_name,
        "corrupt_backup",
        "backup file is corrupt or not a readable SQLite database",
        Value::Null,
    )
}

/// Verify the SQLite magic header before handing the file to SQLite.
async fn verify_sqlite_header(path: &Path, file_name: &str) -> crate::error::AppResult<()> {
    let read_path = path.to_path_buf();
    let read = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
        use std::io::Read as _;
        let mut file = std::fs::File::open(&read_path)?;
        let mut buf = [0u8; 16];
        let mut filled = 0usize;
        while filled < buf.len() {
            let read = file.read(&mut buf[filled..])?;
            if read == 0 {
                break;
            }
            filled += read;
        }
        Ok(buf[..filled].to_vec())
    })
    .await
    .map_err(|_| crate::error::AppError::internal("backup validation task failed"))?;
    let header = match read {
        Ok(header) => header,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(crate::error::AppError::not_found("backup not found"));
        }
        Err(err) => {
            tracing::warn!(error = %err, file = %file_name, "backup header read failed");
            return Err(invalid_backup(
                file_name,
                "corrupt_backup",
                "backup file could not be read",
                Value::Null,
            ));
        }
    };
    if header.as_slice() != SQLITE_HEADER {
        return Err(invalid_backup(
            file_name,
            "invalid_sqlite_header",
            "backup file is not a valid SQLite database",
            Value::Null,
        ));
    }
    Ok(())
}

fn bad_data(
    file_name: &str,
    table: &str,
    row_id: Option<i64>,
    message: &str,
) -> crate::error::AppError {
    let extra = match row_id {
        Some(id) => json!({ "table": table, "row_id": id }),
        None => json!({ "table": table }),
    };
    invalid_backup(file_name, "invalid_backup_data", message, extra)
}

/// Validate the schema + rows of an opened backup database.
async fn inspect_backup(
    pool: &SqlitePool,
    file_name: &str,
) -> crate::error::AppResult<BackupSnapshot> {
    // 1. Required tables.
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('accounts', 'libraries', 'account_library_access', 'server_settings')",
    )
    .fetch_all(pool)
    .await
    .map_err(|err| corrupt(file_name, err))?;
    let missing_tables: Vec<&str> = REQUIRED_TABLES
        .iter()
        .copied()
        .filter(|table| !tables.iter().any(|name| name.as_str() == *table))
        .collect();
    if !missing_tables.is_empty() {
        return Err(invalid_backup(
            file_name,
            "missing_tables",
            "backup is missing required tables",
            json!({ "missing_tables": missing_tables }),
        ));
    }

    // 2. Required columns (PRAGMA table_info on static trusted table names).
    for (table, columns) in REQUIRED_COLUMNS {
        let sql = format!("PRAGMA table_info({table})");
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .fetch_all(pool)
            .await
            .map_err(|err| corrupt(file_name, err))?;
        let mut present: HashSet<String> = HashSet::new();
        for row in &rows {
            let name: String = row.try_get("name").map_err(|err| corrupt(file_name, err))?;
            present.insert(name);
        }
        let missing_columns: Vec<&str> = columns
            .iter()
            .copied()
            .filter(|column| !present.contains(*column))
            .collect();
        if !missing_columns.is_empty() {
            return Err(invalid_backup(
                file_name,
                "missing_columns",
                format!("backup table '{table}' is missing required columns"),
                json!({ "table": table, "missing_columns": missing_columns }),
            ));
        }
    }

    // 3. Accounts.
    let account_rows: Vec<AccountRecord> = sqlx::query_as(
        "SELECT id, username, password_hash, role, disabled, created_at FROM accounts ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .map_err(|err| corrupt(file_name, err))?;
    let mut accounts = Vec::with_capacity(account_rows.len());
    let mut account_ids: HashSet<i64> = HashSet::new();
    for (id, username, password_hash, role_raw, disabled, created_at) in account_rows {
        let Some(role) = AccountRole::parse(&role_raw) else {
            return Err(bad_data(
                file_name,
                "accounts",
                Some(id),
                "backup contains an account with an invalid role",
            ));
        };
        let trimmed = username.trim();
        if trimmed.is_empty()
            || trimmed.chars().count() > 64
            || password_hash.is_empty()
            || !matches!(disabled, 0 | 1)
        {
            return Err(bad_data(
                file_name,
                "accounts",
                Some(id),
                "backup contains an invalid account row",
            ));
        }
        if !account_ids.insert(id) {
            return Err(bad_data(
                file_name,
                "accounts",
                Some(id),
                "backup contains duplicate account ids",
            ));
        }
        accounts.push(BackupAccount {
            id,
            username,
            password_hash,
            role,
            disabled: disabled != 0,
            created_at,
        });
    }

    // 4. Libraries.
    let library_rows: Vec<LibraryRecord> = sqlx::query_as(
        "SELECT id, name, space, kind, root_path, options_json, declarative, created_at FROM libraries ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .map_err(|err| corrupt(file_name, err))?;
    let mut libraries = Vec::with_capacity(library_rows.len());
    let mut library_ids: HashSet<i64> = HashSet::new();
    for (id, name, space_raw, kind_raw, root_path, options_json, declarative, created_at) in
        library_rows
    {
        let Some(space) = MediaSpace::parse(&space_raw) else {
            return Err(bad_data(
                file_name,
                "libraries",
                Some(id),
                "backup contains a library with an invalid space",
            ));
        };
        let Some(kind) = LibraryKind::parse(&kind_raw) else {
            return Err(bad_data(
                file_name,
                "libraries",
                Some(id),
                "backup contains a library with an invalid kind",
            ));
        };
        let options: Value = match serde_json::from_str(&options_json) {
            Ok(value) => value,
            Err(_) => {
                return Err(bad_data(
                    file_name,
                    "libraries",
                    Some(id),
                    "backup contains a library with invalid options_json",
                ));
            }
        };
        if kind.space() != space
            || name.trim().is_empty()
            || name.trim().chars().count() > 64
            || root_path.trim().is_empty()
            || !options.is_object()
            || !matches!(declarative, 0 | 1)
        {
            return Err(bad_data(
                file_name,
                "libraries",
                Some(id),
                "backup contains an invalid library row",
            ));
        }
        if !library_ids.insert(id) {
            return Err(bad_data(
                file_name,
                "libraries",
                Some(id),
                "backup contains duplicate library ids",
            ));
        }
        libraries.push(BackupLibrary {
            id,
            name,
            space,
            kind,
            root_path,
            options_json: options.to_string(),
            declarative: declarative != 0,
            created_at,
        });
    }

    // 5. Access grants (must reference accounts/libraries present in the backup).
    let access: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT account_id, library_id FROM account_library_access ORDER BY account_id, library_id",
    )
    .fetch_all(pool)
    .await
    .map_err(|err| corrupt(file_name, err))?;
    let mut grant_map: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut seen_grants: HashSet<(i64, i64)> = HashSet::new();
    for (account_id, library_id) in &access {
        if !account_ids.contains(account_id) || !library_ids.contains(library_id) {
            return Err(bad_data(
                file_name,
                "account_library_access",
                None,
                "backup contains an access grant referencing a missing account or library",
            ));
        }
        if seen_grants.insert((*account_id, *library_id)) {
            grant_map.entry(*account_id).or_default().push(*library_id);
        }
    }

    // 6. Settings (values are JSON text; keys must be non-empty).
    let setting_rows: Vec<(String, String, i64)> =
        sqlx::query_as("SELECT key, value, updated_at FROM server_settings ORDER BY key")
            .fetch_all(pool)
            .await
            .map_err(|err| corrupt(file_name, err))?;
    let mut settings = Vec::with_capacity(setting_rows.len());
    for (key, value, updated_at) in setting_rows {
        if key.trim().is_empty() || serde_json::from_str::<Value>(&value).is_err() {
            return Err(bad_data(
                file_name,
                "server_settings",
                None,
                "backup contains an invalid server setting row",
            ));
        }
        settings.push(BackupSetting {
            key,
            value,
            updated_at,
        });
    }

    Ok(BackupSnapshot {
        accounts,
        libraries,
        access,
        settings,
        grant_map,
    })
}

/// Transactional import of a validated snapshot. Returns applied counts.
async fn import_snapshot(
    state: &Arc<AppState>,
    file_name: &str,
    snapshot: &BackupSnapshot,
) -> crate::error::AppResult<ImportResult> {
    let mut tx = state.db.library().begin().await?;

    // Accounts: upsert by username (existing rows keep their created_at + id).
    let mut account_map: HashMap<i64, i64> = HashMap::new();
    let mut accounts_imported: i64 = 0;
    for account in &snapshot.accounts {
        let existing: Option<i64> =
            sqlx::query_scalar("SELECT id FROM accounts WHERE username = ?1")
                .bind(&account.username)
                .fetch_optional(&mut *tx)
                .await?;
        let current_id = match existing {
            Some(id) => {
                sqlx::query(
                    "UPDATE accounts SET password_hash = ?1, role = ?2, disabled = ?3 WHERE id = ?4",
                )
                .bind(&account.password_hash)
                .bind(account.role.as_str())
                .bind(i64::from(account.disabled))
                .bind(id)
                .execute(&mut *tx)
                .await?;
                id
            }
            None => {
                let done = sqlx::query(
                    "INSERT INTO accounts (username, password_hash, role, disabled, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )
                .bind(&account.username)
                .bind(&account.password_hash)
                .bind(account.role.as_str())
                .bind(i64::from(account.disabled))
                .bind(account.created_at)
                .execute(&mut *tx)
                .await?;
                done.last_insert_rowid()
            }
        };
        account_map.insert(account.id, current_id);
        accounts_imported = accounts_imported.saturating_add(1);
    }

    // Libraries: match by name first, then by root_path.
    let mut library_map: HashMap<i64, i64> = HashMap::new();
    let mut libraries_imported: i64 = 0;
    let mut skipped_libraries: Vec<String> = Vec::new();
    for library in &snapshot.libraries {
        let by_name: Option<(i64, String)> =
            sqlx::query_as("SELECT id, root_path FROM libraries WHERE name = ?1")
                .bind(&library.name)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some((existing_id, existing_root)) = by_name {
            library_map.insert(library.id, existing_id);
            if existing_root != library.root_path {
                // Never steal a root_path owned by a differently-named library.
                let collision: Option<i64> = sqlx::query_scalar(
                    "SELECT id FROM libraries WHERE root_path = ?1 AND id != ?2",
                )
                .bind(&library.root_path)
                .bind(existing_id)
                .fetch_optional(&mut *tx)
                .await?;
                if collision.is_some() {
                    skipped_libraries.push(library.name.clone());
                    continue;
                }
            }
            sqlx::query(
                "UPDATE libraries
                 SET space = ?1, kind = ?2, root_path = ?3, options_json = ?4, declarative = ?5
                 WHERE id = ?6",
            )
            .bind(library.space.as_str())
            .bind(library.kind.as_str())
            .bind(&library.root_path)
            .bind(&library.options_json)
            .bind(i64::from(library.declarative))
            .bind(existing_id)
            .execute(&mut *tx)
            .await?;
            libraries_imported = libraries_imported.saturating_add(1);
            continue;
        }
        let by_root: Option<i64> =
            sqlx::query_scalar("SELECT id FROM libraries WHERE root_path = ?1")
                .bind(&library.root_path)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some(existing_id) = by_root {
            // Same root under a different name in the current state: the backup
            // name is free (no name match), so restore the backup identity.
            sqlx::query(
                "UPDATE libraries
                 SET name = ?1, space = ?2, kind = ?3, options_json = ?4, declarative = ?5
                 WHERE id = ?6",
            )
            .bind(&library.name)
            .bind(library.space.as_str())
            .bind(library.kind.as_str())
            .bind(&library.options_json)
            .bind(i64::from(library.declarative))
            .bind(existing_id)
            .execute(&mut *tx)
            .await?;
            library_map.insert(library.id, existing_id);
            libraries_imported = libraries_imported.saturating_add(1);
            continue;
        }
        let done = sqlx::query(
            "INSERT INTO libraries (name, space, kind, root_path, options_json, declarative, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(&library.name)
        .bind(library.space.as_str())
        .bind(library.kind.as_str())
        .bind(&library.root_path)
        .bind(&library.options_json)
        .bind(i64::from(library.declarative))
        .bind(library.created_at)
        .execute(&mut *tx)
        .await?;
        library_map.insert(library.id, done.last_insert_rowid());
        libraries_imported = libraries_imported.saturating_add(1);
    }

    // Access grants: replace for every imported account; map backup ids to
    // current ids; grants for skipped/unknown libraries are dropped.
    let mut grants_imported: i64 = 0;
    for account in &snapshot.accounts {
        let Some(current_account_id) = account_map.get(&account.id).copied() else {
            continue;
        };
        sqlx::query("DELETE FROM account_library_access WHERE account_id = ?1")
            .bind(current_account_id)
            .execute(&mut *tx)
            .await?;
        let grants: &[i64] = snapshot
            .grant_map
            .get(&account.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut seen: HashSet<i64> = HashSet::new();
        for backup_library_id in grants {
            let Some(current_library_id) = library_map.get(backup_library_id).copied() else {
                continue;
            };
            if !seen.insert(current_library_id) {
                continue;
            }
            let done = sqlx::query(
                "INSERT OR IGNORE INTO account_library_access (account_id, library_id) VALUES (?1, ?2)",
            )
            .bind(current_account_id)
            .bind(current_library_id)
            .execute(&mut *tx)
            .await?;
            grants_imported =
                grants_imported.saturating_add(i64::try_from(done.rows_affected()).unwrap_or(0));
        }
    }

    // Settings: upsert by key.
    let mut settings_imported: i64 = 0;
    for setting in &snapshot.settings {
        sqlx::query(
            "INSERT INTO server_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(&setting.key)
        .bind(&setting.value)
        .bind(setting.updated_at)
        .execute(&mut *tx)
        .await?;
        settings_imported = settings_imported.saturating_add(1);
    }

    // Never lock the operator out: the resulting state must keep an active admin.
    let active_admins: i64 =
        sqlx::query_scalar("SELECT count(*) FROM accounts WHERE role = 'admin' AND disabled = 0")
            .fetch_one(&mut *tx)
            .await?;
    if active_admins == 0 {
        return Err(invalid_backup(
            file_name,
            "no_active_admin",
            "backup would leave no active administrator; restore aborted",
            Value::Null,
        ));
    }

    tx.commit().await?;
    Ok(ImportResult {
        accounts: accounts_imported,
        libraries: libraries_imported,
        access_grants: grants_imported,
        settings: settings_imported,
        skipped_libraries,
    })
}

/// Validate and (when `confirm == true`) apply a backup restore.
pub async fn restore_backup(
    state: &Arc<AppState>,
    actor: &AccountDto,
    req: BackupRestoreRequest,
) -> crate::error::AppResult<BackupRestoreResponse> {
    let file_name = req.file_name.trim().to_owned();
    let path = resolve_backup_path(&state.config, &file_name)?;
    verify_sqlite_header(&path, &file_name).await?;

    // Read-only + immutable connection: SQLite never writes next to the backup.
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .read_only(true)
        .immutable(true)
        .busy_timeout(Duration::from_secs(2));
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(options)
        .await
        .map_err(|err| corrupt(&file_name, err))?;
    let snapshot = inspect_backup(&pool, &file_name).await;
    pool.close().await;
    let snapshot = snapshot?;

    let backup_counts = (
        as_i64(snapshot.accounts.len()),
        as_i64(snapshot.libraries.len()),
        as_i64(snapshot.access.len()),
        as_i64(snapshot.settings.len()),
    );

    if !req.confirm {
        let message = format!(
            "backup '{file_name}' validated (dry-run): {} account(s), {} library(ies), {} access grant(s), {} setting(s); no changes applied",
            backup_counts.0, backup_counts.1, backup_counts.2, backup_counts.3
        );
        log_admin(
            &state.db,
            "admin.backup_restore_validated",
            &message,
            actor,
            None,
        )
        .await?;
        return Ok(BackupRestoreResponse {
            validated: true,
            restored: false,
            accounts: backup_counts.0,
            libraries: backup_counts.1,
            access_grants: backup_counts.2,
            settings: backup_counts.3,
            message,
        });
    }

    let imported = import_snapshot(state, &file_name, &snapshot).await?;
    // Catalog visibility changed: bump ACL/write epochs + revision counters.
    state.db.bump_acl_epoch();
    state.db.bump_write_epoch();
    state.db.bump_meta_counter("library_rev").await?;
    state.db.bump_meta_counter("search_rev").await?;

    let mut message = format!(
        "backup '{file_name}' restored: {} account(s), {} library(ies), {} access grant(s), {} setting(s)",
        imported.accounts, imported.libraries, imported.access_grants, imported.settings
    );
    if !imported.skipped_libraries.is_empty() {
        message.push_str(&format!(
            "; skipped {} library(ies) with root_path conflicts: {}",
            imported.skipped_libraries.len(),
            imported.skipped_libraries.join(", ")
        ));
    }
    log_admin(&state.db, "admin.backup_restored", &message, actor, None).await?;

    Ok(BackupRestoreResponse {
        validated: true,
        restored: true,
        accounts: imported.accounts,
        libraries: imported.libraries,
        access_grants: imported.access_grants,
        settings: imported.settings,
        message,
    })
}
