//! Admin, operations, scheduled tasks, activity log, backup and settings DTOs.

use serde::{Deserialize, Serialize};

use crate::auth::{AccountRole, ApiKeyScope, SessionDto};
use crate::events::{JobStatus, ScanPhase};
use crate::library::{LibraryDto, LibraryKind, MediaSpace};
use crate::read::{MetadataProviderId, TranslationRouteDto};

/// Server overview (`GET /api/v1/admin/overview`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdminOverview {
    pub version: String,
    pub git_rev: String,
    pub server_time_ms: i64,
    pub uptime_secs: i64,
    pub bind_addr: String,
    pub accounts: i64,
    pub admins: i64,
    pub watch_libraries: i64,
    pub read_libraries: i64,
    #[serde(default)]
    pub listen_libraries: i64,
    pub watch_items: i64,
    pub read_works: i64,
    #[serde(default)]
    pub listen_albums: i64,
    #[serde(default)]
    pub listen_tracks: i64,
    pub active_sessions: i64,
    pub active_api_keys: i64,
    pub storage: StorageStats,
    pub scans: Vec<ScanProgressDto>,
    pub jobs: Vec<JobProgressDto>,
    pub database: DatabaseStats,
}

/// Storage usage snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageStats {
    pub data_dir: String,
    pub cache_dir: String,
    pub transcode_dir: String,
    pub data_dir_bytes: u64,
    pub cache_dir_bytes: u64,
    pub transcode_dir_bytes: u64,
}

/// SQLite database health/stats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseStats {
    pub library_db_bytes: u64,
    pub media_db_bytes: u64,
    pub library_wal_bytes: u64,
    pub media_wal_bytes: u64,
    pub write_epoch: u64,
}

/// Public snapshot of an in-flight scan (mirrors SSE `ScanProgress`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanProgressDto {
    pub scan_id: String,
    pub library_id: i64,
    pub library_name: String,
    pub space: MediaSpace,
    pub phase: ScanPhase,
    pub files_total: u64,
    pub files_done: u64,
    pub items_created: u64,
    pub items_updated: u64,
    pub items_skipped: u64,
    pub errors: u64,
    pub done: bool,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub cancelled: bool,
    pub error: Option<String>,
}

/// Public snapshot of a background job (trickplay, translation, task run).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobProgressDto {
    pub job_id: String,
    pub kind: String,
    pub label: String,
    pub status: JobStatus,
    pub pct: Option<u32>,
    pub message: Option<String>,
    pub done: bool,
    pub started_at: i64,
    pub finished_at: Option<i64>,
}

/// Create/update payload for an admin-managed library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryUpsertRequest {
    pub name: String,
    pub space: MediaSpace,
    pub kind: LibraryKind,
    pub root_path: String,
    #[serde(default)]
    pub options: serde_json::Value,
}

/// Read-only path validation result (`POST /api/v1/admin/libraries/validate`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathValidationRequest {
    pub root_path: String,
    #[serde(default)]
    pub space: Option<MediaSpace>,
    #[serde(default)]
    pub exclude_library_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathValidationResponse {
    pub valid: bool,
    pub root_path: String,
    /// Machine-readable reason when invalid (`not_absolute`, `not_found`, ...).
    pub code: Option<String>,
    pub message: String,
    /// True when the directory is readable by the server process.
    pub readable: bool,
    pub writable: bool,
    /// Number of media files detected during a shallow probe.
    pub detected_files: Option<u64>,
    /// Non-fatal warnings (e.g. overlaps another library root).
    pub warnings: Vec<String>,
}

/// Admin user listing row (with ACLs + session count).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminUserDto {
    pub id: i64,
    pub username: String,
    pub role: AccountRole,
    pub disabled: bool,
    pub created_at: i64,
    /// Explicitly granted library ids (admins implicitly access everything).
    pub library_ids: Vec<i64>,
    pub active_sessions: i64,
    pub api_keys: i64,
}

/// Create a user (`POST /api/v1/admin/users`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateUserRequest {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub role: Option<AccountRole>,
    #[serde(default)]
    pub library_ids: Vec<i64>,
}

