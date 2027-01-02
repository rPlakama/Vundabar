//! Live SSE event contract for `GET /api/v1/events`.
//!
//! Each SSE `data:` payload is a JSON-serialized [`SseEvent`]; the event name
//! is carried inside the payload (`"type"`), so both `EventSource.onmessage`
//! and manual consumers work without registering named listeners.

use serde::{Deserialize, Serialize};

use crate::library::MediaSpace;

/// Phase of a library scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanPhase {
    Queued,
    Discovering,
    Probing,
    Persisting,
    Pruning,
    Completed,
    Failed,
    Cancelled,
}

/// Status shared by scheduled-task runs, trickplay jobs and translation jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

/// Server-sent event union.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SseEvent {
    /// Sent immediately on connect with server identity + capabilities.
    Hello {
        version: String,
        git_rev: String,
        capabilities: Vec<String>,
        server_time_ms: i64,
    },
    /// Emitted throughout a library scan (throttled).
    ScanProgress {
        library_id: i64,
        library_name: String,
        space: MediaSpace,
        phase: ScanPhase,
        files_total: u64,
        files_done: u64,
        items_created: u64,
        items_updated: u64,
        items_skipped: u64,
        errors: u64,
        done: bool,
    },
    /// Emitted by background jobs (trickplay, translation, scheduled tasks).
    JobProgress {
        job_id: String,
        kind: String,
        label: String,
        status: JobStatus,
        pct: Option<f32>,
        message: Option<String>,
        done: bool,
    },
    /// Emitted after catalog mutations (scan finished, metadata applied, ...).
    LibraryUpdated { library_id: i64, space: MediaSpace },
    /// Periodic keep-alive (every 15s).
    Heartbeat { server_time_ms: i64 },
}

impl SseEvent {
    /// The `type` discriminator as a static string.
    #[must_use]
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "hello",
            Self::ScanProgress { .. } => "scan_progress",
            Self::JobProgress { .. } => "job_progress",
            Self::LibraryUpdated { .. } => "library_updated",
            Self::Heartbeat { .. } => "heartbeat",
        }
    }
}

/// Capability identifiers advertised in `Hello` and `/api/v1/health`.
pub const CAP_WATCH: &str = "watch";
pub const CAP_READ: &str = "read";
pub const CAP_LISTEN: &str = "listen";
pub const CAP_LYRICS: &str = "lyrics";
pub const CAP_READERS_FIXED: &str = "readers.fixed";
pub const CAP_READERS_REFLOWABLE: &str = "readers.reflowable";
pub const CAP_AO3: &str = "ao3";
pub const CAP_TRANSLATION: &str = "translation";
pub const CAP_PLAYBACK_HLS: &str = "playback.hls";
pub const CAP_TRICKPLAY: &str = "trickplay";
pub const CAP_ADMIN: &str = "admin";
pub const CAP_OFFLINE_LEDGER: &str = "offline_ledger";
pub const CAP_SEARCH: &str = "search";

/// Default capability list advertised by Vundabar V1.
#[must_use]
pub fn default_capabilities() -> Vec<String> {
    [
        CAP_WATCH,
        CAP_READ,
        CAP_LISTEN,
        CAP_READERS_FIXED,
        CAP_READERS_REFLOWABLE,
        CAP_AO3,
        CAP_TRANSLATION,
        CAP_PLAYBACK_HLS,
        CAP_TRICKPLAY,
        CAP_ADMIN,
        CAP_OFFLINE_LEDGER,
        CAP_SEARCH,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// Public health response (`GET /api/v1/health`); also used by the Web Shell's
/// silent 5s reconnect probe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub git_rev: String,
    pub server_time_ms: i64,
    pub capabilities: Vec<String>,
    /// Persistent server instance UUID used by clients to confirm mirror/secondary
    /// URLs target the exact same Vundabar instance before sharing credentials.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
}

/// Public bootstrap metadata (`GET /api/v1/meta`): identity, capabilities and
/// server branding, readable before authentication so the login/setup screens
/// can render the configured title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerMetaResponse {
    pub version: String,
    pub git_rev: String,
    pub server_time_ms: i64,
    pub capabilities: Vec<String>,
    pub branding: crate::admin::BrandingDto,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_use_type_tag() {
        let ev = SseEvent::LibraryUpdated {
            library_id: 7,
            space: MediaSpace::Watch,
        };
        let value = serde_json::to_value(&ev);
        assert!(value.is_ok());
        if let Ok(value) = value {
            assert_eq!(
                value.get("type").and_then(|v| v.as_str()),
                Some("library_updated")
            );
            assert_eq!(value.get("library_id").and_then(|v| v.as_i64()), Some(7));
        }
    }

    #[test]
    fn scan_progress_round_trips() {
        let ev = SseEvent::ScanProgress {
            library_id: 1,
            library_name: "Test".into(),
            space: MediaSpace::Watch,
            phase: ScanPhase::Probing,
            files_total: 10,
            files_done: 4,
            items_created: 3,
            items_updated: 0,
            items_skipped: 1,
            errors: 0,
            done: false,
        };
        let text = serde_json::to_string(&ev);
        assert!(text.is_ok());
        if let Ok(text) = text {
            let back: Result<SseEvent, _> = serde_json::from_str(&text);
            assert_eq!(back.ok(), Some(ev));
        }
    }
}
