//! Shared timestamp conflict resolution for Watch and Read progress sync.
//!
//! Offline clients attach their local modification timestamp (`client_updated_at`,
//! Unix ms). Updates strictly older than the stored server `updated_at` are
//! rejected unless `force_reset` is `true`; accepted client timestamps are
//! clamped to `server_now_ms` so a skewed-ahead device clock can never lock out
//! future updates while still preserving authentic offline reading/watching time.

use vundabar_types::MediaSpace;

use crate::db::{Db, now_ms};
use crate::error::AppResult;

/// Idempotently add or remove a like/favorite row for `space` and bump the
/// DB write epoch.
pub(crate) async fn set_like(
    db: &Db,
    account_id: i64,
    space: MediaSpace,
    entry_id: i64,
    liked: bool,
) -> AppResult<()> {
    if liked {
        sqlx::query(
            "INSERT OR IGNORE INTO likes (account_id, space, entry_id, created_at)
             VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(account_id)
        .bind(space.as_str())
        .bind(entry_id)
        .bind(now_ms())
        .execute(db.library())
        .await?;
    } else {
        sqlx::query("DELETE FROM likes WHERE account_id = ?1 AND space = ?2 AND entry_id = ?3")
            .bind(account_id)
            .bind(space.as_str())
            .bind(entry_id)
            .execute(db.library())
            .await?;
    }
    db.bump_write_epoch();
    Ok(())
}

/// Outcome of comparing an incoming progress update against stored state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressSyncDecision {
    /// Stored server progress is strictly newer than `client_updated_at`;
    /// leave the database row unchanged and return the stored DTO.
    KeepServer,
    /// Allow writing the incoming update with this resolved `updated_at`
    /// timestamp (Unix ms).
    Accept { updated_at: i64 },
}

/// Resolve whether a progress write should be kept as-is or applied, and what
/// `updated_at` value to persist on accept.
///
/// Uses strict `client_ts < stored_ts` comparison with no clock-skew tolerance.
/// When `force_reset` is `true` with a positive `client_updated_at`, that
/// timestamp (clamped to `server_now_ms`) is preserved so replayed offline
/// resets keep their original intent time; pass `None` (or current time) when
/// a reset must dominate concurrent intermediate offline updates.
#[must_use]
pub fn resolve_progress_timestamp(
    client_updated_at: Option<i64>,
    force_reset: bool,
    stored_updated_at: Option<i64>,
    server_now_ms: i64,
) -> ProgressSyncDecision {
    let valid_client_ts = client_updated_at.filter(|ts| *ts > 0);
    if !force_reset
        && let (Some(client_ts), Some(stored_ts)) = (valid_client_ts, stored_updated_at)
        && client_ts < stored_ts
    {
        return ProgressSyncDecision::KeepServer;
    }
    let updated_at = match valid_client_ts {
        Some(client_ts) => client_ts.min(server_now_ms),
        None => server_now_ms,
    };
    ProgressSyncDecision::Accept { updated_at }
}

/// Normalize a Watch progress update against the item's probed duration.
/// Returns `(position_ms, duration_ms, watched)`.
#[must_use]
pub fn normalize_watch_position(
    position_ms: i64,
    update_duration_ms: Option<i64>,
    item_duration_ms: i64,
    update_watched: Option<bool>,
) -> (i64, i64, bool) {
    let duration = update_duration_ms
        .filter(|d| *d > 0)
        .unwrap_or(item_duration_ms)
        .max(0);
    let mut position = position_ms.max(0);
    if duration > 0 {
        position = position.min(duration);
    }
    let auto_watched = duration > 0 && position.saturating_mul(10) >= duration.saturating_mul(9);
    let watched = update_watched.unwrap_or(auto_watched);
    if watched && duration > 0 && position == 0 {
        position = duration;
    }
    (position, duration, watched)
}

#[cfg(test)]
mod tests {
    use super::{ProgressSyncDecision, resolve_progress_timestamp};

    #[test]
    fn rejects_strictly_older_client_timestamp() {
        assert_eq!(
            resolve_progress_timestamp(Some(1_999), false, Some(2_000), 3_000),
            ProgressSyncDecision::KeepServer
        );
    }

    #[test]
    fn accepts_equal_client_timestamp() {
        assert_eq!(
            resolve_progress_timestamp(Some(2_000), false, Some(2_000), 3_000),
            ProgressSyncDecision::Accept { updated_at: 2_000 }
        );
    }

    #[test]
    fn accepts_newer_offline_timestamp_without_replacing_with_server_now() {
        assert_eq!(
            resolve_progress_timestamp(Some(2_500), false, Some(2_000), 3_000),
            ProgressSyncDecision::Accept { updated_at: 2_500 }
        );
    }

    #[test]
    fn clamps_future_client_timestamp_to_server_now() {
        assert_eq!(
            resolve_progress_timestamp(Some(9_999), false, Some(2_000), 3_000),
            ProgressSyncDecision::Accept { updated_at: 3_000 }
        );
    }

    #[test]
    fn force_reset_allows_older_client_timestamp() {
        assert_eq!(
            resolve_progress_timestamp(Some(1_000), true, Some(2_000), 3_000),
            ProgressSyncDecision::Accept { updated_at: 1_000 }
        );
    }

    #[test]
    fn missing_or_non_positive_client_timestamp_uses_server_now() {
        for raw in [None, Some(0), Some(-50)] {
            assert_eq!(
                resolve_progress_timestamp(raw, false, Some(2_000), 3_000),
                ProgressSyncDecision::Accept { updated_at: 3_000 }
            );
        }
    }

    #[test]
    fn first_write_with_no_stored_row_preserves_or_clamps_client_timestamp() {
        assert_eq!(
            resolve_progress_timestamp(Some(2_200), false, None, 3_000),
            ProgressSyncDecision::Accept { updated_at: 2_200 }
        );
        assert_eq!(
            resolve_progress_timestamp(Some(4_500), false, None, 3_000),
            ProgressSyncDecision::Accept { updated_at: 3_000 }
        );
        assert_eq!(
            resolve_progress_timestamp(None, false, None, 3_000),
            ProgressSyncDecision::Accept { updated_at: 3_000 }
        );
    }
}
