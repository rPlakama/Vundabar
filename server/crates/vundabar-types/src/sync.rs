//! Shared wire DTOs for the bidirectional LZ4-compressed progress sync ring
//! (`POST /api/v1/sync/progress`).
//!
//! Only the authenticated account's progress rows (`watch_progress` and
//! `read_progress`) ever travel on this endpoint. Both `vundabar-server` and
//! mobile/desktop clients share these types as the single contract source.

use serde::{Deserialize, Serialize};

use crate::read::{ReadProgressDto, ReadProgressUpdate};
use crate::watch::{WatchProgressDto, WatchProgressUpdate};

/// Wire content type for LZ4 size-prepended sync payloads (matching Rust
/// `lz4_flex::compress_prepend_size` / `decompress_size_prepended`).
pub const SYNC_LZ4_CONTENT_TYPE: &str = "application/vnd.vundabar.lz4";

/// Maximum entries accepted per media space in one sync batch.
pub const SYNC_MAX_BATCH_ENTRIES: usize = 500;

/// Maximum raw compressed request/response size (2 MiB).
pub const SYNC_MAX_COMPRESSED_BYTES: usize = 2 * 1024 * 1024;

/// Maximum decompressed JSON payload size (8 MiB) to bound memory against
/// decompression bombs.
pub const SYNC_MAX_DECOMPRESSED_BYTES: usize = 8 * 1024 * 1024;

/// Default incremental pull limit per media space.
pub const SYNC_DEFAULT_PULL_LIMIT: u32 = 500;

/// Hard upper bound for incremental pull limit per media space.
pub const SYNC_MAX_PULL_LIMIT: u32 = 1000;

/// One Watch progress mutation in a batched sync request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncWatchEntry {
    pub item_id: i64,
    #[serde(flatten)]
    pub update: WatchProgressUpdate,
}

/// One Read progress mutation in a batched sync request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncReadEntry {
    pub work_id: i64,
    #[serde(flatten)]
    pub update: ReadProgressUpdate,
}

/// Request payload for `POST /api/v1/sync/progress`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SyncProgressRequest {
    #[serde(default)]
    pub watch: Vec<SyncWatchEntry>,
    #[serde(default)]
    pub read: Vec<SyncReadEntry>,
    /// Optional Unix-ms cursor: when present, the server also returns
    /// ACL-filtered progress rows for this account with `updated_at > cursor`.
    #[serde(default)]
    pub pull_since_ms: Option<i64>,
    /// Optional cap on pulled rows per space (clamped to `1..=SYNC_MAX_PULL_LIMIT`).
    #[serde(default)]
    pub pull_limit: Option<u32>,
}

/// Per-entry outcome of a batched sync push.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncEntryStatus {
    /// Client update was written (or matched existing state at equal timestamp).
    Accepted,
    /// Server held a strictly newer timestamp; authoritative row returned.
    KeptServer,
    /// Item or work no longer exists.
    NotFound,
    /// Caller lacks library ACL or space read scope for this entry.
    Forbidden,
    /// Payload failed validation (for example, non-finite `pct`).
    Invalid,
}

/// Outcome for one Watch entry pushed in a sync batch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncWatchOutcome {
    pub item_id: i64,
    pub status: SyncEntryStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<WatchProgressDto>,
}

/// Outcome for one Read entry pushed in a sync batch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncReadOutcome {
    pub work_id: i64,
    pub status: SyncEntryStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<ReadProgressDto>,
}

/// One pulled Watch progress row returned when `pull_since_ms` is supplied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncWatchItem {
    pub item_id: i64,
    pub progress: WatchProgressDto,
}

/// One pulled Read progress row returned when `pull_since_ms` is supplied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncReadItem {
    pub work_id: i64,
    pub progress: ReadProgressDto,
}

/// Response payload for `POST /api/v1/sync/progress`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncProgressResponse {
    pub server_time_ms: i64,
    #[serde(default)]
    pub watch: Vec<SyncWatchOutcome>,
    #[serde(default)]
    pub read: Vec<SyncReadOutcome>,
    #[serde(default)]
    pub pulled_watch: Vec<SyncWatchItem>,
    #[serde(default)]
    pub pulled_read: Vec<SyncReadItem>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_request_flattens_watch_and_read_updates() {
        let req = SyncProgressRequest {
            watch: vec![SyncWatchEntry {
                item_id: 42,
                update: WatchProgressUpdate {
                    position_ms: 12_500,
                    duration_ms: Some(90_000),
                    watched: Some(false),
                    client_updated_at: Some(1_700_000_000_000),
                    force_reset: None,
                },
            }],
            read: vec![SyncReadEntry {
                work_id: 7,
                update: ReadProgressUpdate {
                    chapter_idx: Some(3),
                    block_idx: Some(14),
                    char_offset: Some(0),
                    pct: Some(0.45),
                    page_idx: Some(12),
                    client_updated_at: Some(1_700_000_000_123),
                    force_reset: Some(false),
                },
            }],
            pull_since_ms: Some(1_699_999_000_000),
            pull_limit: Some(200),
        };
        let encoded = serde_json::to_value(&req);
        assert!(encoded.is_ok());
        if let Ok(value) = encoded {
            assert_eq!(value["watch"][0]["item_id"], 42);
            assert_eq!(value["watch"][0]["position_ms"], 12_500);
            assert_eq!(value["read"][0]["work_id"], 7);
            assert_eq!(value["read"][0]["page_idx"], 12);
            let decoded: Result<SyncProgressRequest, _> = serde_json::from_value(value);
            assert_eq!(decoded.ok(), Some(req));
        }
    }
}
