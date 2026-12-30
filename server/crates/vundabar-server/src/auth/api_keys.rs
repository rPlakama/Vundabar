//! Scoped Bearer API keys: creation (`vnd_...` shown once), hashed storage,
//! lookup/authentication and revocation.

use serde_json::Value;
use sqlx::Row;
use vundabar_types::{AccountDto, AccountRole, ApiKeyDto, ApiKeyScope, CreatedApiKeyResponse};

use crate::auth::accounts::hash_token;
use crate::auth::password::random_token;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};

/// Internal API key row joined with account identity for authentication.
#[derive(Debug, Clone)]
pub struct ResolvedApiKey {
    pub key_id: i64,
    pub account: AccountDto,
    pub scopes: Vec<ApiKeyScope>,
    pub allow_external: bool,
}

/// Parse the JSON scope array stored in `api_keys.scopes`.
#[must_use]
pub fn parse_scopes(raw: &str) -> Vec<ApiKeyScope> {
    serde_json::from_str::<Vec<String>>(raw)
        .unwrap_or_default()
        .iter()
        .filter_map(|s| ApiKeyScope::parse(s))
        .collect()
}

/// Serialize scopes for storage.
pub fn scopes_json(scopes: &[ApiKeyScope]) -> AppResult<String> {
    let names: Vec<&str> = scopes.iter().map(|s| s.as_str()).collect();
    serde_json::to_string(&names).map_err(AppError::from)
}

/// Validate + normalize requested scopes (non-empty, de-duplicated, stable order).
pub fn normalize_scopes(scopes: &[ApiKeyScope]) -> AppResult<Vec<ApiKeyScope>> {
    if scopes.is_empty() {
        return Err(AppError::validation("at least one scope is required"));
    }
    let mut out: Vec<ApiKeyScope> = Vec::new();
    for scope in ApiKeyScope::all() {
        if scopes.contains(&scope) {
            out.push(scope);
        }
    }
    if out.is_empty() {
        return Err(AppError::validation("no valid scopes supplied"));
    }
    Ok(out)
}

/// Create a new API key. The plaintext token is returned exactly once.
///
/// External keys (`allow_external = true`) may be created by any account for
/// non-admin scopes (`read:watch`, `read:read`, `write:progress`). Granting the
/// `admin` scope on an external key requires `allow_admin_external` and an
/// admin account.
pub async fn create_api_key(
    db: &Db,
    account_id: i64,
    name: &str,
    scopes: &[ApiKeyScope],
    allow_external: bool,
    allow_admin_external: bool,
) -> AppResult<CreatedApiKeyResponse> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(AppError::validation("API key name must be 1–64 characters"));
    }
    let scopes = normalize_scopes(scopes)?;
    if allow_external {
        let role_raw: Option<String> =
            sqlx::query_scalar("SELECT role FROM accounts WHERE id = ?1")
                .bind(account_id)
                .fetch_optional(db.library())
                .await?;
        let Some(role_raw) = role_raw else {
            return Err(AppError::not_found("account not found"));
        };
        let role = AccountRole::parse(&role_raw);
        if scopes.contains(&ApiKeyScope::Admin)
            && !(allow_admin_external && role == Some(AccountRole::Admin))
        {
            return Err(AppError::validation(
                "external API keys cannot include the 'admin' scope unless admin bridge access is enabled on an admin account",
            ));
        }
    }
    let token = format!("vnd_{}", random_token(32)?);
    let prefix: String = token.chars().take(12).collect();
    let token_hash = hash_token(&token);
    let now = now_ms();
    let result = sqlx::query(
        "INSERT INTO api_keys (account_id, name, prefix, token_hash, scopes, allow_external, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(account_id)
    .bind(name)
    .bind(&prefix)
    .bind(&token_hash)
    .bind(scopes_json(&scopes)?)
    .bind(i64::from(allow_external))
    .bind(now)
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(CreatedApiKeyResponse {
        key: ApiKeyDto {
            id: result.last_insert_rowid(),
            name: name.to_owned(),
            prefix,
            scopes,
            allow_external,
            created_at: now,
            last_used: None,
        },
        token,
    })
}