/// Update a user (`PATCH /api/v1/admin/users/:id`): role/disable/password/ACLs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateUserRequest {
    #[serde(default)]
    pub role: Option<AccountRole>,
    #[serde(default)]
    pub disabled: Option<bool>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub library_ids: Option<Vec<i64>>,
    /// Revoke all of this user's sessions + API keys.
    #[serde(default)]
    pub revoke_credentials: Option<bool>,
}

/// Access matrix row (`GET /api/v1/admin/access-matrix`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessMatrixDto {
    pub libraries: Vec<LibraryDto>,
    pub members: Vec<AdminUserDto>,
}

/// Response for admin session listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminSessionsResponse {
    pub sessions: Vec<SessionDto>,
}

/// Admin API key row (includes account + scopes; never shows the token).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminApiKeyDto {
    pub id: i64,
    pub account_id: i64,
    pub username: String,
    pub name: String,
    pub prefix: String,
    pub scopes: Vec<ApiKeyScope>,
    #[serde(default)]
    pub allow_external: bool,
    pub created_at: i64,
    pub last_used: Option<i64>,
}

fn default_schedule_mode() -> String {
    "interval".to_owned()
}

const fn default_day_of_week() -> u8 {
    7
}

const fn default_hour() -> u8 {
    3
}

/// Scheduled task definition + last run status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledTaskDto {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub interval_secs: i64,
    pub enabled: bool,
    pub last_run_at: Option<i64>,
    pub next_run_at: Option<i64>,
    pub last_status: Option<String>,
    pub last_message: Option<String>,
    pub updated_at: i64,
    /// Schedule cadence mode: `"interval"`, `"daily"`, `"weekly"`, or `"biweekly"`.
    #[serde(default = "default_schedule_mode")]
    pub schedule_mode: String,
    /// ISO-8601 day of week (`1` = Monday .. `7` = Sunday) for weekly/biweekly modes.
    #[serde(default = "default_day_of_week")]
    pub day_of_week: u8,
    /// Local hour (`0..=23`) for wall-clock modes.
    #[serde(default = "default_hour")]
    pub hour: u8,
    /// Local minute (`0..=59`) for wall-clock modes.
    #[serde(default)]
    pub minute: u8,
    /// Local `YYYY-MM-DD` anchor date for biweekly 14-day parity.
    #[serde(default)]
    pub anchor_date: Option<String>,
    /// Whether to also trigger one run shortly after server startup when enabled.
    #[serde(default)]
    pub run_on_startup: bool,
    /// Human-readable server local timezone label (e.g. `"America/Sao_Paulo (UTC-03:00)"`).
    #[serde(default)]
    pub server_timezone: String,
}

/// Update a scheduled task (`PATCH /api/v1/admin/tasks/:id`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateTaskRequest {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub interval_secs: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub schedule_mode: Option<String>,
    #[serde(default)]
    pub day_of_week: Option<u8>,
    #[serde(default)]
    pub hour: Option<u8>,
    #[serde(default)]
    pub minute: Option<u8>,
    #[serde(default)]
    pub run_on_startup: Option<bool>,
}

/// A persisted task run (`GET /api/v1/admin/tasks/runs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRunDto {
    pub id: i64,
    pub task_id: Option<i64>,
    pub task_name: String,
    pub kind: String,
    pub status: String,
    pub message: Option<String>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub triggered_by: Option<String>,
}

/// Manual task trigger response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTriggerResponse {
    pub run_id: i64,
    pub task_id: i64,
    pub job_id: String,
}

/// Activity log entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEntryDto {
    pub id: i64,
    pub kind: String,
    pub level: String,
    pub message: String,
    pub account_id: Option<i64>,
    pub username: Option<String>,
    pub library_id: Option<i64>,
    pub created_at: i64,
}

/// Activity page (`GET /api/v1/admin/activity`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityPageDto {
    pub entries: Vec<ActivityEntryDto>,
    pub page: crate::library::PageInfo,
    pub next_cursor: Option<String>,
}

/// Backup file descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupInfoDto {
    pub file_name: String,
    pub path: String,
    pub bytes: u64,
    pub created_at: i64,
    /// SHA-256 hex of the backup file (integrity/verify).
    pub sha256: String,
}

/// Backup export response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupExportResponse {
    pub backup: BackupInfoDto,
    pub download_url: String,
}

/// Restore request (`POST /api/v1/admin/backup/restore`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRestoreRequest {
    /// Backup file name inside the backup directory (never an arbitrary path).
    pub file_name: String,
    /// Must be `true` to actually import; a dry-run validates only.
    #[serde(default)]
    pub confirm: bool,
}

