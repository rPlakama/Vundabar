//! Account queries shared by auth handlers and the admin user API.

use sqlx::{Row, SqlitePool};
use vundabar_types::{AccountDto, AccountRole};

use crate::auth::password::sha256_hex;
use crate::db::Db;
use crate::error::{AppError, AppResult};

/// Account row paired with password material (internal only).
#[derive(Debug, Clone)]
pub struct AccountRow {
    pub dto: AccountDto,
    pub password_hash: String,
}

impl AccountRow {
    fn from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<Self> {
        let role_raw: String = row.try_get("role")?;
        let role = AccountRole::parse(&role_raw)
            .ok_or_else(|| AppError::internal("corrupt account role"))?;
        Ok(Self {
            dto: AccountDto {
                id: row.try_get("id")?,
                username: row.try_get("username")?,
                role,
                disabled: row.try_get::<i64, _>("disabled")? != 0,
                created_at: row.try_get("created_at")?,
            },
            password_hash: row.try_get("password_hash")?,
        })
    }
}

/// Number of accounts (used to gate `/auth/setup`).
pub async fn account_count(db: &Db) -> AppResult<i64> {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM accounts")
        .fetch_one(db.library())
        .await?;
    Ok(count)
}

/// Fetch an account by id.
pub async fn account_by_id(db: &Db, id: i64) -> AppResult<Option<AccountRow>> {
    let row = sqlx::query(
        "SELECT id, username, password_hash, role, disabled, created_at FROM accounts WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(db.library())
    .await?;
    row.map(|row| AccountRow::from_row(&row)).transpose()
}

/// Fetch an account by username (case-insensitive via column collation).
pub async fn account_by_username(db: &Db, username: &str) -> AppResult<Option<AccountRow>> {
    let row = sqlx::query(
        "SELECT id, username, password_hash, role, disabled, created_at FROM accounts WHERE username = ?1",
    )
    .bind(username)
    .fetch_optional(db.library())
    .await?;
    row.map(|row| AccountRow::from_row(&row)).transpose()
}

/// List all accounts ordered by id.
pub async fn list_accounts(pool: &SqlitePool) -> AppResult<Vec<AccountDto>> {
    let rows = sqlx::query(
        "SELECT id, username, password_hash, role, disabled, created_at FROM accounts ORDER BY id",
    )
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(AccountRow::from_row)
        .map(|r| r.map(|a| a.dto))
        .collect()
}

/// Create an account with an already-hashed password.
pub async fn insert_account(
    db: &Db,
    username: &str,
    password_hash: &str,
    role: AccountRole,
) -> AppResult<AccountDto> {
    let now = crate::db::now_ms();
    let result = sqlx::query(
        "INSERT INTO accounts (username, password_hash, role, disabled, created_at) VALUES (?1, ?2, ?3, 0, ?4)",
    )
    .bind(username)
    .bind(password_hash)
    .bind(role.as_str())
    .bind(now)
    .execute(db.library())
    .await;
    let id = match result {
        Ok(done) => done.last_insert_rowid(),
        Err(sqlx::Error::Database(db_err)) => {
            let msg = db_err.message().to_owned();
            if msg.contains("UNIQUE constraint failed") {
                return Err(AppError::conflict("username already exists"));
            }
            return Err(AppError::from(sqlx::Error::Database(db_err)));
        }
        Err(other) => return Err(AppError::from(other)),
    };
    db.bump_write_epoch();
    Ok(AccountDto {
        id,
        username: username.to_owned(),
        role,
        disabled: false,
        created_at: now,
    })
}

/// Update an account's password hash.
pub async fn update_password(db: &Db, account_id: i64, password_hash: &str) -> AppResult<()> {
    let result = sqlx::query("UPDATE accounts SET password_hash = ?1 WHERE id = ?2")
        .bind(password_hash)
        .bind(account_id)
        .execute(db.library())
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("account not found"));
    }
    db.bump_acl_epoch();
    db.bump_write_epoch();
    Ok(())
}

/// Count active admin accounts (excluding disabled ones); used to prevent
/// locking out the last administrator.
pub async fn active_admin_count(pool: &SqlitePool) -> AppResult<i64> {
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM accounts WHERE role = 'admin' AND disabled = 0")
            .fetch_one(pool)
            .await?;
    Ok(count)
}

/// Hash a session/api-key token for storage/lookup (never store raw tokens).
#[must_use]
pub fn hash_token(token: &str) -> String {
    sha256_hex(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_hashing_is_deterministic_and_opaque() {
        let h1 = hash_token("vnd_abc");
        let h2 = hash_token("vnd_abc");
        assert_eq!(h1, h2);
        assert_ne!(h1, hash_token("vnd_abd"));
        assert!(!h1.contains("vnd_abc"));
        assert_eq!(h1.len(), 64);
    }
}