/// List an account's API keys (metadata only; never the token or hash).
pub async fn list_api_keys(db: &Db, account_id: i64) -> AppResult<Vec<ApiKeyDto>> {
    let rows = sqlx::query(
        "SELECT id, name, prefix, scopes, allow_external, created_at, last_used FROM api_keys WHERE account_id = ?1 ORDER BY id",
    )
    .bind(account_id)
    .fetch_all(db.library())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let scopes_raw: String = row.try_get("scopes")?;
        out.push(ApiKeyDto {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            prefix: row.try_get("prefix")?,
            scopes: parse_scopes(&scopes_raw),
            allow_external: row.try_get::<i64, _>("allow_external")? != 0,
            created_at: row.try_get("created_at")?,
            last_used: row.try_get("last_used")?,
        });
    }
    Ok(out)
}

/// Resolve a Bearer token to its account + scopes; updates `last_used`.
pub async fn resolve_api_key(db: &Db, token: &str) -> AppResult<Option<ResolvedApiKey>> {
    if !token.starts_with("vnd_") {
        return Ok(None);
    }
    let token_hash = hash_token(token);
    resolve_api_key_by_hash(db, &token_hash).await
}

/// Resolve an API key by its SHA-256 hex digest (used by both HTTP auth and
/// the isolated internal RPC auth check without passing plaintext tokens).
pub async fn resolve_api_key_by_hash(
    db: &Db,
    token_hash_hex: &str,
) -> AppResult<Option<ResolvedApiKey>> {
    let row = sqlx::query(
        "SELECT k.id AS key_id, k.scopes, k.allow_external, k.last_used,
                a.id AS account_id, a.username, a.role, a.disabled, a.created_at
         FROM api_keys k JOIN accounts a ON a.id = k.account_id
         WHERE k.token_hash = ?1",
    )
    .bind(token_hash_hex)
    .fetch_optional(db.library_ro())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let disabled = row.try_get::<i64, _>("disabled")? != 0;
    if disabled {
        return Ok(None);
    }
    let role_raw: String = row.try_get("role")?;
    let role = AccountRole::parse(&role_raw).ok_or_else(|| AppError::internal("corrupt role"))?;
    let scopes_raw: String = row.try_get("scopes")?;
    let scopes = parse_scopes(&scopes_raw);
    let allow_external = row.try_get::<i64, _>("allow_external")? != 0;
    let key_id: i64 = row.try_get("key_id")?;
    let last_used: Option<i64> = row.try_get("last_used")?;
    let now = now_ms();
    if last_used.map(|t| now - t > 60_000).unwrap_or(true) {
        let pool = db.library().clone();
        tokio::spawn(async move {
            let _ = sqlx::query("UPDATE api_keys SET last_used = ?1 WHERE id = ?2")
                .bind(now)
                .bind(key_id)
                .execute(&pool)
                .await;
        });
    }
    Ok(Some(ResolvedApiKey {
        key_id,
        account: AccountDto {
            id: row.try_get("account_id")?,
            username: row.try_get("username")?,
            role,
            disabled: false,
            created_at: row.try_get("created_at")?,
        },
        scopes,
        allow_external,
    }))
}

/// Delete an account's own key.
pub async fn delete_api_key(db: &Db, account_id: i64, key_id: i64) -> AppResult<bool> {
    let result = sqlx::query("DELETE FROM api_keys WHERE id = ?1 AND account_id = ?2")
        .bind(key_id)
        .bind(account_id)
        .execute(db.library())
        .await?;
    if result.rows_affected() > 0 {
        db.bump_acl_epoch();
        db.bump_write_epoch();
        return Ok(true);
    }
    // A key that exists but belongs to someone else is a permission error only
    // for admin callers; report "not found" to avoid leaking key ids.
    Ok(false)
}

