//! Cookie session lifecycle: create, resume, list, revoke and expire.

use sqlx::Row;
use vundabar_types::{AccountDto, SessionDto};

use crate::auth::accounts::hash_token;
use crate::auth::password::random_token;
use crate::auth::tokens::{SESSION_TTL_SECS, generate_csrf_token};
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};

/// Raw session creation result; the plaintext token only exists in memory.
#[derive(Debug, Clone)]
pub struct SessionSecret {
    pub session_id: i64,
    pub token: String,
    pub csrf_token: String,
    pub expires_at: i64,
}

/// A resolved session joined with its account.
#[derive(Debug, Clone)]
pub struct ResolvedSession {
    pub session_id: i64,
    pub csrf_token: String,
    pub account: AccountDto,
}

/// Create a new session for an account.
pub async fn create_session(
    db: &Db,
    account_id: i64,
    user_agent: Option<&str>,
) -> AppResult<SessionSecret> {
    let now = now_ms();
    let expires_at = now + SESSION_TTL_SECS * 1000;
    let token = random_token(32)?;
    let csrf_token = generate_csrf_token()?;
    let token_hash = hash_token(&token);
    let ua = user_agent.map(|s| s.chars().take(200).collect::<String>());
    let result = sqlx::query(
        "INSERT INTO sessions (account_id, token_hash, csrf_token, created_at, expires_at, user_agent, last_seen_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?4)",
    )
    .bind(account_id)
    .bind(&token_hash)
    .bind(&csrf_token)
    .bind(now)
    .bind(expires_at)
    .bind(ua)
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(SessionSecret {
        session_id: result.last_insert_rowid(),
        token,
        csrf_token,
        expires_at,
    })
}

/// Resolve a session token to its account. Expired/disabled sessions are
/// rejected (and expired rows lazily deleted).
pub async fn resolve_session(db: &Db, token: &str) -> AppResult<Option<ResolvedSession>> {
    let token_hash = hash_token(token);
    let row = sqlx::query(
        "SELECT s.id AS session_id, s.csrf_token, s.expires_at, s.last_seen_at,
                a.id AS account_id, a.username, a.role, a.disabled, a.created_at
         FROM sessions s JOIN accounts a ON a.id = s.account_id
         WHERE s.token_hash = ?1",
    )
    .bind(&token_hash)
    .fetch_optional(db.library_ro())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let session_id: i64 = row.try_get("session_id")?;
    let expires_at: i64 = row.try_get("expires_at")?;
    let now = now_ms();
    if expires_at <= now {
        let _ = sqlx::query("DELETE FROM sessions WHERE id = ?1")
            .bind(session_id)
            .execute(db.library())
            .await;
        return Ok(None);
    }
    let account = AccountDto {
        id: row.try_get("account_id")?,
        username: row.try_get("username")?,
        role: vundabar_types::AccountRole::parse(&row.try_get::<String, _>("role")?)
            .ok_or_else(|| AppError::internal("corrupt account role"))?,
        disabled: row.try_get::<i64, _>("disabled")? != 0,
        created_at: row.try_get("created_at")?,
    };
    if account.disabled {
        let _ = delete_session(db, session_id).await;
        return Ok(None);
    }
    let last_seen: Option<i64> = row.try_get("last_seen_at")?;
    if last_seen.map(|t| now - t > 60_000).unwrap_or(true) {
        let pool = db.library().clone();
        tokio::spawn(async move {
            let _ = sqlx::query("UPDATE sessions SET last_seen_at = ?1 WHERE id = ?2")
                .bind(now)
                .bind(session_id)
                .execute(&pool)
                .await;
        });
    }
    Ok(Some(ResolvedSession {
        session_id,
        csrf_token: row.try_get("csrf_token")?,
        account,
    }))
}

/// List sessions for an account (newest first), marking the current one.
pub async fn list_sessions(
    db: &Db,
    account_id: i64,
    current_session_id: Option<i64>,
) -> AppResult<Vec<SessionDto>> {
    let rows = sqlx::query(
        "SELECT s.id, s.account_id, a.username, s.created_at, s.expires_at, s.last_seen_at, s.user_agent
         FROM sessions s JOIN accounts a ON a.id = s.account_id
         WHERE s.account_id = ?1 AND s.expires_at > ?2
         ORDER BY s.created_at DESC, s.id DESC",
    )
    .bind(account_id)
    .bind(now_ms())
    .fetch_all(db.library())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let id: i64 = row.try_get("id")?;
        out.push(SessionDto {
            id,
            account_id: row.try_get("account_id")?,
            username: row.try_get("username")?,
            created_at: row.try_get("created_at")?,
            expires_at: row.try_get("expires_at")?,
            last_seen_at: row.try_get("last_seen_at")?,
            user_agent: row.try_get("user_agent")?,
            current: current_session_id == Some(id),
        });
    }
    Ok(out)
}