/// Restore result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRestoreResponse {
    pub validated: bool,
    pub restored: bool,
    pub accounts: i64,
    pub libraries: i64,
    pub access_grants: i64,
    pub settings: i64,
    pub message: String,
}

/// Branding configuration exposed publicly for the shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrandingDto {
    pub title: String,
    pub tagline: String,
    /// Optional seed color (`#RRGGBB`) used for the resting accent palette.
    pub accent: Option<String>,
}

/// Provider configuration row (opt-in external metadata).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetadataProviderConfigDto {
    pub id: MetadataProviderId,
    pub name: String,
    pub enabled: bool,
    pub base_url: String,
    pub supported_kinds: Vec<String>,
    /// True when the provider requires an API key (e.g. TMDB, OMDb, Hardcover).
    #[serde(default)]
    pub requires_api_key: bool,
    /// True when an API key is configured (encrypted in DB or via env var).
    #[serde(default)]
    pub api_key_configured: bool,
    /// Write-only API key submitted on `PUT /api/v1/admin/settings` (never returned on `GET`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Write-only flag to delete a stored API key on `PUT /api/v1/admin/settings`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_api_key: Option<bool>,
}

impl std::fmt::Debug for MetadataProviderConfigDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MetadataProviderConfigDto")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("enabled", &self.enabled)
            .field("base_url", &self.base_url)
            .field("supported_kinds", &self.supported_kinds)
            .field("requires_api_key", &self.requires_api_key)
            .field("api_key_configured", &self.api_key_configured)
            .field("api_key", &self.api_key.as_ref().map(|_| "[redacted]"))
            .field("clear_api_key", &self.clear_api_key)
            .finish()
    }
}

/// Translation settings (admin-level defaults; account prefs override).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationSettingsDto {
    pub default_provider: String,
    pub default_source_language: String,
    pub default_target_language: String,
    pub default_model: String,
    pub default_endpoint: String,
    pub audit_retention_days: i64,
    #[serde(default)]
    pub language_routes: Option<Vec<TranslationRouteDto>>,
}

/// AO3 settings (operator-level).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3SettingsDto {
    pub enabled: bool,
    pub base_url: String,
    pub rate_limit_rpm: i64,
    pub flaresolverr_url: Option<String>,
}

/// Server settings (`GET/PUT /api/v1/admin/settings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerSettingsDto {
    pub branding: BrandingDto,
    pub search_index_budget_mib: i64,
    pub hw_transcode: String,
    pub metadata_providers: Vec<MetadataProviderConfigDto>,
    pub translation: TranslationSettingsDto,
    pub ao3: Ao3SettingsDto,
    pub backup_retention: i64,
}

/// Patch for `PUT /api/v1/admin/settings`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerSettingsUpdate {
    #[serde(default)]
    pub branding: Option<BrandingDto>,
    #[serde(default)]
    pub search_index_budget_mib: Option<i64>,
    #[serde(default)]
    pub hw_transcode: Option<String>,
    #[serde(default)]
    pub metadata_providers: Option<Vec<MetadataProviderConfigDto>>,
    #[serde(default)]
    pub translation: Option<TranslationSettingsDto>,
    #[serde(default)]
    pub ao3: Option<Ao3SettingsDto>,
    #[serde(default)]
    pub backup_retention: Option<i64>,
}

/// Metadata review queue item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetadataReviewItemDto {
    pub id: i64,
    pub work_id: i64,
    pub work_title: String,
    pub provider: String,
    pub provider_id: String,
    pub candidate: serde_json::Value,
    pub status: String,
    pub created_at: i64,
    pub reviewed_at: Option<i64>,
}

/// Response for `GET /api/v1/admin/metadata/queue`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetadataQueueResponse {
    pub items: Vec<MetadataReviewItemDto>,
    pub pending: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let branding = BrandingDto {
            title: "Vundabar".into(),
            tagline: "Watch, Read & Listen".into(),
            accent: Some("#6750a4".into()),
        };
        let text = serde_json::to_string(&branding);
        assert!(text.is_ok());
        if let Ok(text) = text {
            let back: Result<BrandingDto, _> = serde_json::from_str(&text);
            assert_eq!(back.ok(), Some(branding));
        }
    }
}
