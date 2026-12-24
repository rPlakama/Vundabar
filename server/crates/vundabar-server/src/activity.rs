//! Activity log helper shared by auth, scanners, admin mutations and
//! metadata/translation jobs. Messages must never contain secrets.

use vundabar_types::{AccountRole, ActivityEntryDto};

use crate::db::{Db, now_ms};
use crate::error::AppResult;

/// Insert an activity entry; bumps the write epoch. Returns the new row id.
pub async fn log_activity(
    db: &Db,
    kind: &str,
    level: &str,
    message: &str,
    account_id: Option<i64>,
    library_id: Option<i64>,
) -> AppResult<i64> {
    let result = sqlx::query(
        "INSERT INTO activity_log (kind, level, message, account_id, library_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )
    .bind(kind)
    .bind(level)
    .bind(message)
    .bind(account_id)
    .bind(library_id)
    .bind(now_ms())
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(result.last_insert_rowid())
}

/// Convenience wrapper for admin-triggered mutations.
pub async fn log_admin(
    db: &Db,
    kind: &str,
    message: &str,
    actor: &vundabar_types::AccountDto,
    library_id: Option<i64>,
) -> AppResult<i64> {
    debug_assert_eq!(actor.role, AccountRole::Admin);
    log_activity(db, kind, "info", message, Some(actor.id), library_id).await
}

/// Decode a database row into the public activity DTO.
pub fn entry_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<ActivityEntryDto> {
    use sqlx::Row;
    Ok(ActivityEntryDto {
        id: row.try_get("id")?,
        kind: row.try_get("kind")?,
        level: row.try_get("level")?,
        message: row.try_get("message")?,
        account_id: row.try_get("account_id")?,
        username: row.try_get("username")?,
        library_id: row.try_get("library_id")?,
        created_at: row.try_get("created_at")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::accounts::insert_account;
    use vundabar_types::AccountRole;

    #[tokio::test]
    async fn log_activity_persists() {
        let root = std::env::temp_dir().join(format!(
            "vundabar-activity-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::create_dir_all(&root);
        let db = Db::open_paths(&root.join("library.db"), &root.join("media.db"), 0).await;
        assert!(db.is_ok());
        if let Ok(db) = db {
            let id = log_activity(&db, "test", "info", "hello", None, None).await;
            assert!(id.is_ok());
            let count: Result<i64, _> = sqlx::query_scalar("SELECT count(*) FROM activity_log")
                .fetch_one(db.library())
                .await;
            assert_eq!(count.ok(), Some(1));
            let hash = crate::auth::password::hash_password("password123");
            if let Ok(hash) = hash {
                let acct = insert_account(&db, "admin", &hash, AccountRole::Admin).await;
                if let Ok(acct) = acct {
                    let admin_id = log_admin(&db, "admin.test", "did a thing", &acct, None).await;
                    assert!(admin_id.is_ok());
                }
            }
            db.shutdown().await;
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