/// List every active session across all accounts (admin view).
pub async fn list_all_sessions(db: &Db) -> AppResult<Vec<SessionDto>> {
    let rows = sqlx::query(
        "SELECT s.id, s.account_id, a.username, s.created_at, s.expires_at, s.last_seen_at, s.user_agent
         FROM sessions s JOIN accounts a ON a.id = s.account_id
         WHERE s.expires_at > ?1
         ORDER BY s.last_seen_at DESC, s.created_at DESC",
    )
    .bind(now_ms())
    .fetch_all(db.library())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(SessionDto {
            id: row.try_get("id")?,
            account_id: row.try_get("account_id")?,
            username: row.try_get("username")?,
            created_at: row.try_get("created_at")?,
            expires_at: row.try_get("expires_at")?,
            last_seen_at: row.try_get("last_seen_at")?,
            user_agent: row.try_get("user_agent")?,
            current: false,
        });
    }
    Ok(out)
}

/// Delete one session by id.
pub async fn delete_session(db: &Db, session_id: i64) -> AppResult<()> {
    let result = sqlx::query("DELETE FROM sessions WHERE id = ?1")
        .bind(session_id)
        .execute(db.library())
        .await?;
    if result.rows_affected() > 0 {
        db.bump_acl_epoch();
    }
    db.bump_write_epoch();
    Ok(())
}

/// Delete one session only when it belongs to `account_id`.
pub async fn delete_own_session(db: &Db, account_id: i64, session_id: i64) -> AppResult<bool> {
    let result = sqlx::query("DELETE FROM sessions WHERE id = ?1 AND account_id = ?2")
        .bind(session_id)
        .bind(account_id)
        .execute(db.library())
        .await?;
    if result.rows_affected() > 0 {
        db.bump_acl_epoch();
        db.bump_write_epoch();
    }
    Ok(result.rows_affected() > 0)
}

/// Revoke every session of an account except `keep` (if provided).
pub async fn delete_sessions_for_account(
    db: &Db,
    account_id: i64,
    keep: Option<i64>,
) -> AppResult<u64> {
    let result = match keep {
        Some(keep) => {
            sqlx::query("DELETE FROM sessions WHERE account_id = ?1 AND id != ?2")
                .bind(account_id)
                .bind(keep)
                .execute(db.library())
                .await?
        }
        None => {
            sqlx::query("DELETE FROM sessions WHERE account_id = ?1")
                .bind(account_id)
                .execute(db.library())
                .await?
        }
    };
    if result.rows_affected() > 0 {
        db.bump_acl_epoch();
        db.bump_write_epoch();
    }
    Ok(result.rows_affected())
}

/// Remove expired sessions (called opportunistically).
pub async fn cleanup_expired(db: &Db) -> AppResult<u64> {
    let result = sqlx::query("DELETE FROM sessions WHERE expires_at <= ?1")
        .bind(now_ms())
        .execute(db.library())
        .await?;
    Ok(result.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::accounts::insert_account;
    use vundabar_types::AccountRole;

    async fn test_db(tag: &str) -> Option<(std::path::PathBuf, std::sync::Arc<Db>)> {
        let root = std::env::temp_dir().join(format!(
            "vundabar-session-test-{tag}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::create_dir_all(&root);
        let db = Db::open_paths(&root.join("library.db"), &root.join("media.db"), 0)
            .await
            .ok()?;
        Some((root, db))
    }

    #[tokio::test]
    async fn create_resolve_and_revoke_session() {
        let Some((root, db)) = test_db("flow").await else {
            return;
        };
        let hash = crate::auth::password::hash_password("password123");
        assert!(hash.is_ok());
        let hash = hash.unwrap_or_default();
        let account = insert_account(&db, "alice", &hash, AccountRole::Admin).await;
        assert!(account.is_ok(), "account: {:?}", account.err());
        let account = match account {
            Ok(a) => a,
            Err(_) => return,
        };
        let secret = create_session(&db, account.id, Some("test-agent")).await;
        assert!(secret.is_ok());
        let secret = match secret {
            Ok(s) => s,
            Err(_) => return,
        };
        assert!(!secret.token.is_empty());
        assert!(!secret.csrf_token.is_empty());

        let resolved = resolve_session(&db, &secret.token).await;
        assert!(resolved.is_ok());
        match resolved {
            Ok(Some(r)) => {
                assert_eq!(r.account.id, account.id);
                assert_eq!(r.session_id, secret.session_id);
                assert_eq!(r.csrf_token, secret.csrf_token);
            }
            other => panic!("expected resolved session, got {other:?}"),
        }
        // Unknown token resolves to None.
        assert!(matches!(resolve_session(&db, "nope").await, Ok(None)));

        // List includes the current session.
        let list = list_sessions(&db, account.id, Some(secret.session_id)).await;
        assert!(list.is_ok());
        if let Ok(list) = list {
            assert_eq!(list.len(), 1);
            assert!(list[0].current);
        }

        // Revoke all but current keeps one, then revoke all empties.
        let revoked = delete_sessions_for_account(&db, account.id, Some(secret.session_id)).await;
        assert_eq!(revoked.ok(), Some(0));
        let all = delete_sessions_for_account(&db, account.id, None).await;
        assert_eq!(all.ok(), Some(1));
        assert!(matches!(
            resolve_session(&db, &secret.token).await,
            Ok(None)
        ));

        db.shutdown().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