/// Revoke every API key of an account. Returns the number revoked.
pub async fn revoke_all_api_keys(db: &Db, account_id: i64) -> AppResult<u64> {
    let result = sqlx::query("DELETE FROM api_keys WHERE account_id = ?1")
        .bind(account_id)
        .execute(db.library())
        .await?;
    if result.rows_affected() > 0 {
        db.bump_acl_epoch();
        db.bump_write_epoch();
    }
    Ok(result.rows_affected())
}

/// Delete any API key by id (admin action). Returns true if removed.
pub async fn delete_any_api_key(db: &Db, key_id: i64) -> AppResult<bool> {
    let result = sqlx::query("DELETE FROM api_keys WHERE id = ?1")
        .bind(key_id)
        .execute(db.library())
        .await?;
    if result.rows_affected() > 0 {
        db.bump_acl_epoch();
        db.bump_write_epoch();
        return Ok(true);
    }
    Ok(false)
}

/// Count a user's API keys (admin user table).
pub async fn count_api_keys(pool: &sqlx::SqlitePool, account_id: i64) -> AppResult<i64> {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM api_keys WHERE account_id = ?1")
        .bind(account_id)
        .fetch_one(pool)
        .await?;
    Ok(count)
}

/// Revoke every external-bridge API key across all accounts (incident kill-switch).
pub async fn revoke_external_api_keys(db: &Db) -> AppResult<u64> {
    let result = sqlx::query("DELETE FROM api_keys WHERE allow_external = 1")
        .execute(db.library())
        .await?;
    if result.rows_affected() > 0 {
        db.bump_acl_epoch();
        db.bump_write_epoch();
    }
    Ok(result.rows_affected())
}

/// Admin listing of every API key with owner username.
pub async fn list_all_api_keys(db: &Db) -> AppResult<Vec<vundabar_types::AdminApiKeyDto>> {
    let rows = sqlx::query(
        "SELECT k.id, k.account_id, a.username, k.name, k.prefix, k.scopes, k.allow_external, k.created_at, k.last_used
         FROM api_keys k JOIN accounts a ON a.id = k.account_id
         ORDER BY k.created_at DESC, k.id DESC",
    )
    .fetch_all(db.library())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let scopes_raw: String = row.try_get("scopes")?;
        out.push(vundabar_types::AdminApiKeyDto {
            id: row.try_get("id")?,
            account_id: row.try_get("account_id")?,
            username: row.try_get("username")?,
            name: row.try_get("name")?,
            prefix: row.try_get("prefix")?,
            scopes: parse_scopes(&scopes_raw),
            allow_external: row.try_get::<i64, _>("allow_external")? != 0,
            created_at: row.try_get("created_at")?,
            last_used: row.try_get("last_used")?,
        });
    }
    Ok(out)
}

/// Convenience: parse a scope list from JSON value (admin settings/imports).
#[must_use]
pub fn scopes_from_value(value: &Value) -> Vec<ApiKeyScope> {
    value
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().and_then(ApiKeyScope::parse))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_normalize_and_round_trip() {
        let normalized = normalize_scopes(&[ApiKeyScope::Admin, ApiKeyScope::ReadWatch]);
        assert_eq!(
            normalized.ok(),
            Some(vec![ApiKeyScope::ReadWatch, ApiKeyScope::Admin])
        );
        assert!(normalize_scopes(&[]).is_err());
        let json = scopes_json(&[ApiKeyScope::ReadRead, ApiKeyScope::WriteProgress]);
        assert_eq!(
            json.ok().as_deref(),
            Some(r#"["read:read","write:progress"]"#)
        );
        let parsed = parse_scopes(r#"["read:read","write:progress"]"#);
        assert_eq!(
            parsed,
            vec![ApiKeyScope::ReadRead, ApiKeyScope::WriteProgress]
        );
        assert!(parse_scopes("garbage").is_empty());
    }

    #[test]
    fn token_prefix_shape() {
        // Token format contract: `vnd_` + 43 url-safe base64 chars.
        let token = format!("vnd_{}", random_token(32).unwrap_or_default());
        assert!(token.starts_with("vnd_"));
        assert_eq!(token.chars().take(12).count(), 12);
        assert_eq!(hash_token(&token).len(), 64);
    }
}
